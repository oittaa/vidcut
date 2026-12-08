use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use vidcut_core::lru::{ByBytes, Lru};
use vidcut_core::model::{BrushImage, ClipExtend, ImageEdges, ImageSampling};

use crate::decode::VideoReader;
use crate::ffmpeg::{self, format, frame, software::scaling};

use super::text_plus::Imaged;

const BRUSH_SIZE: u32 = 128;
const BRUSHES_KEPT: usize = 32;
const CLIP_META_KEPT: usize = 32;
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

type BrushKey = (BrushImage, [u32; 3]);
type MetaKey = (PathBuf, u64, i64);
type FrameKey = (PathBuf, u64, i64, u64);

static BRUSHES: OnceLock<Mutex<Lru<BrushKey, Arc<PictureBuffer>, BRUSHES_KEPT>>> = OnceLock::new();
static CLIP_METAS: OnceLock<Mutex<Lru<MetaKey, Option<ClipMeta>, CLIP_META_KEPT>>> =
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
) -> Option<Arc<PictureBuffer>> {
    let stamp = stamp.or_else(|| file_stamp(path))?;
    let meta = probe_meta(path, stamp)?;
    let Some(frame_idx) = clip_frame_index(target, meta.count, extend) else {
        return Some(Arc::new(PictureBuffer::clear()));
    };
    let key = (path.to_path_buf(), stamp.0, stamp.1, frame_idx);
    let cache = CLIP_FRAMES.get_or_init(|| Mutex::new(ByBytes::default()));
    if let Some(hit) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Some(Arc::clone(hit));
    }
    let decoded = Arc::new(decode_clip_frame(path, frame_idx, meta.fps)?);
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    guard.insert(key, Arc::clone(&decoded), decoded.bytes());
    guard.fit(CLIP_IMAGES_BYTES);
    Some(decoded)
}

fn decode_clip_frame(
    path: &Path,
    frame_idx: u64,
    fps: Option<(i32, i32)>,
) -> Option<PictureBuffer> {
    crate::init();
    let mut reader = VideoReader::open(path).ok()?;
    let rotation = reader.rotation();
    if frame_idx == 0 {
        let frame = reader.next_frame().ok()??;
        return frame_to_picture(frame, rotation);
    }
    let tb = reader.time_base();
    if frame_idx > SEEK_THRESHOLD
        && let Some((num, den)) = fps
        && tb.numerator() > 0
        && tb.denominator() > 0
    {
        let start = reader.start_pts().unwrap_or(0);
        let step = i128::from(frame_idx) * i128::from(den) * i128::from(tb.denominator())
            / (i128::from(num) * i128::from(tb.numerator()));
        if let Ok(step) = i64::try_from(step) {
            let target_pts = start.saturating_add(step);
            if reader.seek(target_pts).is_ok() {
                let mut best: Option<frame::Video> = None;
                while let Ok(Some(f)) = reader.next_frame() {
                    let pts = f.pts().unwrap_or(target_pts);
                    best = Some(f);
                    if pts >= target_pts {
                        break;
                    }
                }
                if let Some(f) = best {
                    return frame_to_picture(f, rotation);
                }
            }
            reader = VideoReader::open(path).ok()?;
        }
    }
    let mut last: Option<frame::Video> = None;
    for i in 0..=frame_idx {
        match reader.next_frame().ok()? {
            Some(f) => {
                last = Some(f);
                if i == frame_idx {
                    break;
                }
            }
            None => break,
        }
    }
    frame_to_picture(last?, rotation)
}

fn frame_to_picture(mut src: frame::Video, rotation: u16) -> Option<PictureBuffer> {
    let (w, h) = (src.width(), src.height());
    if w == 0 || h == 0 {
        return None;
    }
    let mut pixels = Vec::with_capacity((w * h) as usize);
    if matches!(
        src.format(),
        format::Pixel::GBRPF32LE | format::Pixel::GBRAPF32LE
    ) {
        let has_alpha = src.format() == format::Pixel::GBRAPF32LE;
        let (sg, sb, sr) = (src.stride(0), src.stride(1), src.stride(2));
        let (dg, db, dr) = (src.data(0), src.data(1), src.data(2));
        let alpha_plane = has_alpha.then(|| (src.stride(3), src.data(3)));
        for y in 0..h as usize {
            let rg = &dg[y * sg..y * sg + w as usize * 4];
            let rb = &db[y * sb..y * sb + w as usize * 4];
            let rr = &dr[y * sr..y * sr + w as usize * 4];
            let ra = alpha_plane.map(|(sa, da)| &da[y * sa..y * sa + w as usize * 4]);
            for x in 0..w as usize {
                let at = |plane: &[u8]| {
                    let o = x * 4;
                    f32::from_le_bytes([plane[o], plane[o + 1], plane[o + 2], plane[o + 3]])
                };
                let (r, g, b) = (at(rr), at(rg), at(rb));
                let a = ra.map_or(1.0, at);
                pixels.push([r * a, g * a, b * a, a]);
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
    if src.format() == format::Pixel::RGBAF32LE {
        let stride = src.stride(0);
        let data = src.data(0);
        for y in 0..h as usize {
            let row = &data[y * stride..y * stride + w as usize * 16];
            for px in row.as_chunks::<16>().0 {
                let r = f32::from_le_bytes([px[0], px[1], px[2], px[3]]);
                let g = f32::from_le_bytes([px[4], px[5], px[6], px[7]]);
                let b = f32::from_le_bytes([px[8], px[9], px[10], px[11]]);
                let a = f32::from_le_bytes([px[12], px[13], px[14], px[15]]);
                pixels.push([r * a, g * a, b * a, a]);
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
    // SAFETY: src is a valid initialized FFmpeg video frame.
    let full =
        unsafe { (*src.as_ptr()).color_range } == ffmpeg::ffi::AVColorRange::AVCOL_RANGE_JPEG;
    let src_fmt = match src.format() {
        format::Pixel::YUV420P if full => format::Pixel::YUVJ420P,
        format::Pixel::YUV422P if full => format::Pixel::YUVJ422P,
        format::Pixel::YUV444P if full => format::Pixel::YUVJ444P,
        f => f,
    };
    if src_fmt != src.format() {
        src.set_format(src_fmt);
    }
    let flags =
        scaling::Flags::BICUBIC | scaling::Flags::ACCURATE_RND | scaling::Flags::FULL_CHR_H_INT;
    if let Ok(mut scaler) =
        scaling::Context::get(src_fmt, w, h, format::Pixel::RGBA64LE, w, h, flags)
    {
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
                    pixels.push([r * a, g * a, b * a, a]);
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
            pixels.push([r * a, g * a, b * a, a]);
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
}
