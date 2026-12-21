use vidcut_project::image::Image;

use vidcut_project::model::{AlphaMode, ColorSpace};

use vidcut_media::decode::Decoder as _;
use vidcut_media::error::{Context, Error, Result};
use vidcut_media::ffmpeg::{
    self, codec, decoder, encoder, format, frame, media, software::scaling,
};

pub fn image(f: &frame::Video) -> Image {
    Image {
        width: f.width(),
        height: f.height(),
        rgba: vidcut_media::buffers::packed(f, 4),
    }
}

pub fn filmstrip(
    source: &vidcut_media::decode::Input,
    count: usize,
    max_w: u32,
    max_h: u32,
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
    look: Look<'_>,
) -> Result<(Vec<Image>, Vec<f64>)> {
    filmstrip_cached(
        source,
        count,
        max_w,
        max_h,
        decoder,
        look,
        &vidcut_media::MediaCaches::default(),
    )
}

pub fn filmstrip_cached(
    source: &vidcut_media::decode::Input,
    count: usize,
    max_w: u32,
    max_h: u32,
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
    look: Look<'_>,
    caches: &vidcut_media::MediaCaches,
) -> Result<(Vec<Image>, Vec<f64>)> {
    filmstrip_inner(source, count, max_w, max_h, None, decoder, look, caches)
}

pub fn filmstrip_pictures(
    source: &vidcut_media::decode::Input,
    pictures: u64,
    count: usize,
    max_w: u32,
    max_h: u32,
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
    look: Look<'_>,
) -> Result<(Vec<Image>, Vec<f64>)> {
    filmstrip_pictures_cached(
        source,
        pictures,
        count,
        max_w,
        max_h,
        decoder,
        look,
        &vidcut_media::MediaCaches::default(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn filmstrip_pictures_cached(
    source: &vidcut_media::decode::Input,
    pictures: u64,
    count: usize,
    max_w: u32,
    max_h: u32,
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
    look: Look<'_>,
    caches: &vidcut_media::MediaCaches,
) -> Result<(Vec<Image>, Vec<f64>)> {
    filmstrip_inner(
        source,
        count,
        max_w,
        max_h,
        Some(pictures),
        decoder,
        look,
        caches,
    )
}

#[allow(clippy::too_many_arguments)]
fn filmstrip_inner(
    source: &vidcut_media::decode::Input,
    count: usize,
    max_w: u32,
    max_h: u32,
    pictures: Option<u64>,
    gpu: Option<&vidcut_media::hw::GpuDecoder>,
    look: Look<'_>,
    caches: &vidcut_media::MediaCaches,
) -> Result<(Vec<Image>, Vec<f64>)> {
    if gpu.is_some()
        && let Ok(Some(strip)) =
            strip_on(source, (count, max_w, max_h), pictures, gpu, look, caches)
    {
        return Ok(strip);
    }
    strip_on(source, (count, max_w, max_h), pictures, None, look, caches)
        .map(Option::unwrap_or_default)
}

fn strip_on(
    source: &vidcut_media::decode::Input,
    (count, max_w, max_h): (usize, u32, u32),
    pictures: Option<u64>,
    gpu: Option<&vidcut_media::hw::GpuDecoder>,
    (space, alpha, lut): Look<'_>,
    caches: &vidcut_media::MediaCaches,
) -> Result<Option<(Vec<Image>, Vec<f64>)>> {
    if pictures == Some(0) {
        return Ok(Some((Vec::new(), Vec::new())));
    }
    let lut = lut.cloned();
    let path = source.path();
    let mut input = source.open()?;
    let stream = input
        .streams()
        .best(media::Type::Video)
        .ok_or_else(|| Error::Invalid(format!("{}: no video stream", path.display())))?;
    let index = stream.index();
    let codec_id = stream.parameters().id();
    let tb = f64::from(stream.time_base());
    let start = Some(stream.start_time())
        .filter(|&t| t != ffmpeg::ffi::AV_NOPTS_VALUE)
        .map_or(0.0, |t| t as f64 * tb);
    let mut duration = match stream.duration() {
        d if d > 0 => d as f64 * tb,
        _ => input.duration().max(0) as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE),
    };
    let mut ctx = codec::context::Context::from_parameters(stream.parameters())
        .ctx(|| "creating video decoder context".into())?;
    unsafe {
        let raw = ctx.as_mut_ptr();
        (*raw).pkt_timebase = stream.time_base().into();
        (*raw).skip_frame = ffmpeg::ffi::AVDiscard::AVDISCARD_NONREF;
        (*raw).skip_loop_filter = ffmpeg::ffi::AVDiscard::AVDISCARD_ALL;
    }
    let mut decoder =
        vidcut_media::decode::open_video(ctx, codec_id, gpu, || caches.h264_open_gop(source))?;
    vidcut_media::sound::discard_others(&input, index);

    let rotation =
        vidcut_media::decode::stream_rotation(&input.stream(index).expect("found").parameters());
    let (w, h) = (decoder.width().max(1), decoder.height().max(1));
    let sar = decoder.aspect_ratio();
    let sar = (sar.numerator(), sar.denominator());
    let (tw, th) = if rotation % 180 == 90 {
        vidcut_project::place::fit(h, w, (sar.1, sar.0), max_w, max_h)
    } else {
        vidcut_project::place::fit(w, h, sar, max_w, max_h)
    };
    let mut fit = Fit {
        drawn: None,
        space,
        alpha,
        lut,
        path: path.to_path_buf(),
    };

    let rate = source.rate().map_or(0.0, f64::from);
    let pictures = pictures.filter(|n| *n > 0);
    if let Some(n) = pictures
        && rate > 0.0
    {
        let span = n as f64 / rate;
        duration = if duration > 0.0 {
            duration.min(span)
        } else {
            span
        };
    }
    let spacing = duration / count.max(1) as f64;
    let told = std::cell::Cell::new(false);
    let refused = |f: &frame::Video| {
        if told.replace(true) {
            return false;
        }
        let on = vidcut_media::decode::decoded_on(f, gpu);
        vidcut_log::debug!("{}: filmstrip on {on}", path.display());
        gpu.is_some() && vidcut_media::decode::decoder_of(f).is_none()
    };
    let mut images = Vec::with_capacity(count);
    let mut times = Vec::with_capacity(count);
    let mut position: Option<f64> = None;
    for i in 0..count {
        vidcut_media::first::wait()?;
        let t = duration * (i as f64 + 0.5) / count as f64;
        if let Some(n) = pictures
            && rate > 0.0
        {
            let k = ((t * rate).floor().max(0.0) as u64).min(n - 1);
            match one_sequence_picture(&mut input, &mut decoder, index, k) {
                Some(decoded) => {
                    if refused(&decoded) {
                        return Ok(None);
                    }
                    keep(
                        &mut images,
                        &mut times,
                        &mut fit,
                        &decoded,
                        (rotation, tw, th),
                        k as f64 / rate,
                    )?
                }
                None if images.is_empty() => break,
                None => {}
            }
            continue;
        }
        let from = match i {
            0 if rate > 0.0 => ((t * rate).floor() - 0.5) / rate,
            _ => t - spacing / 2.0,
        };
        let near_ahead = position.is_some_and(|p| p <= t && t - p <= 3.0);
        if !near_ahead {
            let ts = ((start + t) * f64::from(ffmpeg::ffi::AV_TIME_BASE)) as i64;
            let _ = input.seek(ts, ..ts);
            decoder.flush();
        }
        let mut picked = None;
        for decoded_frames in 0.. {
            let Some(f) = next_frame(&mut input, &mut decoder, index)? else {
                break;
            };
            let ft = f.timestamp().map_or(t, |ts| ts as f64 * tb - start);
            position = Some(ft);
            let done = ft >= from || decoded_frames >= 300;
            picked = Some((f, ft));
            if done {
                break;
            }
        }
        let Some((decoded, at)) = picked else { break };
        if refused(&decoded) {
            return Ok(None);
        }
        keep(
            &mut images,
            &mut times,
            &mut fit,
            &decoded,
            (rotation, tw, th),
            at,
        )?;
    }
    if gpu.is_some() && images.is_empty() {
        return Ok(None);
    }
    Ok(Some((images, times)))
}

fn keep(
    images: &mut Vec<Image>,
    times: &mut Vec<f64>,
    fit: &mut Fit,
    decoded: &frame::Video,
    place: (u16, u32, u32),
    t: f64,
) -> Result<()> {
    images.push(fit.picture(decoded, place)?);
    times.push(t);
    Ok(())
}

pub(crate) type Look<'a> = (ColorSpace, AlphaMode, Option<&'a crate::screen::Lut>);

struct Fit {
    drawn: Option<crate::make::Single>,
    space: ColorSpace,
    alpha: AlphaMode,
    lut: Option<crate::screen::Lut>,
    path: std::path::PathBuf,
}

impl Fit {
    fn picture(&mut self, decoded: &frame::Video, place: (u16, u32, u32)) -> Result<Image> {
        let (rotation, tw, th) = place;
        let retagged;
        let decoded = if self.space.is_tagged() {
            decoded
        } else {
            let mut f = vidcut_media::buffers::frame_ref(decoded)?;
            vidcut_media::color::retag(&mut f, self.space);
            retagged = f;
            &retagged
        };
        let single = match &mut self.drawn {
            Some(single) => single,
            None => self.drawn.insert(crate::make::Single::new(
                vidcut_media::decode::Reading::Frames,
            )?),
        };
        let out = single.draw(
            decoded,
            rotation,
            (tw, th),
            format::Pixel::RGBA,
            &self.path,
            (self.alpha, self.lut.as_ref()),
        )?;
        Ok(image(&out))
    }
}

fn one_sequence_picture(
    input: &mut format::context::Input,
    decoder: &mut vidcut_media::decode::VideoDecoder,
    stream: usize,
    index: u64,
) -> Option<frame::Video> {
    decoder.flush();
    let found = unsafe {
        ffmpeg::ffi::avformat_seek_file(
            input.as_mut_ptr(),
            stream as i32,
            i64::MIN,
            index as i64,
            index as i64,
            0,
        ) >= 0
    };
    decoder.flush();
    if !found {
        return None;
    }
    let mut packet = ffmpeg::Packet::empty();
    loop {
        match packet.read(input) {
            Ok(()) if packet.stream() == stream => break,
            Ok(()) => continue,
            Err(_) => return None,
        }
    }
    if decoder.send_packet(&packet).is_err() {
        return None;
    }
    let mut frame = frame::Video::empty();
    match decoder.receive_frame(&mut frame) {
        Ok(()) => Some(frame),
        Err(ffmpeg::Error::Other {
            errno: ffmpeg::util::error::EAGAIN,
        }) => {
            if decoder.send_eof().is_err() {
                return None;
            }
            decoder.receive_frame(&mut frame).ok().map(|()| frame)
        }
        Err(_) => None,
    }
}

const MAGIC: &[u8; 4] = b"vct2";

const JPEG_QSCALE: i32 = 4;

pub fn to_bytes(images: &[Image], times: &[f64]) -> Result<Vec<u8>> {
    let first = images
        .first()
        .ok_or_else(|| Error::Invalid("no pictures to keep".into()))?;
    let (w, h) = (first.width, first.height);
    let size = w as usize * h as usize * 4;
    if times.len() != images.len()
        || images
            .iter()
            .any(|i| i.width != w || i.height != h || i.rgba.len() != size)
    {
        return Err(Error::Invalid(
            "a filmstrip's pictures must share one size and have a time each".into(),
        ));
    }
    let count = u32::try_from(images.len()).unwrap_or(u32::MAX);
    let strip_h = h
        .checked_mul(count)
        .filter(|&s| s <= 65_535)
        .ok_or_else(|| Error::Invalid("filmstrip too tall for a JPEG".into()))?;
    let rgba: Vec<u8> = images.iter().flat_map(|i| i.rgba.iter().copied()).collect();
    let jpeg = jpeg(w, strip_h, &rgba)?;
    let len = u32::try_from(jpeg.len()).map_err(|_| Error::Invalid("JPEG too large".into()))?;
    let mut out = Vec::with_capacity(20 + 8 * times.len() + jpeg.len());
    out.extend_from_slice(MAGIC);
    for v in [w, h, count, len] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for t in times {
        out.extend_from_slice(&t.to_le_bytes());
    }
    out.extend_from_slice(&jpeg);
    Ok(out)
}

pub fn from_bytes(bytes: &[u8]) -> Option<(Vec<Image>, Vec<f64>)> {
    let rest = bytes.strip_prefix(MAGIC)?;
    let (head, rest) = rest.split_first_chunk::<16>()?;
    let [w, h, n, len] =
        [0, 4, 8, 12].map(|i| u32::from_le_bytes(head[i..i + 4].try_into().expect("four bytes")));
    if w == 0 || h == 0 || n == 0 {
        return None;
    }
    let (times, jpeg) = rest.split_at_checked(8 * n as usize)?;
    if jpeg.len() != len as usize {
        return None;
    }
    let times: Vec<f64> = times
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| f64::from_le_bytes(*b))
        .collect();
    let rgba = unjpeg(jpeg, w, h.checked_mul(n)?)?;
    let images = rgba
        .chunks_exact(w as usize * h as usize * 4)
        .map(|c| Image {
            width: w,
            height: h,
            rgba: c.to_vec(),
        })
        .collect();
    Some((images, times))
}

fn jpeg(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    vidcut_media::init();
    let src = vidcut_media::buffers::unpacked(format::Pixel::RGBA, (width, height), 4, rgba);
    let mut yuv = frame::Video::empty();
    scaling::Context::get(
        format::Pixel::RGBA,
        width,
        height,
        format::Pixel::YUVJ420P,
        width,
        height,
        scaling::Flags::BICUBIC | scaling::Flags::ACCURATE_RND | scaling::Flags::FULL_CHR_H_INT,
    )
    .and_then(|mut s| s.run(&src, &mut yuv))
    .ctx(|| "converting thumbnails for JPEG".into())?;
    yuv.set_pts(Some(0));
    let codec = encoder::find(codec::Id::MJPEG)
        .ok_or_else(|| Error::Invalid("this FFmpeg has no JPEG encoder".into()))?;
    let mut ctx = codec::context::Context::new_with_codec(codec)
        .encoder()
        .video()
        .ctx(|| "creating JPEG encoder".into())?;
    ctx.set_width(width);
    ctx.set_height(height);
    ctx.set_format(format::Pixel::YUVJ420P);
    ctx.set_time_base(ffmpeg::Rational(1, 25));
    let quality = JPEG_QSCALE * ffmpeg::ffi::FF_QP2LAMBDA;
    unsafe {
        let raw = ctx.as_mut_ptr();
        (*raw).flags |= ffmpeg::ffi::AV_CODEC_FLAG_QSCALE as i32;
        (*raw).global_quality = quality;
        (*raw).color_range = ffmpeg::ffi::AVColorRange::AVCOL_RANGE_JPEG;
        (*yuv.as_mut_ptr()).quality = quality;
    }
    let mut enc = ctx.open_as(codec).ctx(|| "opening JPEG encoder".into())?;
    enc.send_frame(&yuv).ctx(|| "encoding JPEG".into())?;
    enc.send_eof().ctx(|| "encoding JPEG".into())?;
    let mut packet = ffmpeg::Packet::empty();
    enc.receive_packet(&mut packet)
        .ctx(|| "encoding JPEG".into())?;
    Ok(packet.data().unwrap_or_default().to_vec())
}

fn unjpeg(jpeg: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    vidcut_media::init();
    let codec = decoder::find(codec::Id::MJPEG)?;
    let mut dec = codec::context::Context::new_with_codec(codec)
        .decoder()
        .video()
        .ok()?;
    dec.send_packet(&ffmpeg::Packet::copy(jpeg)).ok()?;
    dec.send_eof().ok()?;
    let mut f = frame::Video::empty();
    dec.receive_frame(&mut f).ok()?;
    if (f.width(), f.height()) != (width, height) {
        return None;
    }
    let full = unsafe { (*f.as_ptr()).color_range } == ffmpeg::ffi::AVColorRange::AVCOL_RANGE_JPEG;
    match f.format() {
        format::Pixel::YUV420P if full => f.set_format(format::Pixel::YUVJ420P),
        format::Pixel::YUV422P if full => f.set_format(format::Pixel::YUVJ422P),
        format::Pixel::YUV444P if full => f.set_format(format::Pixel::YUVJ444P),
        _ => {}
    }
    let mut rgba = frame::Video::empty();
    scaling::Context::get(
        f.format(),
        width,
        height,
        format::Pixel::RGBA,
        width,
        height,
        scaling::Flags::BICUBIC | scaling::Flags::ACCURATE_RND | scaling::Flags::FULL_CHR_H_INT,
    )
    .and_then(|mut s| s.run(&f, &mut rgba))
    .ok()?;
    Some(vidcut_media::buffers::packed(&rgba, 4))
}

fn next_frame(
    input: &mut format::context::Input,
    decoder: &mut vidcut_media::decode::VideoDecoder,
    index: usize,
) -> Result<Option<frame::Video>> {
    let mut eof = false;
    loop {
        vidcut_media::first::wait()?;
        let mut f = frame::Video::empty();
        match decoder.receive_frame(&mut f) {
            Ok(()) => return Ok(Some(f)),
            Err(ffmpeg::Error::Eof) => return Ok(None),
            Err(ffmpeg::Error::Other {
                errno: ffmpeg::util::error::EAGAIN,
            }) => {}
            Err(_) => {}
        }
        if eof {
            return Ok(None);
        }
        loop {
            let mut packet = ffmpeg::Packet::empty();
            match packet.read(input) {
                Ok(()) if packet.stream() == index => {
                    let _ = decoder.send_packet(&packet);
                    break;
                }
                Ok(()) => continue,
                Err(ffmpeg::Error::Eof) => {
                    let _ = decoder.send_eof();
                    eof = true;
                    break;
                }
                Err(e) => {
                    return Err(Error::Ffmpeg {
                        context: "reading packet".into(),
                        source: e,
                    });
                }
            }
        }
    }
}
