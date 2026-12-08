use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use vidcut_core::lru::{ByBytes, Lru};
use vidcut_core::model::{BrushImage, ClipExtend, Hdr, ImageEdges, ImageSampling, TimelineSpace};

use crate::color::{Colors, Matrix, ShaderColors};
use crate::decode::{Input, Reading, VideoReader};
use crate::ffmpeg::{self, format, frame, software::scaling};

use super::text_plus::Imaged;

const BRUSH_SIZE: u32 = 128;
const BRUSHES_KEPT: usize = 32;
const CLIP_META_KEPT: usize = 32;
const CLIP_READERS_KEPT: usize = 4;
const CLIP_IMAGES_BYTES: usize = 64 << 20;
const CLIP_ENTRY_BYTES: usize = 256;
const AREA_MOST: f64 = 32.0;
const SEEK_THRESHOLD: u64 = 8;

#[derive(Debug, Clone)]
pub(super) struct PictureBuffer {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[f32; 4]>,
}

impl PictureBuffer {
    pub(super) fn clear() -> Self {
        Self {
            width: 1,
            height: 1,
            pixels: vec![[0.0; 4]],
        }
    }

    fn bytes(&self) -> usize {
        self.pixels.len() * 16 + CLIP_ENTRY_BYTES
    }
}

#[derive(Debug, Clone, Copy)]
struct ClipMeta {
    count: u64,
    fps: Option<(i32, i32)>,
}

struct CachedReader {
    reader: VideoReader,
    next_idx: u64,
}

type BrushKey = (BrushImage, [u32; 3]);
type MetaKey = (PathBuf, u64, i64);
type ReaderKey = (PathBuf, u64, i64, bool, String);
type FrameKey = (PathBuf, u64, i64, u64, TimelineSpace);

static BRUSHES: OnceLock<Mutex<Lru<BrushKey, Arc<PictureBuffer>, BRUSHES_KEPT>>> = OnceLock::new();
static CLIP_METAS: OnceLock<Mutex<Lru<MetaKey, Option<ClipMeta>, CLIP_META_KEPT>>> =
    OnceLock::new();
static CLIP_READERS: OnceLock<Mutex<Lru<ReaderKey, CachedReader, CLIP_READERS_KEPT>>> =
    OnceLock::new();
static CLIP_FRAMES: OnceLock<Mutex<ByBytes<FrameKey, Arc<PictureBuffer>>>> = OnceLock::new();

pub(super) fn file_stamp(path: &Path) -> Option<(u64, i64)> {
    let meta = std::fs::metadata(path).ok()?;
    let secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0);
    Some((meta.len(), secs))
}

pub(super) fn clip_frame_index(target: i64, count: u64, extend: ClipExtend) -> Option<u64> {
    if count == 0 {
        return None;
    }
    if count == 1 {
        return match extend {
            ClipExtend::Black if target != 0 => None,
            _ => Some(0),
        };
    }
    let last = count as i64 - 1;
    match extend {
        ClipExtend::Hold => Some(target.clamp(0, last) as u64),
        ClipExtend::Loop => Some(target.rem_euclid(count as i64) as u64),
        ClipExtend::PingPong => {
            let period = 2 * last;
            let m = target.rem_euclid(period);
            Some(if m <= last { m } else { period - m } as u64)
        }
        ClipExtend::Black => (0..=last).contains(&target).then_some(target as u64),
    }
}

pub(super) fn brush_picture(kind: BrushImage, ink: [f32; 3]) -> Arc<PictureBuffer> {
    let key = (kind, ink.map(f32::to_bits));
    let cache = BRUSHES.get_or_init(|| Mutex::new(Lru::default()));
    if let Some(hit) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Arc::clone(hit);
    }
    let made = Arc::new(build_brush(kind, ink));
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, Arc::clone(&made));
    made
}

fn build_brush(kind: BrushImage, ink: [f32; 3]) -> PictureBuffer {
    let n = BRUSH_SIZE as usize;
    let inv = 1.0 / f64::from(BRUSH_SIZE);
    let half = f64::from(BRUSH_SIZE) * 0.5;
    let aa = |d: f64| (d * half + 0.5).clamp(0.0, 1.0);
    let mut pixels = Vec::with_capacity(n * n);
    for j in 0..n {
        let v = (j as f64 + 0.5) * inv;
        let dy = 2.0 * v - 1.0;
        for i in 0..n {
            let u = (i as f64 + 0.5) * inv;
            let dx = 2.0 * u - 1.0;
            let r = dx.hypot(dy);
            let a = match kind {
                BrushImage::SoftCircle => {
                    let t = (1.0 - r).clamp(0.0, 1.0);
                    t * t * (3.0 - 2.0 * t)
                }
                BrushImage::Circle => aa(0.85 - r),
                BrushImage::Square => aa(0.75 - dx.abs()).min(aa(0.75 - dy.abs())),
                BrushImage::Horizontal => aa(0.25 - dy.abs()),
                BrushImage::Vertical => aa(0.25 - dx.abs()),
                BrushImage::Cross => aa(0.25 - dx.abs()).max(aa(0.25 - dy.abs())),
                BrushImage::Checker => {
                    let cell = ((u * 4.0).floor() as u32 + (v * 4.0).floor() as u32) % 2;
                    if cell == 0 { 1.0 } else { 0.0 }
                }
                BrushImage::Stripes => {
                    if ((v * 8.0).floor() as u32).is_multiple_of(2) {
                        1.0
                    } else {
                        0.0
                    }
                }
                BrushImage::Rings => {
                    if r <= 1.0 {
                        0.5 + 0.5 * (r * 4.0 * std::f64::consts::PI).cos()
                    } else {
                        0.0
                    }
                }
            } as f32;
            pixels.push([ink[0] * a, ink[1] * a, ink[2] * a, a]);
        }
    }
    PictureBuffer {
        width: BRUSH_SIZE,
        height: BRUSH_SIZE,
        pixels,
    }
}

fn probe_meta(path: &Path, (size, mtime): (u64, i64)) -> Option<ClipMeta> {
    let key = (path.to_path_buf(), size, mtime);
    let cache = CLIP_METAS.get_or_init(|| Mutex::new(Lru::default()));
    if let Some(hit) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return *hit;
    }
    let meta = crate::probe::probe(path, None)
        .ok()
        .and_then(|info| info.video)
        .map(|v| {
            let fps = match (v.avg_frame_rate, v.r_frame_rate) {
                ((n, d), _) if n > 0 && d > 0 => Some((n, d)),
                (_, (n, d)) if n > 0 && d > 0 => Some((n, d)),
                _ => None,
            };
            let count = if v.still {
                1
            } else if let Some(n) = v.frames.filter(|&n| n > 0) {
                n as u64
            } else if let (Some(dur), Some((n, d))) = (v.duration_secs.filter(|d| *d > 0.0), fps) {
                (dur * f64::from(n) / f64::from(d)).round().max(1.0) as u64
            } else {
                1
            };
            ClipMeta { count, fps }
        });
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, meta);
    meta
}

pub(super) fn clip_picture(
    path: &Path,
    stamp: Option<(u64, i64)>,
    target: i64,
    extend: ClipExtend,
    timeline: TimelineSpace,
) -> Option<Arc<PictureBuffer>> {
    let stamp = stamp.or_else(|| file_stamp(path))?;
    let meta = probe_meta(path, stamp)?;
    let Some(frame_idx) = clip_frame_index(target, meta.count, extend) else {
        return Some(Arc::new(PictureBuffer::clear()));
    };
    let key = (path.to_path_buf(), stamp.0, stamp.1, frame_idx, timeline);
    let cache = CLIP_FRAMES.get_or_init(|| Mutex::new(ByBytes::default()));
    if let Some(hit) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Some(Arc::clone(hit));
    }
    let decoded = Arc::new(decode_clip_frame(path, stamp, frame_idx, meta, timeline)?);
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    guard.insert(key, Arc::clone(&decoded), decoded.bytes());
    guard.fit(CLIP_IMAGES_BYTES);
    Some(decoded)
}

fn open_reader(path: &Path, gpu_on: bool) -> Option<VideoReader> {
    crate::init();
    let input = Input::file(path);
    let gpu = gpu_on.then(crate::hw::GpuDecoder::best).flatten();
    VideoReader::open_as(&input, gpu.as_ref(), Reading::Stream).ok()
}

fn target_pts_for(
    first_pts: i64,
    frame_idx: u64,
    (num, den): (i32, i32),
    (tb_num, tb_den): (i32, i32),
) -> Option<i64> {
    if num <= 0 || den <= 0 || tb_num <= 0 || tb_den <= 0 {
        return None;
    }
    let step = i128::from(frame_idx) * i128::from(den) * i128::from(tb_den)
        / (i128::from(num) * i128::from(tb_num));
    i64::try_from(step)
        .ok()
        .map(|s| first_pts.saturating_add(s))
}

fn read_frame(
    cached: &mut CachedReader,
    path: &Path,
    gpu_on: bool,
    frame_idx: u64,
    fps: Option<(i32, i32)>,
) -> Option<frame::Video> {
    if frame_idx >= cached.next_idx && frame_idx - cached.next_idx <= SEEK_THRESHOLD {
        let mut last = None;
        while cached.next_idx <= frame_idx {
            match cached.reader.next_frame().ok()? {
                Some(f) => {
                    last = Some(f);
                    cached.next_idx += 1;
                }
                None => break,
            }
        }
        if last.is_some() {
            return last;
        }
    }
    let origin = cached
        .reader
        .first_pts()
        .or_else(|| cached.reader.start_pts())
        .unwrap_or(0);
    if frame_idx == 0 {
        if cached.reader.seek(origin).is_ok()
            && let Ok(Some(f)) = cached.reader.next_frame()
        {
            cached.next_idx = 1;
            return Some(f);
        }
    } else if let Some(fps) = fps {
        let tb = cached.reader.time_base();
        if let Some(target) =
            target_pts_for(origin, frame_idx, fps, (tb.numerator(), tb.denominator()))
            && cached.reader.seek(target).is_ok()
            && let Ok(Some(f)) = cached.reader.next_frame()
        {
            cached.next_idx = frame_idx + 1;
            return Some(f);
        }
    }
    cached.reader = open_reader(path, gpu_on)?;
    cached.next_idx = 0;
    let mut last = None;
    for _ in 0..=frame_idx {
        match cached.reader.next_frame().ok()? {
            Some(f) => {
                last = Some(f);
                cached.next_idx += 1;
            }
            None => break,
        }
    }
    last
}

fn decode_clip_frame(
    path: &Path,
    stamp: (u64, i64),
    frame_idx: u64,
    meta: ClipMeta,
    timeline: TimelineSpace,
) -> Option<PictureBuffer> {
    let gpu_on = crate::gpus::decoding();
    let reader_key = (
        path.to_path_buf(),
        stamp.0,
        stamp.1,
        gpu_on,
        crate::gpus::chosen_id(),
    );
    let readers = CLIP_READERS.get_or_init(|| Mutex::new(Lru::default()));
    let mut cached = if meta.count > 1 {
        readers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&reader_key)
            .map(|(_, r)| r)
    } else {
        None
    }
    .or_else(|| {
        Some(CachedReader {
            reader: open_reader(path, gpu_on)?,
            next_idx: 0,
        })
    })?;
    let rotation = cached.reader.rotation();
    let frame = read_frame(&mut cached, path, gpu_on, frame_idx, meta.fps);
    if meta.count > 1 && frame.is_some() {
        readers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(reader_key, cached);
    }
    frame_to_picture(frame?, rotation, timeline)
}

fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exp = u32::from((bits >> 10) & 0x1f);
    let mant = u32::from(bits & 0x3ff);
    let out = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            let mut e = 127 - 14;
            let mut m = mant;
            while (m & 0x400) == 0 {
                m <<= 1;
                e -= 1;
            }
            sign | (e << 23) | ((m & 0x3ff) << 13)
        }
    } else if exp == 31 {
        sign | (0xff << 23) | (mant << 13)
    } else {
        sign | ((exp + 127 - 15) << 23) | (mant << 13)
    };
    f32::from_bits(out)
}

fn signed_pow(v: f64, g: f64) -> f64 {
    if v == 0.0 {
        0.0
    } else {
        v.signum() * v.abs().powf(g)
    }
}

fn di_decode(c: f64) -> f64 {
    if c > 0.02740668 {
        2.0_f64.powf(c / 0.07329248 - 7.0) - 0.0075
    } else {
        c / 10.44426855
    }
}

fn di_encode(l: f64) -> f64 {
    if l > 0.00262409 {
        ((l + 0.0075).max(1e-30).log2() + 7.0) * 0.07329248
    } else {
        l * 10.44426855
    }
}

fn pq_decode(c: f64) -> f64 {
    let e = c.max(0.0).powf(1.0 / 78.84375);
    let num = (e - 0.8359375).max(0.0);
    let den = (18.8515625 - 18.6875 * e).max(1e-38);
    (num / den).powf(1.0 / 0.1593017578125)
}

fn pq_encode(c: f64) -> f64 {
    let y = c.max(0.0).powf(0.1593017578125);
    ((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y)).powf(78.84375)
}

fn hlg_scene(c: f64) -> f64 {
    if c <= 0.5 {
        c * c.abs() / 3.0
    } else {
        (((c - 0.55991073) / 0.17883277).exp() + 0.28466892) / 12.0
    }
}

fn hlg_signal(l: f64) -> f64 {
    if l <= 1.0 / 12.0 {
        l.signum() * (3.0 * l.abs()).sqrt()
    } else {
        0.17883277 * (12.0 * l - 0.28466892).max(1e-30).ln() + 0.55991073
    }
}

fn tone_mapped_linear(c: [f64; 3], tone: [f64; 4]) -> [f64; 3] {
    let sig = c[0].max(c[1]).max(c[2]).max(1e-6);
    let mapped = if sig <= tone[0] {
        sig
    } else {
        tone[1] * (sig + tone[2]) / (sig + tone[3])
    };
    let scale = mapped / sig;
    [c[0] * scale, c[1] * scale, c[2] * scale]
}

struct ColorConverter {
    passthrough: bool,
    src_linear: bool,
    src_colors: Colors,
    shader: ShaderColors,
    gamut: [[f64; 3]; 3],
    timeline: TimelineSpace,
}

impl ColorConverter {
    fn new(src: &frame::Video, timeline: TimelineSpace) -> Self {
        let src_colors = crate::color::colors_of(src);
        // SAFETY: reading the color transfer field of a live FFmpeg frame.
        let trc = unsafe { (*src.as_ptr()).color_trc };
        let src_linear = trc == ffmpeg::ffi::AVColorTransferCharacteristic::AVCOL_TRC_LINEAR;
        let src_space = crate::color::Source::of(src).timeline_space();
        let passthrough = !src_linear
            && src_space == timeline
            && src_colors.gamma26 == (timeline.gamma() == Some(2.6));
        Self {
            passthrough,
            src_linear,
            src_colors,
            shader: crate::color::shader_colors(src_colors),
            gamut: crate::color::to_timeline(src_colors, timeline),
            timeline,
        }
    }

    fn convert(&self, rgb: [f32; 3]) -> [f32; 3] {
        let c = rgb.map(f64::from);
        let lin = if self.src_linear {
            c
        } else if self.src_colors.wide_gamut {
            c.map(di_decode)
        } else if self.src_colors.hdr == Some(Hdr::Pq) {
            c.map(|v| pq_decode(v) * self.shader.linear_scale)
        } else if self.src_colors.hdr == Some(Hdr::Hlg) {
            c.map(|v| hlg_scene(v.max(0.0)).max(0.0).powf(1.2) * self.shader.linear_scale)
        } else if self.src_colors.gamma26 {
            c.map(|v| signed_pow(v, 2.6))
        } else {
            c.map(|v| signed_pow(v, 2.4))
        };
        let lin = std::array::from_fn::<f64, 3, _>(|row| {
            self.gamut[row][0] * lin[0] + self.gamut[row][1] * lin[1] + self.gamut[row][2] * lin[2]
        });
        let src_hdr = self.src_colors.hdr.is_some() || self.src_colors.wide_gamut;
        match self.timeline {
            TimelineSpace::DaVinciWideGamut => lin.map(|v| di_encode(v) as f32),
            TimelineSpace::Pq => lin.map(|v| {
                pq_encode(v * (crate::color::REFERENCE_WHITE / 10000.0)).clamp(0.0, 1.0) as f32
            }),
            TimelineSpace::Hlg => lin.map(|v| {
                hlg_signal(
                    (v * (crate::color::REFERENCE_WHITE / 1000.0))
                        .max(0.0)
                        .powf(1.0 / 1.2),
                )
                .clamp(0.0, 1.0) as f32
            }),
            other => {
                let inv_gamma = if other.gamma() == Some(2.6) {
                    1.0 / 2.6
                } else {
                    1.0 / 2.4
                };
                if src_hdr {
                    tone_mapped_linear(lin, self.shader.tone)
                        .map(|v| v.max(0.0).powf(inv_gamma) as f32)
                } else {
                    lin.map(|v| signed_pow(v, inv_gamma) as f32)
                }
            }
        }
    }

    fn premultiply(&self, r: f32, g: f32, b: f32, a: f32) -> [f32; 4] {
        let [r, g, b] = if self.passthrough {
            [r, g, b]
        } else {
            self.convert([r, g, b])
        };
        [r * a, g * a, b * a, a]
    }
}

fn configure_sws(scaler: &mut scaling::Context, src_colors: Colors, rgb: bool) {
    if rgb {
        return;
    }
    let cs = match src_colors.matrix {
        Matrix::Bt709 => ffmpeg::ffi::SWS_CS_ITU709,
        Matrix::Bt2020 => ffmpeg::ffi::SWS_CS_BT2020,
        Matrix::Bt601 => ffmpeg::ffi::SWS_CS_ITU601,
    } as std::ffi::c_int;
    let src_range = i32::from(src_colors.full_range);
    // SAFETY: scaler is a live SwsContext and sws_getCoefficients returns static FFmpeg tables.
    unsafe {
        let inv = ffmpeg::ffi::sws_getCoefficients(cs);
        let tbl = ffmpeg::ffi::sws_getCoefficients(ffmpeg::ffi::SWS_CS_DEFAULT as std::ffi::c_int);
        ffmpeg::ffi::sws_setColorspaceDetails(
            scaler.as_mut_ptr(),
            inv,
            src_range,
            tbl,
            1,
            0,
            1 << 16,
            1 << 16,
        );
    }
}

fn float_pixels(src: &frame::Video, conv: &ColorConverter) -> Option<Vec<[f32; 4]>> {
    use format::Pixel as P;
    let (w, h) = (src.width() as usize, src.height() as usize);
    let mut pixels = Vec::with_capacity(w * h);
    match src.format() {
        P::GBRPF32LE | P::GBRAPF32LE => {
            let has_alpha = src.format() == P::GBRAPF32LE;
            let (sg, sb, sr) = (src.stride(0), src.stride(1), src.stride(2));
            let (dg, db, dr) = (src.data(0), src.data(1), src.data(2));
            let alpha_plane = has_alpha.then(|| (src.stride(3), src.data(3)));
            for y in 0..h {
                let rg = &dg[y * sg..y * sg + w * 4];
                let rb = &db[y * sb..y * sb + w * 4];
                let rr = &dr[y * sr..y * sr + w * 4];
                let ra = alpha_plane.map(|(sa, da)| &da[y * sa..y * sa + w * 4]);
                for x in 0..w {
                    let at = |plane: &[u8]| {
                        let o = x * 4;
                        f32::from_le_bytes([plane[o], plane[o + 1], plane[o + 2], plane[o + 3]])
                    };
                    pixels.push(conv.premultiply(at(rr), at(rg), at(rb), ra.map_or(1.0, at)));
                }
            }
            Some(pixels)
        }
        P::GBRPF16LE | P::GBRAPF16LE => {
            let has_alpha = src.format() == P::GBRAPF16LE;
            let (sg, sb, sr) = (src.stride(0), src.stride(1), src.stride(2));
            let (dg, db, dr) = (src.data(0), src.data(1), src.data(2));
            let alpha_plane = has_alpha.then(|| (src.stride(3), src.data(3)));
            for y in 0..h {
                let rg = &dg[y * sg..y * sg + w * 2];
                let rb = &db[y * sb..y * sb + w * 2];
                let rr = &dr[y * sr..y * sr + w * 2];
                let ra = alpha_plane.map(|(sa, da)| &da[y * sa..y * sa + w * 2]);
                for x in 0..w {
                    let at = |plane: &[u8]| {
                        let o = x * 2;
                        f16_to_f32(u16::from_le_bytes([plane[o], plane[o + 1]]))
                    };
                    pixels.push(conv.premultiply(at(rr), at(rg), at(rb), ra.map_or(1.0, at)));
                }
            }
            Some(pixels)
        }
        P::GRAYF32LE => {
            let (stride, data) = (src.stride(0), src.data(0));
            for y in 0..h {
                let row = &data[y * stride..y * stride + w * 4];
                for px in row.as_chunks::<4>().0 {
                    let v = f32::from_le_bytes(*px);
                    pixels.push(conv.premultiply(v, v, v, 1.0));
                }
            }
            Some(pixels)
        }
        P::YAF32LE => {
            let (stride, data) = (src.stride(0), src.data(0));
            for y in 0..h {
                let row = &data[y * stride..y * stride + w * 8];
                for px in row.as_chunks::<8>().0 {
                    let v = f32::from_le_bytes([px[0], px[1], px[2], px[3]]);
                    let a = f32::from_le_bytes([px[4], px[5], px[6], px[7]]);
                    pixels.push(conv.premultiply(v, v, v, a));
                }
            }
            Some(pixels)
        }
        P::GRAYF16LE => {
            let (stride, data) = (src.stride(0), src.data(0));
            for y in 0..h {
                let row = &data[y * stride..y * stride + w * 2];
                for px in row.as_chunks::<2>().0 {
                    let v = f16_to_f32(u16::from_le_bytes(*px));
                    pixels.push(conv.premultiply(v, v, v, 1.0));
                }
            }
            Some(pixels)
        }
        P::YAF16LE => {
            let (stride, data) = (src.stride(0), src.data(0));
            for y in 0..h {
                let row = &data[y * stride..y * stride + w * 4];
                for px in row.as_chunks::<4>().0 {
                    let v = f16_to_f32(u16::from_le_bytes([px[0], px[1]]));
                    let a = f16_to_f32(u16::from_le_bytes([px[2], px[3]]));
                    pixels.push(conv.premultiply(v, v, v, a));
                }
            }
            Some(pixels)
        }
        P::RGBAF32LE => {
            let (stride, data) = (src.stride(0), src.data(0));
            for y in 0..h {
                let row = &data[y * stride..y * stride + w * 16];
                for px in row.as_chunks::<16>().0 {
                    let r = f32::from_le_bytes([px[0], px[1], px[2], px[3]]);
                    let g = f32::from_le_bytes([px[4], px[5], px[6], px[7]]);
                    let b = f32::from_le_bytes([px[8], px[9], px[10], px[11]]);
                    let a = f32::from_le_bytes([px[12], px[13], px[14], px[15]]);
                    pixels.push(conv.premultiply(r, g, b, a));
                }
            }
            Some(pixels)
        }
        _ => None,
    }
}

fn frame_to_picture(
    src: frame::Video,
    rotation: u16,
    timeline: TimelineSpace,
) -> Option<PictureBuffer> {
    let src = if crate::hw::on_gpu(&src) {
        crate::hw::to_read(&src).ok()?
    } else {
        src
    };
    let (w, h) = (src.width(), src.height());
    if w == 0 || h == 0 {
        return None;
    }
    let conv = ColorConverter::new(&src, timeline);
    if let Some(pixels) = float_pixels(&src, &conv) {
        return Some(rotate_picture(
            PictureBuffer {
                width: w,
                height: h,
                pixels,
            },
            rotation,
        ));
    }
    let src_fmt = src.format();
    let is_rgb = crate::color::is_rgb(src_fmt);
    let flags =
        scaling::Flags::BICUBIC | scaling::Flags::ACCURATE_RND | scaling::Flags::FULL_CHR_H_INT;
    let mut pixels = Vec::with_capacity((w * h) as usize);
    if let Ok(mut scaler) =
        scaling::Context::get(src_fmt, w, h, format::Pixel::RGBA64LE, w, h, flags)
    {
        configure_sws(&mut scaler, conv.src_colors, is_rgb);
        let mut rgba = frame::Video::empty();
        if scaler.run(&src, &mut rgba).is_ok() {
            let stride = rgba.stride(0);
            let data = rgba.data(0);
            let inv = 1.0_f32 / 65535.0_f32;
            for y in 0..h as usize {
                let row = &data[y * stride..y * stride + w as usize * 8];
                for px in row.as_chunks::<8>().0 {
                    let r = f32::from(u16::from_le_bytes([px[0], px[1]])) * inv;
                    let g = f32::from(u16::from_le_bytes([px[2], px[3]])) * inv;
                    let b = f32::from(u16::from_le_bytes([px[4], px[5]])) * inv;
                    let a = f32::from(u16::from_le_bytes([px[6], px[7]])) * inv;
                    pixels.push(conv.premultiply(r, g, b, a));
                }
            }
            return Some(rotate_picture(
                PictureBuffer {
                    width: w,
                    height: h,
                    pixels,
                },
                rotation,
            ));
        }
    }
    let mut scaler = scaling::Context::get(src_fmt, w, h, format::Pixel::RGBA, w, h, flags).ok()?;
    configure_sws(&mut scaler, conv.src_colors, is_rgb);
    let mut rgba = frame::Video::empty();
    scaler.run(&src, &mut rgba).ok()?;
    let stride = rgba.stride(0);
    let data = rgba.data(0);
    let inv = 1.0_f32 / 255.0_f32;
    for y in 0..h as usize {
        let row = &data[y * stride..y * stride + w as usize * 4];
        for px in row.as_chunks::<4>().0 {
            let r = f32::from(px[0]) * inv;
            let g = f32::from(px[1]) * inv;
            let b = f32::from(px[2]) * inv;
            let a = f32::from(px[3]) * inv;
            pixels.push(conv.premultiply(r, g, b, a));
        }
    }
    Some(rotate_picture(
        PictureBuffer {
            width: w,
            height: h,
            pixels,
        },
        rotation,
    ))
}

fn rotate_picture(pic: PictureBuffer, rotation: u16) -> PictureBuffer {
    let (w, h) = (pic.width as usize, pic.height as usize);
    match rotation % 360 {
        90 => {
            let mut pixels = vec![[0.0; 4]; w * h];
            for y in 0..h {
                for x in 0..w {
                    pixels[x * h + (h - 1 - y)] = pic.pixels[y * w + x];
                }
            }
            PictureBuffer {
                width: pic.height,
                height: pic.width,
                pixels,
            }
        }
        180 => {
            let mut pixels = pic.pixels;
            pixels.reverse();
            PictureBuffer {
                width: pic.width,
                height: pic.height,
                pixels,
            }
        }
        270 => {
            let mut pixels = vec![[0.0; 4]; w * h];
            for y in 0..h {
                for x in 0..w {
                    pixels[(w - 1 - x) * h + y] = pic.pixels[y * w + x];
                }
            }
            PictureBuffer {
                width: pic.height,
                height: pic.width,
                pixels,
            }
        }
        _ => pic,
    }
}

fn image_texel(pic: &PictureBuffer, ix: i32, iy: i32, edges: ImageEdges) -> [f32; 4] {
    let (w, h) = (pic.width as i32, pic.height as i32);
    let (x, y) = match edges {
        ImageEdges::Wrap => (ix.rem_euclid(w), iy.rem_euclid(h)),
        ImageEdges::Duplicate => (ix.clamp(0, w - 1), iy.clamp(0, h - 1)),
        ImageEdges::Black => {
            if ix < 0 || iy < 0 || ix >= w || iy >= h {
                return [0.0; 4];
            }
            (ix, iy)
        }
    };
    pic.pixels[(y * w + x) as usize]
}

fn mix4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

fn image_blend(pic: &PictureBuffer, [s, t]: [f64; 2], edges: ImageEdges) -> [f32; 4] {
    let x = s * f64::from(pic.width) - 0.5;
    let y = t * f64::from(pic.height) - 0.5;
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = (x - f64::from(ix)) as f32;
    let fy = (y - f64::from(iy)) as f32;
    let top = mix4(
        image_texel(pic, ix, iy, edges),
        image_texel(pic, ix + 1, iy, edges),
        fx,
    );
    let low = mix4(
        image_texel(pic, ix, iy + 1, edges),
        image_texel(pic, ix + 1, iy + 1, edges),
        fx,
    );
    mix4(top, low, fy)
}

pub(super) fn sample_picture(
    pic: &PictureBuffer,
    st: [f64; 2],
    across: [f64; 2],
    down: [f64; 2],
    imaged: Imaged,
) -> [f32; 4] {
    match imaged.sampling {
        ImageSampling::None => {
            let ix = (st[0] * f64::from(pic.width)).floor() as i32;
            let iy = (st[1] * f64::from(pic.height)).floor() as i32;
            image_texel(pic, ix, iy, imaged.edges)
        }
        ImageSampling::Pixel => image_blend(pic, st, imaged.edges),
        ImageSampling::Area => {
            let side = [
                across[0].abs() + down[0].abs(),
                across[1].abs() + down[1].abs(),
            ];
            let nx = (side[0] * f64::from(pic.width))
                .ceil()
                .clamp(1.0, AREA_MOST) as i32;
            let ny = (side[1] * f64::from(pic.height))
                .ceil()
                .clamp(1.0, AREA_MOST) as i32;
            let mut sum = [0.0_f32; 4];
            for j in 0..ny {
                let oy = (f64::from(j) + 0.5) / f64::from(ny) - 0.5;
                for i in 0..nx {
                    let ox = (f64::from(i) + 0.5) / f64::from(nx) - 0.5;
                    let c = image_blend(
                        pic,
                        [st[0] + side[0] * ox, st[1] + side[1] * oy],
                        imaged.edges,
                    );
                    for k in 0..4 {
                        sum[k] += c[k];
                    }
                }
            }
            let inv = 1.0 / (nx * ny) as f32;
            sum.map(|v| v * inv)
        }
    }
}

fn gaussian_kernel(sigma: f64, sigmas: f64) -> Vec<f32> {
    if sigma <= 0.0 || !sigma.is_finite() {
        return vec![1.0];
    }
    let radius = (sigmas * sigma).ceil() as i32;
    if radius <= 0 {
        return vec![1.0];
    }
    let mut weights: Vec<f64> = (-radius..=radius)
        .map(|d| (-0.5 * (f64::from(d) / sigma).powi(2)).exp())
        .collect();
    let total: f64 = weights.iter().sum();
    if total > 0.0 {
        for w in &mut weights {
            *w /= total;
        }
    }
    weights.into_iter().map(|w| w as f32).collect()
}

pub(super) fn blur_alpha(
    alpha: &[f32],
    (width, height): (u32, u32),
    sigma: [f64; 2],
    sigmas: f64,
) -> Vec<f32> {
    let (w, h) = (width as usize, height as usize);
    let kx = gaussian_kernel(sigma[0], sigmas);
    let rx = (kx.len() / 2) as isize;
    let mut mid = vec![0.0_f32; w * h];
    if kx.len() == 1 {
        mid.copy_from_slice(alpha);
    } else {
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                let mut sum = 0.0_f32;
                for (k, &weight) in kx.iter().enumerate() {
                    let sx = x as isize + k as isize - rx;
                    if sx >= 0 && (sx as usize) < w {
                        sum += alpha[row + sx as usize] * weight;
                    }
                }
                mid[row + x] = sum;
            }
        }
    }
    let ky = gaussian_kernel(sigma[1], sigmas);
    let ry = (ky.len() / 2) as isize;
    if ky.len() == 1 {
        return mid;
    }
    let mut out = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0_f32;
            for (k, &weight) in ky.iter().enumerate() {
                let sy = y as isize + k as isize - ry;
                if sy >= 0 && (sy as usize) < h {
                    sum += mid[sy as usize * w + x] * weight;
                }
            }
            out[y * w + x] = sum;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{PictureBuffer, brush_picture, clip_frame_index, sample_picture};
    use crate::burn::Imaged;
    use vidcut_core::model::{BrushImage, ClipExtend, ImageEdges, ImageSampling, ShadingMapping};

    #[test]
    fn clip_frame_index_maps_hold_loop_ping_pong_and_black() {
        assert_eq!(clip_frame_index(-2, 4, ClipExtend::Hold), Some(0));
        assert_eq!(clip_frame_index(6, 4, ClipExtend::Hold), Some(3));
        assert_eq!(clip_frame_index(-1, 4, ClipExtend::Loop), Some(3));
        assert_eq!(clip_frame_index(5, 4, ClipExtend::Loop), Some(1));
        let pong: Vec<_> = (0..8)
            .map(|t| clip_frame_index(t, 4, ClipExtend::PingPong))
            .collect();
        assert_eq!(
            pong,
            vec![
                Some(0),
                Some(1),
                Some(2),
                Some(3),
                Some(2),
                Some(1),
                Some(0),
                Some(1)
            ]
        );
        assert_eq!(clip_frame_index(-1, 4, ClipExtend::Black), None);
        assert_eq!(clip_frame_index(3, 4, ClipExtend::Black), Some(3));
        assert_eq!(clip_frame_index(4, 4, ClipExtend::Black), None);
        assert_eq!(clip_frame_index(9, 1, ClipExtend::Hold), Some(0));
        assert_eq!(clip_frame_index(1, 1, ClipExtend::Black), None);
    }

    #[test]
    fn brush_picture_draws_hdr_premultiplied_patterns() {
        let soft = brush_picture(BrushImage::SoftCircle, [2.0, 0.5, 0.0]);
        let mid = soft.pixels[64 * 128 + 64];
        assert!(mid[3] > 0.99);
        assert!((mid[0] - 2.0 * mid[3]).abs() < 1e-4);
        assert_eq!(soft.pixels[0], [0.0; 4]);
        let cross = brush_picture(BrushImage::Cross, [1.0, 1.0, 1.0]);
        assert!(cross.pixels[64 * 128 + 10][3] > 0.99);
        assert!(cross.pixels[10 * 128 + 64][3] > 0.99);
        assert_eq!(cross.pixels[4 * 128 + 4][3], 0.0);
        let checker = brush_picture(BrushImage::Checker, [1.0, 0.0, 0.0]);
        assert_eq!(checker.pixels[4 * 128 + 4], [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(checker.pixels[4 * 128 + 40], [0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn sample_picture_matches_edges_and_sampling_modes() {
        let pic = PictureBuffer {
            width: 2,
            height: 2,
            pixels: vec![
                [1.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
                [0.0, 0.0, 1.0, 1.0],
                [1.0, 1.0, 1.0, 1.0],
            ],
        };
        let cfg = |edges, sampling| Imaged {
            fit: ShadingMapping::MaintainAspect,
            edges,
            sampling,
            soft_fill: false,
        };
        assert_eq!(
            sample_picture(
                &pic,
                [-0.25, 0.25],
                [0.0; 2],
                [0.0; 2],
                cfg(ImageEdges::Black, ImageSampling::None)
            ),
            [0.0; 4]
        );
        assert_eq!(
            sample_picture(
                &pic,
                [-0.25, 0.25],
                [0.0; 2],
                [0.0; 2],
                cfg(ImageEdges::Wrap, ImageSampling::None)
            ),
            [0.0, 1.0, 0.0, 1.0]
        );
        assert_eq!(
            sample_picture(
                &pic,
                [-0.25, 0.25],
                [0.0; 2],
                [0.0; 2],
                cfg(ImageEdges::Duplicate, ImageSampling::None)
            ),
            [1.0, 0.0, 0.0, 1.0]
        );
        let mid = sample_picture(
            &pic,
            [0.5, 0.5],
            [0.0; 2],
            [0.0; 2],
            cfg(ImageEdges::Duplicate, ImageSampling::Pixel),
        );
        assert_eq!(mid, [0.5, 0.5, 0.5, 1.0]);
        let area = sample_picture(
            &pic,
            [0.5, 0.5],
            [1.0, 0.0],
            [0.0, 1.0],
            cfg(ImageEdges::Duplicate, ImageSampling::Area),
        );
        assert!((area[0] - 0.5).abs() < 1e-4);
        assert!((area[1] - 0.5).abs() < 1e-4);
        assert!((area[2] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn target_pts_anchors_on_first_pts_and_handles_invalid_rates() {
        use super::target_pts_for;

        assert_eq!(target_pts_for(9000, 0, (24, 1), (1, 90_000)), Some(9000));
        assert_eq!(target_pts_for(9000, 24, (24, 1), (1, 90_000)), Some(99_000));
        assert_eq!(
            target_pts_for(1800, 1, (24_000, 1001), (1, 90_000)),
            Some(5553)
        );
        assert_eq!(target_pts_for(0, 5, (0, 1), (1, 90_000)), None);
        assert_eq!(target_pts_for(0, 5, (24, 1), (0, 90_000)), None);
    }

    #[test]
    fn half_float_and_gray_float_frames_preserve_hdr_without_clamping() {
        use super::{f16_to_f32, frame_to_picture};
        use crate::ffmpeg::{format, frame};
        use vidcut_core::model::TimelineSpace;

        let h_2_5: u16 = 0x4100;
        let h_neg_q: u16 = 0xb400;
        let h_half: u16 = 0x3800;
        assert_eq!(f16_to_f32(h_2_5), 2.5);
        assert_eq!(f16_to_f32(h_neg_q), -0.25);
        assert_eq!(f16_to_f32(h_half), 0.5);
        assert_eq!(f16_to_f32(0x0001), 2.0_f32.powi(-24));

        let mut gbr = frame::Video::new(format::Pixel::GBRPF16LE, 1, 1);
        gbr.data_mut(0)[..2].copy_from_slice(&h_neg_q.to_le_bytes());
        gbr.data_mut(1)[..2].copy_from_slice(&h_half.to_le_bytes());
        gbr.data_mut(2)[..2].copy_from_slice(&h_2_5.to_le_bytes());
        let pic = frame_to_picture(gbr, 0, TimelineSpace::Sdr).unwrap();
        assert_eq!(pic.pixels, vec![[2.5, -0.25, 0.5, 1.0]]);

        let mut gbra = frame::Video::new(format::Pixel::GBRAPF16LE, 1, 1);
        gbra.data_mut(0)[..2].copy_from_slice(&h_half.to_le_bytes());
        gbra.data_mut(1)[..2].copy_from_slice(&0u16.to_le_bytes());
        gbra.data_mut(2)[..2].copy_from_slice(&h_2_5.to_le_bytes());
        gbra.data_mut(3)[..2].copy_from_slice(&h_half.to_le_bytes());
        let pic = frame_to_picture(gbra, 0, TimelineSpace::Sdr).unwrap();
        assert_eq!(pic.pixels, vec![[1.25, 0.25, 0.0, 0.5]]);

        let mut gray16 = frame::Video::new(format::Pixel::GRAYF16LE, 1, 1);
        gray16.data_mut(0)[..2].copy_from_slice(&h_2_5.to_le_bytes());
        assert_eq!(
            frame_to_picture(gray16, 0, TimelineSpace::Sdr)
                .unwrap()
                .pixels,
            vec![[2.5, 2.5, 2.5, 1.0]]
        );

        let mut ya16 = frame::Video::new(format::Pixel::YAF16LE, 1, 1);
        ya16.data_mut(0)[..2].copy_from_slice(&h_2_5.to_le_bytes());
        ya16.data_mut(0)[2..4].copy_from_slice(&h_half.to_le_bytes());
        assert_eq!(
            frame_to_picture(ya16, 0, TimelineSpace::Sdr)
                .unwrap()
                .pixels,
            vec![[1.25, 1.25, 1.25, 0.5]]
        );

        let mut gray32 = frame::Video::new(format::Pixel::GRAYF32LE, 1, 1);
        gray32.data_mut(0)[..4].copy_from_slice(&3.5_f32.to_le_bytes());
        assert_eq!(
            frame_to_picture(gray32, 0, TimelineSpace::Sdr)
                .unwrap()
                .pixels,
            vec![[3.5, 3.5, 3.5, 1.0]]
        );

        let mut ya32 = frame::Video::new(format::Pixel::YAF32LE, 1, 1);
        ya32.data_mut(0)[..4].copy_from_slice(&3.0_f32.to_le_bytes());
        ya32.data_mut(0)[4..8].copy_from_slice(&0.5_f32.to_le_bytes());
        assert_eq!(
            frame_to_picture(ya32, 0, TimelineSpace::Sdr)
                .unwrap()
                .pixels,
            vec![[1.5, 1.5, 1.5, 0.5]]
        );
    }

    #[test]
    fn yuv_colorspace_matrix_and_timeline_space_convert_before_premultiply() {
        use super::frame_to_picture;
        use crate::ffmpeg::{ffi, format, frame};
        use vidcut_core::model::TimelineSpace;

        let make_yuv = |space: ffi::AVColorSpace, pri: ffi::AVColorPrimaries| {
            let mut f = frame::Video::new(format::Pixel::YUV420P, 2, 2);
            f.data_mut(0).fill(128);
            f.data_mut(1).fill(64);
            f.data_mut(2).fill(64);
            // SAFETY: setting color tags on a freshly created local frame.
            unsafe {
                let raw = f.as_mut_ptr();
                (*raw).colorspace = space;
                (*raw).color_primaries = pri;
                (*raw).color_trc = ffi::AVColorTransferCharacteristic::AVCOL_TRC_BT709;
                (*raw).color_range = ffi::AVColorRange::AVCOL_RANGE_MPEG;
            }
            f
        };
        let p709 = frame_to_picture(
            make_yuv(
                ffi::AVColorSpace::AVCOL_SPC_BT709,
                ffi::AVColorPrimaries::AVCOL_PRI_BT709,
            ),
            0,
            TimelineSpace::Sdr,
        )
        .unwrap();
        let p601 = frame_to_picture(
            make_yuv(
                ffi::AVColorSpace::AVCOL_SPC_SMPTE170M,
                ffi::AVColorPrimaries::AVCOL_PRI_SMPTE170M,
            ),
            0,
            TimelineSpace::Sdr,
        )
        .unwrap();
        assert!((p709.pixels[0][1] - 0.699).abs() < 0.02);
        assert!((p601.pixels[0][1] - 0.814).abs() < 0.02);

        let make_linear = || {
            let mut f = frame::Video::new(format::Pixel::GBRAPF32LE, 1, 1);
            for plane in 0..4 {
                f.data_mut(plane)[..4].copy_from_slice(&0.5_f32.to_le_bytes());
            }
            // SAFETY: setting linear transfer tags on a freshly created local frame.
            unsafe {
                let raw = f.as_mut_ptr();
                (*raw).color_primaries = ffi::AVColorPrimaries::AVCOL_PRI_BT709;
                (*raw).color_trc = ffi::AVColorTransferCharacteristic::AVCOL_TRC_LINEAR;
            }
            f
        };
        let sdr = frame_to_picture(make_linear(), 0, TimelineSpace::Sdr).unwrap();
        let want_sdr = (0.5_f64.powf(1.0 / 2.4) * 0.5) as f32;
        assert!((sdr.pixels[0][0] - want_sdr).abs() < 1e-4);
        assert_eq!(sdr.pixels[0][3], 0.5);

        let pq = frame_to_picture(make_linear(), 0, TimelineSpace::Pq).unwrap();
        assert!((pq.pixels[0][0] - 0.2544).abs() < 0.005);
        assert_eq!(pq.pixels[0][3], 0.5);
    }
}
