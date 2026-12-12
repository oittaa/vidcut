use std::path::Path;

use vidcut_core::render::VideoPiece;
use vidcut_core::time::Rational;

use crate::error::{Context, Error, Result};
use crate::ffmpeg::{self, codec, encoder, format};

pub fn png(
    piece: &VideoPiece,
    fps: Rational,
    ((width, height), frame): ((u32, u32), (u32, u32)),
    finish: super::renderer::Finish<'_>,
    decoder: Option<&crate::hw::GpuDecoder>,
) -> Result<Vec<u8>> {
    crate::cancel::stop()?;
    crate::init();
    let pixel = format::Pixel::RGB24;
    let mut frames =
        super::renderer::frames(fps, (width, height), pixel, finish, decoder)?.in_frame(frame);
    frames.read_piece(piece);
    let frame = frames
        .next_frame()?
        .ok_or_else(|| Error::Invalid("no frame to render".into()))?;
    encoded(frame)
}

pub fn floats(
    piece: &VideoPiece,
    fps: Rational,
    size: (u32, u32),
    finish: super::renderer::Finish<'_>,
    decoder: Option<&crate::hw::GpuDecoder>,
) -> Result<Vec<[f32; 3]>> {
    Ok(floats_sized(piece, fps, size, finish, decoder)?.2)
}

fn float_frame(
    piece: &VideoPiece,
    fps: Rational,
    size: (u32, u32),
    finish: super::renderer::Finish<'_>,
    decoder: Option<&crate::hw::GpuDecoder>,
) -> Result<ffmpeg::frame::Video> {
    crate::cancel::stop()?;
    crate::init();
    let pixel = format::Pixel::GBRPF32LE;
    let mut frames = super::renderer::frames(fps, size, pixel, finish, decoder)?.in_frame(size);
    frames.read_piece(piece);
    frames
        .next_frame()?
        .ok_or_else(|| Error::Invalid("no frame to render".into()))
}

pub fn floats_sized(
    piece: &VideoPiece,
    fps: Rational,
    size: (u32, u32),
    finish: super::renderer::Finish<'_>,
    decoder: Option<&crate::hw::GpuDecoder>,
) -> Result<(u32, u32, Vec<[f32; 3]>)> {
    let frame = float_frame(piece, fps, size, finish, decoder)?;
    Ok(floats_of(&frame))
}

pub(crate) fn floats_of(frame: &crate::ffmpeg::frame::Video) -> (u32, u32, Vec<[f32; 3]>) {
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    let value = |plane: usize, x: usize, y: usize| {
        let at = y * frame.stride(plane) + 4 * x;
        let bytes = &frame.data(plane)[at..at + 4];
        f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    };
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            out.push([value(2, x, y), value(0, x, y), value(1, x, y)]);
        }
    }
    (frame.width(), frame.height(), out)
}

pub fn rgba(
    piece: &VideoPiece,
    fps: Rational,
    size: (u32, u32),
    finish: super::renderer::Finish<'_>,
) -> Result<crate::thumbs::Image> {
    super::renderer::FrameReader::default().rgba(piece, fps, size, finish)
}

pub fn png_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    crate::init();
    if rgba.len() != width as usize * height as usize * 4 || width == 0 || height == 0 {
        return Err(Error::Invalid(format!(
            "{width}x{height} RGBA needs {} bytes, got {}",
            width as usize * height as usize * 4,
            rgba.len()
        )));
    }
    encoded(crate::buffers::unpacked(
        format::Pixel::RGBA,
        (width, height),
        4,
        rgba,
    ))
}

fn encoded(mut frame: ffmpeg::frame::Video) -> Result<Vec<u8>> {
    frame.set_pts(Some(0));
    let codec = encoder::find_by_name("png")
        .ok_or_else(|| Error::Invalid("this FFmpeg has no PNG encoder".into()))?;
    let mut ctx = codec::context::Context::new_with_codec(codec)
        .encoder()
        .video()
        .ctx(|| "creating PNG encoder".into())?;
    ctx.set_width(frame.width());
    ctx.set_height(frame.height());
    ctx.set_format(frame.format());
    ctx.set_time_base(ffmpeg::Rational(1, 25));
    let mut enc = ctx.open_as(codec).ctx(|| "opening PNG encoder".into())?;
    enc.send_frame(&frame).ctx(|| "encoding PNG".into())?;
    enc.send_eof().ctx(|| "encoding PNG".into())?;
    let mut packet = ffmpeg::Packet::empty();
    enc.receive_packet(&mut packet)
        .ctx(|| "encoding PNG".into())?;
    Ok(packet.data().unwrap_or_default().to_vec())
}

pub fn write_exr(
    piece: &VideoPiece,
    fps: Rational,
    size: (u32, u32),
    finish: super::renderer::Finish<'_>,
    path: &Path,
    decoder: Option<&crate::hw::GpuDecoder>,
) -> Result<()> {
    let frame = float_frame(piece, fps, size, finish, decoder)?;
    let (w, h) = (frame.width(), frame.height());
    let row = w as usize * 4;
    let mut planes = Vec::with_capacity(row * h as usize * 3);
    for plane in 0..3 {
        let (stride, data) = (frame.stride(plane), frame.data(plane));
        for y in 0..h as usize {
            planes.extend_from_slice(&data[y * stride..y * stride + row]);
        }
    }
    let (temp, file) = vidcut_core::temp::file(path)?;
    drop(file);
    super::openexr::Writer::still((w, h), fps).write(&planes, None, temp.path())?;
    temp.keep(path)?;
    Ok(())
}

struct Shrunk {
    size: (usize, usize),
    from: (usize, usize),
    sums: Vec<[f32; 4]>,
}

pub fn exr_rgba(path: &Path, height: u32) -> Result<crate::thumbs::Image> {
    use ::exr::prelude::{RgbaChannels, Vec2, read_first_rgba_layer_from_file};
    let tall = height.max(1) as usize;
    let image = read_first_rgba_layer_from_file(
        path,
        move |from: Vec2<usize>, _: &RgbaChannels| {
            let h = tall.min(from.1.max(1));
            let w = (from.0 * h).div_ceil(from.1.max(1)).max(1);
            Shrunk {
                size: (w, h),
                from: (from.0.max(1), from.1.max(1)),
                sums: vec![[0.0; 4]; w * h],
            }
        },
        |s: &mut Shrunk, at: Vec2<usize>, (r, g, b, _): (f32, f32, f32, f32)| {
            let x = at.0 * s.size.0 / s.from.0;
            let y = at.1 * s.size.1 / s.from.1;
            let sum = &mut s.sums[y * s.size.0 + x];
            for (k, v) in [r, g, b].into_iter().enumerate() {
                sum[k] += if v.is_finite() { v } else { 0.0 };
            }
            sum[3] += 1.0;
        },
    )
    .map_err(|e| Error::Invalid(format!("reading {}: {e}", path.display())))?;
    let s = image.layer_data.channel_data.pixels;
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let mut rgba = Vec::with_capacity(s.sums.len() * 4);
    for [r, g, b, n] in s.sums {
        let n = n.max(1.0);
        rgba.extend([byte(r / n), byte(g / n), byte(b / n), 255]);
    }
    Ok(crate::thumbs::Image {
        width: s.size.0 as u32,
        height: s.size.1 as u32,
        rgba,
    })
}

struct FloatImage {
    width: usize,
    height: usize,
    rgba: Vec<f32>,
}

pub fn exr_floats(path: &Path) -> Result<(u32, u32, Vec<f32>)> {
    use ::exr::prelude::{RgbaChannels, Vec2, read_first_rgba_layer_from_file};
    let image = read_first_rgba_layer_from_file(
        path,
        |from: Vec2<usize>, _: &RgbaChannels| {
            let w = from.0.max(1);
            let h = from.1.max(1);
            FloatImage {
                width: w,
                height: h,
                rgba: vec![0.0; w * h * 4],
            }
        },
        |img: &mut FloatImage, at: Vec2<usize>, (r, g, b, a): (f32, f32, f32, f32)| {
            if at.0 >= img.width || at.1 >= img.height {
                return;
            }
            let base = (at.1 * img.width + at.0) * 4;
            let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
            img.rgba[base] = clean(r);
            img.rgba[base + 1] = clean(g);
            img.rgba[base + 2] = clean(b);
            img.rgba[base + 3] = if a.is_finite() { a } else { 1.0 };
        },
    )
    .map_err(|e| Error::Invalid(format!("reading {}: {e}", path.display())))?;
    let out = image.layer_data.channel_data.pixels;
    Ok((out.width as u32, out.height as u32, out.rgba))
}

pub fn write_png(
    piece: &VideoPiece,
    fps: Rational,
    sizes: ((u32, u32), (u32, u32)),
    finish: super::renderer::Finish<'_>,
    path: &Path,
    decoder: Option<&crate::hw::GpuDecoder>,
) -> Result<()> {
    let bytes = png(piece, fps, sizes, finish, decoder)?;
    vidcut_core::temp::write(path, &bytes)?;
    Ok(())
}

fn clamp_u8(v: f32) -> u8 {
    let v = if v.is_finite() { v } else { 0.0 };
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn clamp_u10(v: f32) -> u32 {
    let v = if v.is_finite() { v } else { 0.0 };
    (v.clamp(0.0, 1.0) * 1023.0).round() as u32
}

fn clamp_u16(v: f32) -> u16 {
    let v = if v.is_finite() { v } else { 0.0 };
    (v.clamp(0.0, 1.0) * 65535.0).round() as u16
}

fn rgb8_from_rgba(rgba: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity((rgba.len() / 4) * 3);
    for px in rgba.as_chunks::<4>().0 {
        out.extend_from_slice(&[clamp_u8(px[0]), clamp_u8(px[1]), clamp_u8(px[2])]);
    }
    out
}

fn exr_planes(rgba: &[f32]) -> Vec<u8> {
    let n = rgba.len() / 4;
    let mut planes = Vec::with_capacity(n * 12);
    for ch in [1usize, 2, 0] {
        for px in rgba.as_chunks::<4>().0 {
            let v = if px[ch].is_finite() { px[ch] } else { 0.0 };
            planes.extend_from_slice(&v.to_le_bytes());
        }
    }
    planes
}

fn write_exr_planes(w: u32, h: u32, planes: &[u8], path: &Path) -> Result<()> {
    let (temp, file) = vidcut_core::temp::file(path)?;
    drop(file);
    let fps = Rational::new(24, 1).unwrap();
    super::openexr::Writer::still((w, h), fps).write(planes, None, temp.path())?;
    temp.keep(path)?;
    Ok(())
}

fn encode_png(w: u32, h: u32, rgba: &[f32]) -> Result<Vec<u8>> {
    crate::init();
    let rgb = rgb8_from_rgba(rgba);
    encoded(crate::buffers::unpacked(
        format::Pixel::RGB24,
        (w, h),
        3,
        &rgb,
    ))
}

fn encode_jpeg(w: u32, h: u32, rgba: &[f32]) -> Result<Vec<u8>> {
    crate::init();
    let rgb = rgb8_from_rgba(rgba);
    let src = crate::buffers::unpacked(format::Pixel::RGB24, (w, h), 3, &rgb);
    let mut yuv = ffmpeg::frame::Video::new(format::Pixel::YUVJ444P, w, h);
    let mut scaler = ffmpeg::software::scaling::Context::get(
        format::Pixel::RGB24,
        w,
        h,
        format::Pixel::YUVJ444P,
        w,
        h,
        ffmpeg::software::scaling::Flags::BILINEAR,
    )
    .ctx(|| "converting still to JPEG color format".into())?;
    scaler
        .run(&src, &mut yuv)
        .ctx(|| "scaling still for JPEG".into())?;
    yuv.set_pts(Some(0));
    let codec = encoder::find_by_name("mjpeg")
        .ok_or_else(|| Error::Invalid("this FFmpeg has no JPEG encoder".into()))?;
    let mut ctx = codec::context::Context::new_with_codec(codec)
        .encoder()
        .video()
        .ctx(|| "creating JPEG encoder".into())?;
    ctx.set_width(w);
    ctx.set_height(h);
    ctx.set_format(format::Pixel::YUVJ444P);
    ctx.set_time_base(ffmpeg::Rational(1, 25));
    ctx.set_qmin(2);
    ctx.set_qmax(2);
    let mut enc = ctx.open_as(codec).ctx(|| "opening JPEG encoder".into())?;
    enc.send_frame(&yuv).ctx(|| "encoding JPEG".into())?;
    enc.send_eof().ctx(|| "encoding JPEG".into())?;
    let mut packet = ffmpeg::Packet::empty();
    enc.receive_packet(&mut packet)
        .ctx(|| "encoding JPEG".into())?;
    Ok(packet.data().unwrap_or_default().to_vec())
}

fn encode_tiff(w: u32, h: u32, rgba: &[f32]) -> Result<Vec<u8>> {
    let pixel_bytes = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(6))
        .ok_or_else(|| Error::Invalid("still image too large for TIFF".into()))?;
    let pixel_bytes_u32 = u32::try_from(pixel_bytes)
        .map_err(|_| Error::Invalid("still image too large for TIFF".into()))?;
    let ifd_offset = 8u32;
    let entries = 11u16;
    let bps_offset = ifd_offset + 2 + u32::from(entries) * 12 + 4;
    let sf_offset = bps_offset + 6;
    let pixel_offset = sf_offset + 6;
    let mut out = Vec::with_capacity(pixel_offset as usize + pixel_bytes);
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&ifd_offset.to_le_bytes());
    out.extend_from_slice(&entries.to_le_bytes());
    let mut tag = |id: u16, kind: u16, count: u32, val: u32| {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&val.to_le_bytes());
    };
    tag(256, 4, 1, w);
    tag(257, 4, 1, h);
    tag(258, 3, 3, bps_offset);
    tag(259, 3, 1, 1);
    tag(262, 3, 1, 2);
    tag(273, 4, 1, pixel_offset);
    tag(277, 3, 1, 3);
    tag(278, 4, 1, h);
    tag(279, 4, 1, pixel_bytes_u32);
    tag(284, 3, 1, 1);
    tag(339, 3, 3, sf_offset);
    out.extend_from_slice(&0u32.to_le_bytes());
    for _ in 0..3 {
        out.extend_from_slice(&16u16.to_le_bytes());
    }
    for _ in 0..3 {
        out.extend_from_slice(&1u16.to_le_bytes());
    }
    for px in rgba.as_chunks::<4>().0 {
        out.extend_from_slice(&clamp_u16(px[0]).to_le_bytes());
        out.extend_from_slice(&clamp_u16(px[1]).to_le_bytes());
        out.extend_from_slice(&clamp_u16(px[2]).to_le_bytes());
    }
    Ok(out)
}

fn encode_dpx(w: u32, h: u32, rgba: &[f32]) -> Result<Vec<u8>> {
    let pixel_bytes = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| Error::Invalid("still image too large for DPX".into()))?;
    let total = u32::try_from(2048 + pixel_bytes)
        .map_err(|_| Error::Invalid("still image too large for DPX".into()))?;
    let mut header = vec![0u8; 2048];
    let put_u32 =
        |buf: &mut [u8], at: usize, v: u32| buf[at..at + 4].copy_from_slice(&v.to_be_bytes());
    let put_u16 =
        |buf: &mut [u8], at: usize, v: u16| buf[at..at + 2].copy_from_slice(&v.to_be_bytes());
    header[0..4].copy_from_slice(b"SDPX");
    put_u32(&mut header, 4, 2048);
    header[8..12].copy_from_slice(b"V2.0");
    put_u32(&mut header, 16, total);
    put_u32(&mut header, 20, 1);
    put_u32(&mut header, 24, 1664);
    put_u32(&mut header, 28, 384);
    put_u16(&mut header, 768, 0);
    put_u16(&mut header, 770, 1);
    put_u32(&mut header, 772, w);
    put_u32(&mut header, 776, h);
    put_u32(&mut header, 780, 0);
    put_u32(&mut header, 784, 0);
    put_u32(&mut header, 788, 0.0f32.to_bits());
    put_u32(&mut header, 792, 1023);
    put_u32(&mut header, 796, 1.0f32.to_bits());
    header[800] = 50;
    header[801] = 2;
    header[802] = 2;
    header[803] = 10;
    put_u16(&mut header, 804, 1);
    put_u16(&mut header, 806, 0);
    put_u32(&mut header, 808, 2048);
    let mut out = Vec::with_capacity(2048 + pixel_bytes);
    out.extend_from_slice(&header);
    for px in rgba.as_chunks::<4>().0 {
        let word = (clamp_u10(px[0]) << 22) | (clamp_u10(px[1]) << 12) | (clamp_u10(px[2]) << 2);
        out.extend_from_slice(&word.to_be_bytes());
    }
    Ok(out)
}

fn encode_cin(w: u32, h: u32, rgba: &[f32]) -> Result<Vec<u8>> {
    let pixel_bytes = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| Error::Invalid("still image too large for Cineon".into()))?;
    let total = u32::try_from(2048 + pixel_bytes)
        .map_err(|_| Error::Invalid("still image too large for Cineon".into()))?;
    let mut header = vec![0u8; 2048];
    let put_u32 =
        |buf: &mut [u8], at: usize, v: u32| buf[at..at + 4].copy_from_slice(&v.to_be_bytes());
    put_u32(&mut header, 0, 0x802A_5FD7);
    put_u32(&mut header, 4, 2048);
    put_u32(&mut header, 8, 1024);
    put_u32(&mut header, 12, 1024);
    put_u32(&mut header, 20, total);
    header[24..28].copy_from_slice(b"V4.5");
    header[192] = 0;
    header[193] = 3;
    for (idx, desc) in [1u8, 2, 3].into_iter().enumerate() {
        let base = 196 + idx * 28;
        header[base] = 0;
        header[base + 1] = desc;
        header[base + 2] = 10;
        put_u32(&mut header, base + 4, w);
        put_u32(&mut header, base + 8, h);
        put_u32(&mut header, base + 12, 0.0f32.to_bits());
        put_u32(&mut header, base + 16, 0.0f32.to_bits());
        put_u32(&mut header, base + 20, 1023.0f32.to_bits());
        put_u32(&mut header, base + 24, 1.0f32.to_bits());
    }
    header[680] = 0;
    header[681] = 5;
    header[682] = 0;
    header[683] = 0;
    header[692] = 0;
    let mut out = Vec::with_capacity(2048 + pixel_bytes);
    out.extend_from_slice(&header);
    for px in rgba.as_chunks::<4>().0 {
        let word = (clamp_u10(px[0]) << 22) | (clamp_u10(px[1]) << 12) | (clamp_u10(px[2]) << 2);
        out.extend_from_slice(&word.to_be_bytes());
    }
    Ok(out)
}

fn decode_cin_floats(path: &Path) -> Result<(u32, u32, Vec<f32>)> {
    let bytes = std::fs::read(path)
        .map_err(|e| Error::Invalid(format!("reading {}: {e}", path.display())))?;
    if bytes.len() < 712 {
        return Err(Error::Invalid(format!(
            "{}: truncated Cineon header",
            path.display()
        )));
    }
    let magic = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let be = match magic {
        0x802A_5FD7 => true,
        0xD75F_2A80 => false,
        _ => {
            return Err(Error::Invalid(format!(
                "{}: invalid Cineon magic",
                path.display()
            )));
        }
    };
    let read_u32 = |at: usize| {
        let s = [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
        if be {
            u32::from_be_bytes(s)
        } else {
            u32::from_le_bytes(s)
        }
    };
    let offset = read_u32(4) as usize;
    let channels = bytes[193];
    let bits = bytes[198];
    let w = read_u32(200);
    let h = read_u32(204);
    let packing = bytes[681];
    let compression = bytes[692];
    if channels != 3 || w == 0 || h == 0 || compression != 0 || offset > bytes.len() {
        return Err(Error::Invalid(format!(
            "{}: unsupported Cineon layout",
            path.display()
        )));
    }
    let count = (w as usize)
        .checked_mul(h as usize)
        .ok_or_else(|| Error::Invalid(format!("{}: Cineon dimensions overflow", path.display())))?;
    let rgba_len = count
        .checked_mul(4)
        .ok_or_else(|| Error::Invalid(format!("{}: Cineon dimensions overflow", path.display())))?;
    let data = &bytes[offset..];
    if bits == 10 && matches!(packing, 5 | 6) {
        if data.len() < rgba_len {
            return Err(Error::Invalid(format!(
                "{}: truncated Cineon pixel data",
                path.display()
            )));
        }
        let mut rgba = Vec::with_capacity(rgba_len);
        for chunk in data[..rgba_len].as_chunks::<4>().0 {
            let word = if be {
                u32::from_be_bytes(*chunk)
            } else {
                u32::from_le_bytes(*chunk)
            };
            let (r, g, b) = if packing == 5 {
                (
                    (word >> 22) & 0x3FF,
                    (word >> 12) & 0x3FF,
                    (word >> 2) & 0x3FF,
                )
            } else {
                ((word >> 20) & 0x3FF, (word >> 10) & 0x3FF, word & 0x3FF)
            };
            rgba.extend_from_slice(&[r as f32 / 1023.0, g as f32 / 1023.0, b as f32 / 1023.0, 1.0]);
        }
        return Ok((w, h, rgba));
    }
    let rgb_len = count
        .checked_mul(3)
        .ok_or_else(|| Error::Invalid(format!("{}: Cineon dimensions overflow", path.display())))?;
    if bits == 8 && packing == 0 && data.len() >= rgb_len {
        let mut rgba = Vec::with_capacity(rgba_len);
        for chunk in data[..rgb_len].as_chunks::<3>().0 {
            rgba.extend_from_slice(&[
                f32::from(chunk[0]) / 255.0,
                f32::from(chunk[1]) / 255.0,
                f32::from(chunk[2]) / 255.0,
                1.0,
            ]);
        }
        return Ok((w, h, rgba));
    }
    Err(Error::Invalid(format!(
        "{}: unsupported Cineon bit depth or packing",
        path.display()
    )))
}

fn encode_ppm(w: u32, h: u32, rgba: &[f32]) -> Vec<u8> {
    let head = format!("P6\n{w} {h}\n255\n");
    let rgb = rgb8_from_rgba(rgba);
    let mut out = Vec::with_capacity(head.len() + rgb.len());
    out.extend_from_slice(head.as_bytes());
    out.extend_from_slice(&rgb);
    out
}

fn encode_bmp(w: u32, h: u32, rgba: &[f32]) -> Result<Vec<u8>> {
    let row_raw = (w as usize)
        .checked_mul(3)
        .ok_or_else(|| Error::Invalid("still image too large for BMP".into()))?;
    let row_stride = row_raw.div_ceil(4) * 4;
    let img_bytes = row_stride
        .checked_mul(h as usize)
        .ok_or_else(|| Error::Invalid("still image too large for BMP".into()))?;
    let file_size = u32::try_from(54 + img_bytes)
        .map_err(|_| Error::Invalid("still image too large for BMP".into()))?;
    let img_size_u32 = u32::try_from(img_bytes)
        .map_err(|_| Error::Invalid("still image too large for BMP".into()))?;
    let mut out = Vec::with_capacity(54 + img_bytes);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&img_size_u32.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    let pad = row_stride - row_raw;
    for y in (0..h as usize).rev() {
        for x in 0..w as usize {
            let base = (y * w as usize + x) * 4;
            out.push(clamp_u8(rgba[base + 2]));
            out.push(clamp_u8(rgba[base + 1]));
            out.push(clamp_u8(rgba[base]));
        }
        out.resize(out.len() + pad, 0);
    }
    Ok(out)
}

const XPM_CHARS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+_";

fn xpm_code(idx: usize) -> [u8; 2] {
    [XPM_CHARS[idx / 64], XPM_CHARS[idx % 64]]
}

fn encode_xpm(w: u32, h: u32, rgba: &[f32]) -> Vec<u8> {
    use std::collections::HashMap;
    use std::collections::hash_map::Entry;
    let rgb: Vec<[u8; 3]> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| [clamp_u8(px[0]), clamp_u8(px[1]), clamp_u8(px[2])])
        .collect();
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut index: HashMap<[u8; 3], usize> = HashMap::new();
    let mut exact = true;
    for &c in &rgb {
        if let Entry::Vacant(e) = index.entry(c) {
            if palette.len() >= 4096 {
                exact = false;
                break;
            }
            let i = palette.len();
            e.insert(i);
            palette.push(c);
        }
    }
    let quant = |c: [u8; 3]| -> [u8; 3] {
        let q = |v: u8| ((u16::from(v) * 15 + 127) / 255) as u8 * 17;
        [q(c[0]), q(c[1]), q(c[2])]
    };
    if !exact {
        palette.clear();
        index.clear();
        for &c in &rgb {
            let qc = quant(c);
            if let Entry::Vacant(e) = index.entry(qc) {
                let i = palette.len();
                e.insert(i);
                palette.push(qc);
            }
        }
    }
    let mut out = String::new();
    out.push_str(&format!("{}{} XPM {}{}\n", '/', '*', '*', '/'));
    out.push_str("static char *still[] = {\n");
    out.push_str(&format!("\"{w} {h} {} 2\",\n", palette.len()));
    for (i, [r, g, b]) in palette.iter().enumerate() {
        let code = xpm_code(i);
        let key = std::str::from_utf8(&code).unwrap_or("AA");
        out.push_str(&format!("\"{key} c #{r:02X}{g:02X}{b:02X}\",\n"));
    }
    for y in 0..h as usize {
        out.push('"');
        for x in 0..w as usize {
            let c = rgb[y * w as usize + x];
            let k = if exact { c } else { quant(c) };
            let i = index.get(&k).copied().unwrap_or(0);
            let code = xpm_code(i);
            out.push(code[0] as char);
            out.push(code[1] as char);
        }
        if y + 1 == h as usize {
            out.push_str("\"\n");
        } else {
            out.push_str("\",\n");
        }
    }
    out.push_str("};\n");
    out.into_bytes()
}

fn parse_xpm_hex(s: &str) -> Option<[f32; 3]> {
    let hex = s.strip_prefix('#')?;
    match hex.len() {
        3 => {
            let d = |i| u8::from_str_radix(&hex[i..i + 1], 16).ok();
            Some([
                f32::from(d(0)?) / 15.0,
                f32::from(d(1)?) / 15.0,
                f32::from(d(2)?) / 15.0,
            ])
        }
        6 => {
            let d = |i| u8::from_str_radix(&hex[i..i + 2], 16).ok();
            Some([
                f32::from(d(0)?) / 255.0,
                f32::from(d(2)?) / 255.0,
                f32::from(d(4)?) / 255.0,
            ])
        }
        12 => {
            let d = |i| u16::from_str_radix(&hex[i..i + 4], 16).ok();
            Some([
                f32::from(d(0)?) / 65535.0,
                f32::from(d(4)?) / 65535.0,
                f32::from(d(8)?) / 65535.0,
            ])
        }
        _ => None,
    }
}

fn decode_xpm_floats(path: &Path) -> Result<(u32, u32, Vec<f32>)> {
    use std::collections::HashMap;
    let text = std::fs::read_to_string(path)
        .map_err(|e| Error::Invalid(format!("reading {}: {e}", path.display())))?;
    let mut strings = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            let mut s = String::new();
            while let Some(ch) = chars.next() {
                if ch == '\\' {
                    if let Some(esc) = chars.next() {
                        s.push(esc);
                    }
                } else if ch == '"' {
                    break;
                } else {
                    s.push(ch);
                }
            }
            strings.push(s);
        }
    }
    let head = strings
        .first()
        .ok_or_else(|| Error::Invalid(format!("{}: missing XPM header", path.display())))?;
    let nums: Vec<usize> = head
        .split_whitespace()
        .take(4)
        .filter_map(|w| w.parse::<usize>().ok())
        .collect();
    if nums.len() < 4 || nums[0] == 0 || nums[1] == 0 || nums[2] == 0 || nums[3] == 0 {
        return Err(Error::Invalid(format!(
            "{}: invalid XPM header",
            path.display()
        )));
    }
    let (w, h, ncolors, cpp) = (nums[0], nums[1], nums[2], nums[3]);
    let w_u32 = u32::try_from(w)
        .map_err(|_| Error::Invalid(format!("{}: XPM width overflow", path.display())))?;
    let h_u32 = u32::try_from(h)
        .map_err(|_| Error::Invalid(format!("{}: XPM height overflow", path.display())))?;
    let needed = 1usize
        .checked_add(ncolors)
        .and_then(|n| n.checked_add(h))
        .ok_or_else(|| Error::Invalid(format!("{}: XPM header overflow", path.display())))?;
    let rgba_len = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| Error::Invalid(format!("{}: XPM dimensions overflow", path.display())))?;
    let min_row_bytes = w
        .checked_mul(cpp)
        .ok_or_else(|| Error::Invalid(format!("{}: XPM row width overflow", path.display())))?;
    if strings.len() < needed {
        return Err(Error::Invalid(format!(
            "{}: truncated XPM image",
            path.display()
        )));
    }
    if strings[1 + ncolors..needed]
        .iter()
        .any(|r| r.len() < min_row_bytes)
    {
        return Err(Error::Invalid(format!("{}: short XPM row", path.display())));
    }
    let mut palette: HashMap<String, [f32; 3]> = HashMap::with_capacity(ncolors);
    for entry in &strings[1..1 + ncolors] {
        let Some((end, ch)) = entry.char_indices().nth(cpp - 1) else {
            continue;
        };
        let cut = end + ch.len_utf8();
        let key = entry[..cut].to_string();
        let rest: Vec<&str> = entry[cut..].split_whitespace().collect();
        let mut color = [0.0f32; 3];
        let mut i = 0;
        while i + 1 < rest.len() {
            if matches!(rest[i], "c" | "g" | "g4" | "m") {
                let val = rest[i + 1];
                if let Some(rgb) = parse_xpm_hex(val) {
                    color = rgb;
                    if rest[i] == "c" {
                        break;
                    }
                } else if val.eq_ignore_ascii_case("white") {
                    color = [1.0, 1.0, 1.0];
                } else if val.eq_ignore_ascii_case("black") || val.eq_ignore_ascii_case("none") {
                    color = [0.0, 0.0, 0.0];
                }
                i += 2;
            } else {
                i += 1;
            }
        }
        palette.insert(key, color);
    }
    let mut rgba = Vec::with_capacity(rgba_len);
    for row in &strings[1 + ncolors..1 + ncolors + h] {
        let mut iter = row.chars();
        for _ in 0..w {
            let mut key = String::with_capacity(cpp);
            for _ in 0..cpp {
                let Some(ch) = iter.next() else {
                    return Err(Error::Invalid(format!("{}: short XPM row", path.display())));
                };
                key.push(ch);
            }
            let [r, g, b] = palette.get(&key).copied().unwrap_or([0.0, 0.0, 0.0]);
            rgba.extend_from_slice(&[r, g, b, 1.0]);
        }
    }
    Ok((w_u32, h_u32, rgba))
}

fn decode_ffmpeg_floats(path: &Path) -> Result<(u32, u32, Vec<f32>)> {
    crate::init();
    let mut input = format::input(path).ctx(|| format!("opening {}", path.display()))?;
    let stream = input
        .streams()
        .best(ffmpeg::media::Type::Video)
        .ok_or_else(|| Error::Invalid(format!("{}: no image stream", path.display())))?;
    let stream_index = stream.index();
    let ctx = codec::context::Context::from_parameters(stream.parameters())
        .ctx(|| format!("reading decoder parameters for {}", path.display()))?;
    let mut decoder = ctx
        .decoder()
        .video()
        .ctx(|| format!("opening image decoder for {}", path.display()))?;
    let mut frame = ffmpeg::frame::Video::empty();
    let mut decoded = false;
    for (s, packet) in input.packets() {
        if s.index() != stream_index {
            continue;
        }
        decoder
            .send_packet(&packet)
            .ctx(|| format!("decoding {}", path.display()))?;
        if decoder.receive_frame(&mut frame).is_ok() {
            decoded = true;
            break;
        }
    }
    if !decoded {
        let _ = decoder.send_eof();
        if decoder.receive_frame(&mut frame).is_ok() {
            decoded = true;
        }
    }
    if !decoded || frame.width() == 0 || frame.height() == 0 {
        return Err(Error::Invalid(format!(
            "{}: could not decode image",
            path.display()
        )));
    }
    let (w, h) = (frame.width(), frame.height());
    if frame.format() == format::Pixel::GBRPF32LE {
        let (fw, fh, rgb) = floats_of(&frame);
        let mut rgba = Vec::with_capacity(rgb.len() * 4);
        for [r, g, b] in rgb {
            rgba.extend_from_slice(&[r, g, b, 1.0]);
        }
        return Ok((fw, fh, rgba));
    }
    if let Ok(mut scaler) = ffmpeg::software::scaling::Context::get(
        frame.format(),
        w,
        h,
        format::Pixel::GBRPF32LE,
        w,
        h,
        ffmpeg::software::scaling::Flags::BILINEAR,
    ) {
        let mut float_frame = ffmpeg::frame::Video::new(format::Pixel::GBRPF32LE, w, h);
        scaler
            .run(&frame, &mut float_frame)
            .ctx(|| format!("converting {} to float RGB", path.display()))?;
        let (fw, fh, rgb) = floats_of(&float_frame);
        let mut rgba = Vec::with_capacity(rgb.len() * 4);
        for [r, g, b] in rgb {
            rgba.extend_from_slice(&[r, g, b, 1.0]);
        }
        return Ok((fw, fh, rgba));
    }
    let mut rgb16 = ffmpeg::frame::Video::new(format::Pixel::RGB48LE, w, h);
    let mut scaler = ffmpeg::software::scaling::Context::get(
        frame.format(),
        w,
        h,
        format::Pixel::RGB48LE,
        w,
        h,
        ffmpeg::software::scaling::Flags::BILINEAR,
    )
    .ctx(|| format!("converting {} to 16-bit RGB", path.display()))?;
    scaler
        .run(&frame, &mut rgb16)
        .ctx(|| format!("scaling {}", path.display()))?;
    let stride = rgb16.stride(0);
    let data = rgb16.data(0);
    let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let at = y * stride + x * 6;
            let r = f32::from(u16::from_le_bytes([data[at], data[at + 1]])) / 65535.0;
            let g = f32::from(u16::from_le_bytes([data[at + 2], data[at + 3]])) / 65535.0;
            let b = f32::from(u16::from_le_bytes([data[at + 4], data[at + 5]])) / 65535.0;
            rgba.extend_from_slice(&[r, g, b, 1.0]);
        }
    }
    Ok((w, h, rgba))
}

fn apply_lut_rgba(rgba: &mut [f32], lut: Option<&vidcut_core::cube::Cube>) {
    let Some(lut) = lut else {
        return;
    };
    for px in rgba.as_chunks_mut::<4>().0 {
        let [r, g, b] = lut.apply([px[0], px[1], px[2]]);
        px[0] = r;
        px[1] = g;
        px[2] = b;
    }
}

pub fn export_still_image(
    src_exr: &Path,
    format: vidcut_core::model::StillFormat,
    display_lut: Option<&vidcut_core::cube::Cube>,
    out: &Path,
) -> Result<()> {
    use vidcut_core::model::StillFormat;
    if format == StillFormat::Drx {
        return Ok(());
    }
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| Error::Invalid(format!("creating {}: {e}", parent.display())))?;
    }
    let (w, h, mut rgba) = exr_floats(src_exr)?;
    apply_lut_rgba(&mut rgba, display_lut);
    match format {
        StillFormat::Exr => {
            let planes = exr_planes(&rgba);
            write_exr_planes(w, h, &planes, out)
        }
        StillFormat::Png => {
            let bytes = encode_png(w, h, &rgba)?;
            vidcut_core::temp::write(out, &bytes)?;
            Ok(())
        }
        StillFormat::Jpeg => {
            let bytes = encode_jpeg(w, h, &rgba)?;
            vidcut_core::temp::write(out, &bytes)?;
            Ok(())
        }
        StillFormat::Tiff => {
            let bytes = encode_tiff(w, h, &rgba)?;
            vidcut_core::temp::write(out, &bytes)?;
            Ok(())
        }
        StillFormat::Dpx => {
            let bytes = encode_dpx(w, h, &rgba)?;
            vidcut_core::temp::write(out, &bytes)?;
            Ok(())
        }
        StillFormat::Cin => {
            let bytes = encode_cin(w, h, &rgba)?;
            vidcut_core::temp::write(out, &bytes)?;
            Ok(())
        }
        StillFormat::Ppm => {
            let bytes = encode_ppm(w, h, &rgba);
            vidcut_core::temp::write(out, &bytes)?;
            Ok(())
        }
        StillFormat::Bmp => {
            let bytes = encode_bmp(w, h, &rgba)?;
            vidcut_core::temp::write(out, &bytes)?;
            Ok(())
        }
        StillFormat::Xpm => {
            let bytes = encode_xpm(w, h, &rgba);
            vidcut_core::temp::write(out, &bytes)?;
            Ok(())
        }
        StillFormat::Drx => Ok(()),
    }
}

pub fn import_still_image(
    src_image: Option<&Path>,
    output_lut: Option<&vidcut_core::cube::Cube>,
    dest_dir: &Path,
) -> Result<String> {
    let (w, h, mut rgba) = match src_image {
        None => {
            let (w, h) = (160u32, 90u32);
            let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
            for _ in 0..w * h {
                rgba.extend_from_slice(&[0.08, 0.08, 0.08, 1.0]);
            }
            (w, h, rgba)
        }
        Some(path) => {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            match ext.as_deref() {
                Some("exr") => exr_floats(path)?,
                Some("cin") => decode_cin_floats(path).or_else(|_| decode_ffmpeg_floats(path))?,
                Some("xpm") => decode_xpm_floats(path).or_else(|_| decode_ffmpeg_floats(path))?,
                _ => decode_ffmpeg_floats(path)?,
            }
        }
    };
    apply_lut_rgba(&mut rgba, output_lut);
    let planes = exr_planes(&rgba);
    let mut seed = Vec::with_capacity(8 + planes.len());
    seed.extend_from_slice(&w.to_le_bytes());
    seed.extend_from_slice(&h.to_le_bytes());
    seed.extend_from_slice(&planes);
    let name = format!("{}.exr", vidcut_core::fingerprint::digest(&seed));
    std::fs::create_dir_all(dest_dir)
        .map_err(|e| Error::Invalid(format!("creating {}: {e}", dest_dir.display())))?;
    let dst = dest_dir.join(&name);
    if !dst.is_file() {
        write_exr_planes(w, h, &planes, &dst)?;
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exr_floats_reads_unclamped_float32_pixels() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hdr.exr");
        let (w, h) = (2u32, 2u32);
        let green = [0.25f32, 1.5, -0.2, 0.5];
        let blue = [0.1f32, 0.2, 0.8, 0.0];
        let red = [1.2f32, 0.0, 0.4, 0.75];
        let mut planes = Vec::with_capacity(48);
        for plane in [green, blue, red] {
            for v in plane {
                planes.extend_from_slice(&v.to_le_bytes());
            }
        }
        let fps = Rational::new(24, 1).unwrap();
        super::super::openexr::Writer::still((w, h), fps)
            .write(&planes, None, &path)
            .unwrap();
        let (rw, rh, rgba) = exr_floats(&path).unwrap();
        assert_eq!((rw, rh), (2, 2));
        assert_eq!(&rgba[0..4], &[1.2, 0.25, 0.1, 1.0]);
        assert_eq!(&rgba[4..8], &[0.0, 1.5, 0.2, 1.0]);
        assert_eq!(&rgba[8..12], &[0.4, -0.2, 0.8, 1.0]);
    }

    #[test]
    fn export_and_import_still_round_trips_all_image_formats() {
        use vidcut_core::model::StillFormat;
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.exr");
        let (w, h) = (4u32, 4u32);
        let mut rgba = Vec::with_capacity(64);
        for _ in 0..16 {
            rgba.extend_from_slice(&[0.8f32, 0.4, 0.2, 1.0]);
        }
        write_exr_planes(w, h, &exr_planes(&rgba), &src).unwrap();
        let cases = [
            (StillFormat::Exr, 0.001f32),
            (StillFormat::Png, 0.01),
            (StillFormat::Jpeg, 0.05),
            (StillFormat::Tiff, 0.002),
            (StillFormat::Dpx, 0.005),
            (StillFormat::Cin, 0.005),
            (StillFormat::Ppm, 0.01),
            (StillFormat::Bmp, 0.01),
            (StillFormat::Xpm, 0.01),
        ];
        let dest = dir.path().join("imported");
        for (fmt, tol) in cases {
            let out = dir.path().join(format!("out.{}", fmt.ext()));
            export_still_image(&src, fmt, None, &out).unwrap();
            let name = import_still_image(Some(&out), None, &dest).unwrap();
            let (rw, rh, got) = exr_floats(&dest.join(&name)).unwrap();
            assert_eq!((rw, rh), (4, 4), "format {}", fmt.ext());
            assert!((got[0] - 0.8).abs() <= tol, "{} r={}", fmt.ext(), got[0]);
            assert!((got[1] - 0.4).abs() <= tol, "{} g={}", fmt.ext(), got[1]);
            assert!((got[2] - 0.2).abs() <= tol, "{} b={}", fmt.ext(), got[2]);
        }
    }

    #[test]
    fn export_and_import_still_bake_cube_lut_and_placeholder() {
        use vidcut_core::model::StillFormat;
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.exr");
        let rgba = [0.8f32, 0.4, 0.2, 1.0].repeat(4);
        write_exr_planes(2, 2, &exr_planes(&rgba), &src).unwrap();
        let swap_rb = vidcut_core::cube::parse(
            b"LUT_3D_SIZE 2\n\
              0 0 0\n0 0 1\n0 1 0\n0 1 1\n\
              1 0 0\n1 0 1\n1 1 0\n1 1 1\n",
        )
        .unwrap();
        let baked_png = dir.path().join("baked.png");
        export_still_image(&src, StillFormat::Png, Some(&swap_rb), &baked_png).unwrap();
        let dest = dir.path().join("stills");
        let first = import_still_image(Some(&baked_png), None, &dest).unwrap();
        let (_, _, got) = exr_floats(&dest.join(&first)).unwrap();
        assert!((got[0] - 0.2).abs() <= 0.01);
        assert!((got[1] - 0.4).abs() <= 0.01);
        assert!((got[2] - 0.8).abs() <= 0.01);
        let unswapped = import_still_image(Some(&baked_png), Some(&swap_rb), &dest).unwrap();
        let (_, _, restored) = exr_floats(&dest.join(&unswapped)).unwrap();
        assert!((restored[0] - 0.8).abs() <= 0.01);
        assert!((restored[2] - 0.2).abs() <= 0.01);
        let blank = import_still_image(None, None, &dest).unwrap();
        let (pw, ph, _) = exr_floats(&dest.join(&blank)).unwrap();
        assert_eq!((pw, ph), (160, 90));
    }

    #[test]
    fn decode_xpm_and_cin_handle_utf8_and_reject_overflow_headers() {
        let dir = tempfile::tempdir().unwrap();
        let utf8_xpm = dir.path().join("utf8.xpm");
        std::fs::write(
            &utf8_xpm,
            "\"2 1 2 1\",\n\"é c #FF0000\",\n\"ß c #0000FF\",\n\"éß\"\n",
        )
        .unwrap();
        let (w, h, rgba) = decode_xpm_floats(&utf8_xpm).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(&rgba[0..4], &[1.0, 0.0, 0.0, 1.0]);
        assert_eq!(&rgba[4..8], &[0.0, 0.0, 1.0, 1.0]);
        let short_utf8 = dir.path().join("short.xpm");
        std::fs::write(&short_utf8, "\"2 1 1 2\",\n\"éa c #FFFFFF\",\n\"é\"\n").unwrap();
        assert!(decode_xpm_floats(&short_utf8).is_err());
        let bad_cin = dir.path().join("overflow.cin");
        let mut header = vec![0u8; 712];
        header[0..4].copy_from_slice(&0x802A_5FD7u32.to_be_bytes());
        header[4..8].copy_from_slice(&712u32.to_be_bytes());
        header[193] = 3;
        header[198] = 10;
        header[200..204].copy_from_slice(&0x4000_0000u32.to_be_bytes());
        header[204..208].copy_from_slice(&4u32.to_be_bytes());
        header[681] = 5;
        std::fs::write(&bad_cin, &header).unwrap();
        assert!(decode_cin_floats(&bad_cin).is_err());
    }
}
