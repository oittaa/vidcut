use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use vidcut_core::model::{Hdr, Retime, Sharpness, Upscaler};

use crate::decode::{Input, Reading, VideoReader};
use crate::error::{Error, Result};
use crate::export::video::{rgb_picture, surface_picture};
use crate::ffmpeg::frame;
use crate::upscale::{Out, Picture};

const FULL: (u32, u32) = (1920, 1080);
const SMALL: (u32, u32) = (480, 270);
const CUT: f64 = 50.0;
const BLOCK: usize = 40;

pub struct Clip {
    pub name: String,
    pub path: PathBuf,
    pub start: f64,
}

#[derive(Clone, Copy)]
pub struct Score {
    pub de: f64,
    pub low: f64,
    pub mean: f64,
    pub light: f64,
    pub psnr: f64,
}

pub struct Row {
    pub clip: String,
    pub test: &'static str,
    pub coding: &'static str,
    pub model: &'static str,
    pub score: Score,
    pub baseline: &'static str,
    pub base: Score,
    pub frames: usize,
}

pub fn coding_name(coding: Option<Hdr>) -> &'static str {
    match coding {
        Some(Hdr::Pq) => "PQ",
        Some(Hdr::Hlg) => "HLG",
        None => "SDR",
    }
}

pub fn run(
    clip: &Clip,
    count: usize,
    (upscalers, retimes): (&[Upscaler], &[Retime]),
    dir: &Path,
) -> Result<Vec<Row>> {
    use crate::screen::held::Depth;
    let source = decoded(clip, count)?;
    let hdr = crate::color::Source::of(&source[0]).hdr;
    let mut drawn = None;
    let mut rows = Vec::new();
    let codings = [Some(hdr.unwrap_or(Hdr::Pq)), None];
    let sharp = crate::screen::kernel(Some(Sharpness::Medium));
    for coding in codings {
        let form = (Depth::Sixteen, coding);
        let refs = draw_all(&mut drawn, &source, &clip.path, FULL, (0, form))?;
        let truth = refs.iter().map(bytes).collect::<Result<Vec<_>>>()?;
        let small = draw_all(&mut drawn, &source, &clip.path, SMALL, (0, form))?;
        let inner: Vec<usize> = (2..count.saturating_sub(2)).collect();
        let base = match upscalers.is_empty() {
            true => None,
            false => {
                let classic = draw_all(&mut drawn, &small, &clip.path, FULL, (sharp, form))?
                    .iter()
                    .map(bytes)
                    .collect::<Result<Vec<_>>>()?;
                Some(mean(&inner, |i| score(&classic[i], &truth[i], coding)))
            }
        };
        for &u in upscalers {
            crate::upscale::get_ready(dir, u, false)?;
            let made = match u {
                Upscaler::Macos => by_macos(&mut drawn, &source, &clip.path, form)?,
                _ => upscaled(u, &small)?,
            };
            rows.push(Row {
                clip: clip.name.clone(),
                test: "Upscale",
                coding: coding_name(coding),
                model: crate::upscale::name(u),
                score: mean(&inner, |i| score(&made[i], &truth[i], coding)),
                baseline: "Classic",
                base: base.expect("a Classic baseline"),
                frames: inner.len(),
            });
        }
        if retimes.is_empty() {
            continue;
        }
        let pairs: Vec<usize> = (0..count.saturating_sub(2)).step_by(2).collect();
        let retime_refs = match retimes.iter().any(|&r| r != Retime::Macos) {
            true => draw_all(
                &mut drawn,
                &source,
                &clip.path,
                FULL,
                (0, (Depth::Float, coding)),
            )?,
            false => Vec::new(),
        };
        let frames = match retimes.contains(&Retime::Macos) {
            true => source
                .iter()
                .map(|f| surface_picture(&mut drawn, f, &clip.path, FULL, form))
                .collect::<Result<Vec<_>>>()?,
            false => Vec::new(),
        };
        let mut made_by = |r: Retime| {
            pairs
                .iter()
                .map(|&i| match r == Retime::Macos && !frames.is_empty() {
                    true => {
                        let made = between_frames(clip, &frames, i)?;
                        bytes(&rgb_picture(
                            &mut drawn,
                            &made,
                            &clip.path,
                            FULL,
                            (0, (Depth::Sixteen, coding)),
                        )?)
                    }
                    false => read(between(r, clip, &retime_refs, i)?, Depth::Float),
                })
                .collect::<Result<Vec<_>>>()
        };
        let blend = made_by(Retime::FrameBlend)?;
        let all: Vec<usize> = (0..pairs.len()).collect();
        let blended = scores(&all, |k| score(&blend[k], &truth[pairs[k] + 1], coding));
        let kept: Vec<usize> = all.into_iter().filter(|&k| blended[k].de < CUT).collect();
        let base = average(&kept.iter().map(|&k| blended[k]).collect::<Vec<_>>());
        for &r in retimes {
            crate::interpolate::get_ready(dir, r, false)?;
            let made = made_by(r)?;
            rows.push(Row {
                clip: clip.name.clone(),
                test: "Retime",
                coding: coding_name(coding),
                model: crate::interpolate::name(r),
                score: mean(&kept, |k| score(&made[k], &truth[pairs[k] + 1], coding)),
                baseline: "Frame Blend",
                base,
                frames: kept.len(),
            });
        }
    }
    Ok(rows)
}

pub fn pictures(
    clip: &Clip,
    count: usize,
    k: usize,
    upscalers: &[Upscaler],
    dir: &Path,
) -> Result<Vec<(String, Vec<u8>)>> {
    let source = decoded(clip, count)?;
    let hdr = crate::color::Source::of(&source[0]).hdr;
    let form = (
        crate::screen::held::Depth::Sixteen,
        Some(hdr.unwrap_or(Hdr::Pq)),
    );
    let mut drawn = None;
    let path = clip.path.as_path();
    let truth = bytes(&rgb_picture(&mut drawn, &source[k], path, FULL, (0, form))?)?;
    let small = source
        .iter()
        .map(|f| rgb_picture(&mut drawn, f, path, SMALL, (0, form)))
        .collect::<Result<Vec<_>>>()?;
    let sharp = crate::screen::kernel(Some(Sharpness::Medium));
    let classic = bytes(&rgb_picture(
        &mut drawn,
        &small[k],
        path,
        FULL,
        (sharp, form),
    )?)?;
    let mut out = vec![("truth".into(), truth), ("classic".into(), classic)];
    for &u in upscalers {
        crate::upscale::get_ready(dir, u, false)?;
        let mut made = match u {
            Upscaler::Macos => by_macos(&mut drawn, &source, path, form)?,
            _ => upscaled(u, &small)?,
        };
        out.push((crate::upscale::name(u).into(), made.swap_remove(k)));
    }
    Ok(out)
}

fn decoded(clip: &Clip, count: usize) -> Result<Vec<frame::Video>> {
    let input = Input::file(&clip.path);
    let mut reader = VideoReader::open_as(&input, None, Reading::Frames)?;
    let tb = reader.time_base();
    let tick = f64::from(tb.numerator()) / f64::from(tb.denominator());
    reader.seek((clip.start / tick) as i64)?;
    let mut frames = Vec::with_capacity(count);
    while frames.len() < count {
        match reader.next_frame()? {
            Some(f) => frames.push(f),
            None => break,
        }
    }
    if frames.len() < count {
        return Err(Error::Invalid(format!(
            "{} has fewer than {count} frames after {} s",
            clip.path.display(),
            clip.start
        )));
    }
    Ok(frames)
}

fn draw_all(
    drawn: &mut Option<crate::export::video::Single>,
    frames: &[frame::Video],
    path: &Path,
    size: (u32, u32),
    look: (u32, crate::export::video::Form),
) -> Result<Vec<frame::Video>> {
    frames
        .iter()
        .map(|f| rgb_picture(drawn, f, path, size, look))
        .collect()
}

fn rgb48_of_floats(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|px| {
            [0, 1, 2].into_iter().flat_map(|c| {
                let v = f32::from_le_bytes(px[c]);
                ((v.clamp(0.0, 1.0) * 65535.0).round() as u16).to_le_bytes()
            })
        })
        .collect()
}

fn bytes(f: &frame::Video) -> Result<Vec<u8>> {
    use crate::screen::held::Depth;
    match Depth::of(f) {
        Depth::Eight => Err(Error::Invalid("an 8-bit picture in a 16-bit pipe".into())),
        Depth::Sixteen => crate::screen::held::rgb(f),
        Depth::Float => Ok(rgb48_of_floats(&crate::screen::held::rgb(f)?)),
    }
}

fn read(picture: Picture, depth: crate::screen::held::Depth) -> Result<Vec<u8>> {
    use crate::screen::held::{Depth, RGB48, RGBAF32};
    match picture {
        Picture::Held(h) => match depth {
            Depth::Eight => Err(Error::Invalid("an 8-bit picture in a 16-bit pipe".into())),
            Depth::Sixteen => h.read(FULL.0 as usize * FULL.1 as usize * RGB48),
            Depth::Float => Ok(rgb48_of_floats(
                &h.read(FULL.0 as usize * FULL.1 as usize * RGBAF32)?,
            )),
        },
        Picture::Frame(_) => Err(Error::Invalid(
            "a model gave a VideoToolbox frame for RGB input".into(),
        )),
    }
}

fn put(out: &mut [Option<Picture>], outs: Vec<Out>) {
    for o in outs {
        let at = usize::try_from(o.index).unwrap_or(usize::MAX);
        if let Some(slot) = out.get_mut(at) {
            *slot = Some(o.picture);
        }
    }
}

fn by_macos(
    drawn: &mut Option<crate::export::video::Single>,
    source: &[frame::Video],
    path: &Path,
    form: crate::export::video::Form,
) -> Result<Vec<Vec<u8>>> {
    let small = source
        .iter()
        .map(|f| surface_picture(drawn, f, path, SMALL, form))
        .collect::<Result<Vec<_>>>()?;
    upscaled_pictures(Upscaler::Macos, &small, true)?
        .into_iter()
        .map(|p| match p {
            Picture::Frame(f) => bytes(&rgb_picture(
                drawn,
                &f,
                path,
                FULL,
                (0, (crate::screen::held::Depth::Sixteen, form.1)),
            )?),
            p => read(p, crate::screen::held::Depth::Sixteen),
        })
        .collect()
}

fn upscaled(u: Upscaler, small: &[frame::Video]) -> Result<Vec<Vec<u8>>> {
    upscaled_pictures(u, small, false)?
        .into_iter()
        .map(|p| read(p, crate::screen::held::Depth::Sixteen))
        .collect()
}

fn upscaled_pictures(u: Upscaler, small: &[frame::Video], frames: bool) -> Result<Vec<Picture>> {
    let name = crate::upscale::name(u);
    let made = crate::upscale::made_size(u, SMALL, FULL);
    if made != FULL {
        return Err(Error::Invalid(format!(
            "{name} makes {}x{}, not {}x{}",
            made.0, made.1, FULL.0, FULL.1
        )));
    }
    let mut out: Vec<Option<Picture>> = (0..small.len()).map(|_| None).collect();
    let mut first = 0;
    while first < small.len() {
        let last = crate::upscale::last_frame(u, first as i64)
            .map_or(small.len() - 1, |l| (l as usize).min(small.len() - 1));
        let (tx, rx) = mpsc::channel();
        let sink: crate::upscale::Sink = Box::new(move |outs| {
            let _ = tx.send(outs);
        });
        let mut run = crate::upscale::open(u, SMALL, made, first as i64, sink)?;
        let mut outs = Vec::new();
        for (i, f) in small.iter().enumerate().take(last + 1).skip(first) {
            outs.extend(match frames {
                true => run.push_frame(i as i64, f)?,
                false => run.push(i as i64, Some(i as i64), f)?,
            });
        }
        outs.extend(run.finish()?);
        put(&mut out, outs);
        while out[first..=last].iter().any(Option::is_none) {
            let outs = rx
                .recv_timeout(Duration::from_secs(600))
                .map_err(|_| Error::Invalid(format!("{name} left frames out")))?;
            put(&mut out, outs?);
        }
        drop(run);
        first = last + 1;
    }
    out.into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| Error::Invalid(format!("{name} left frames out")))
}

fn between(r: Retime, clip: &Clip, refs: &[frame::Video], i: usize) -> Result<Picture> {
    let key = (clip.path.clone(), i as u64, i as i64, i as i64 + 2);
    crate::interpolate::between(r, &key, &refs[i], &refs[i + 2], FULL, 0.5)
}

fn between_frames(clip: &Clip, frames: &[frame::Video], i: usize) -> Result<frame::Video> {
    let key = (clip.path.clone(), i as u64, i as i64, i as i64 + 2);
    crate::interpolate::between_frames(&key, &frames[i], &frames[i + 2], FULL, 0.5)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Model {
    Upscaler(Upscaler),
    Retime(Retime),
}

pub struct Speed {
    pub per_frame: Duration,
    pub frames: usize,
    pub resident: Option<u64>,
    pub peak: Option<u64>,
}

fn allocated() -> Option<u64> {
    let on = crate::screen::offscreen().ok()?;
    on.gpu
        .device
        .generate_allocator_report()
        .map(|r| r.total_allocated_bytes)
}

fn idle() -> Result<()> {
    let on = crate::screen::offscreen().map_err(Error::Invalid)?;
    on.gpu
        .device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .map(drop)
        .map_err(|e| Error::Invalid(format!("the GPU did not finish: {e}")))
}

pub fn speed(
    clip: &Clip,
    count: usize,
    (model, coding): (Model, Option<Hdr>),
    dir: &Path,
) -> Result<Speed> {
    let source = decoded(clip, count)?;
    let mut drawn = None;
    let form = (
        match model {
            Model::Upscaler(_) => crate::screen::held::Depth::Sixteen,
            Model::Retime(_) => crate::screen::held::Depth::Float,
        },
        coding,
    );
    let size = match model {
        Model::Upscaler(_) => SMALL,
        Model::Retime(_) => FULL,
    };
    let framed = matches!(
        model,
        Model::Upscaler(Upscaler::Macos) | Model::Retime(Retime::Macos)
    );
    let inputs = source
        .iter()
        .map(|f| match framed {
            true => surface_picture(&mut drawn, f, &clip.path, size, form),
            false => rgb_picture(&mut drawn, f, &clip.path, size, (0, form)),
        })
        .collect::<Result<Vec<_>>>()?;
    let pairs: Vec<usize> = (0..count.saturating_sub(2)).step_by(2).collect();
    let once = || -> Result<(Vec<Picture>, usize)> {
        match model {
            Model::Upscaler(u) => {
                crate::upscale::get_ready(dir, u, false)?;
                Ok((upscaled_pictures(u, &inputs, framed)?, inputs.len()))
            }
            Model::Retime(r) => {
                crate::interpolate::get_ready(dir, r, false)?;
                let made = pairs
                    .iter()
                    .map(|&i| match framed {
                        true => between_frames(clip, &inputs, i).map(Picture::Frame),
                        false => between(r, clip, &inputs, i),
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok((made, pairs.len()))
            }
        }
    };
    idle()?;
    let start = allocated();
    drop(once()?);
    idle()?;
    let resident = allocated();
    let done = Arc::new(AtomicBool::new(false));
    let watch = {
        let done = done.clone();
        std::thread::spawn(move || {
            let mut peak = allocated();
            while !done.load(Ordering::Relaxed) {
                peak = peak.max(allocated());
                std::thread::sleep(Duration::from_millis(2));
            }
            peak.max(allocated())
        })
    };
    let clock = Instant::now();
    let (made, frames) = once()?;
    idle()?;
    let spent = clock.elapsed();
    done.store(true, Ordering::Relaxed);
    let peak = watch.join().unwrap_or(None);
    drop(made);
    Ok(Speed {
        per_frame: spent / frames.max(1) as u32,
        frames,
        resident: start.zip(resident).map(|(s, r)| r.saturating_sub(s)),
        peak: start.zip(peak).map(|(s, p)| p.saturating_sub(s)),
    })
}

fn scores(at: &[usize], score: impl Fn(usize) -> Score + Sync) -> Vec<Score> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let per = at.len().div_ceil(threads).max(1);
    let score = &score;
    std::thread::scope(|s| {
        let parts: Vec<_> = at
            .chunks(per)
            .map(|part| s.spawn(move || part.iter().map(|&i| score(i)).collect::<Vec<_>>()))
            .collect();
        parts
            .into_iter()
            .flat_map(|p| p.join().expect("a scoring thread"))
            .collect()
    })
}

fn mean(at: &[usize], score: impl Fn(usize) -> Score + Sync) -> Score {
    average(&scores(at, score))
}

fn average(all: &[Score]) -> Score {
    let n = all.len().max(1) as f64;
    let sum = all.iter().fold([0.0; 5], |t, s| {
        [
            t[0] + s.de,
            t[1] + s.low,
            t[2] + s.mean,
            t[3] + s.light,
            t[4] + s.psnr,
        ]
    });
    Score {
        de: sum[0] / n,
        low: sum[1] / n,
        mean: sum[2] / n,
        light: sum[3] / n,
        psnr: sum[4] / n,
    }
}

fn sample(bytes: &[u8], p: usize) -> [f64; 3] {
    [0, 1, 2].map(|c| {
        let at = (p * 3 + c) * 2;
        f64::from(u16::from_le_bytes([bytes[at], bytes[at + 1]])) / 65535.0
    })
}

fn score(a: &[u8], b: &[u8], coding: Option<Hdr>) -> Score {
    let n = a.len().min(b.len()) / 6;
    let wide = FULL.0 as usize;
    let across = wide / BLOCK;
    let mut blocks = vec![[[0.0; 3]; 2]; across * (FULL.1 as usize / BLOCK)];
    let (mut de, mut squared) = (0.0, 0.0);
    for p in 0..n {
        let (x, y) = (sample(a, p), sample(b, p));
        squared += (0..3).map(|c| (x[c] - y[c]).powi(2)).sum::<f64>();
        let (x, y) = (nits(x, coding), nits(y, coding));
        de += apart(x, y);
        let (bx, by) = ((p % wide) / BLOCK, (p / wide) / BLOCK);
        if let Some(sum) = blocks.get_mut(by * across + bx).filter(|_| bx < across) {
            (0..3).for_each(|c| {
                sum[0][c] += x[c];
                sum[1][c] += y[c];
            });
        }
    }
    let mse = squared / (3 * n.max(1)) as f64;
    let area = (BLOCK * BLOCK) as f64;
    let count = blocks.len().max(1) as f64;
    let whole = blocks.iter().fold([[0.0; 3]; 2], |mut t, s| {
        (0..2).for_each(|i| (0..3).for_each(|c| t[i][c] += s[i][c] / area / count));
        t
    });
    let luma = |c: [f64; 3]| 0.2627 * c[0] + 0.6780 * c[1] + 0.0593 * c[2];
    Score {
        de: de / n.max(1) as f64,
        low: blocks
            .iter()
            .map(|s| apart(s[0].map(|v| v / area), s[1].map(|v| v / area)))
            .sum::<f64>()
            / count,
        mean: apart(whole[0], whole[1]),
        light: luma(whole[0]) / luma(whole[1]).max(1e-12),
        psnr: 10.0 * (1.0 / mse.max(1e-12)).log10(),
    }
}

const M1: f64 = 0.1593017578125;
const M2: f64 = 78.84375;
const C1: f64 = 0.8359375;
const C2: f64 = 18.8515625;
const C3: f64 = 18.6875;

fn pq_nits(code: f64) -> f64 {
    let e = code.clamp(0.0, 1.0).powf(1.0 / M2);
    10000.0 * ((e - C1).max(0.0) / (C2 - C3 * e)).powf(1.0 / M1)
}

fn pq_code(nits: f64) -> f64 {
    let y = (nits / 10000.0).clamp(0.0, 1.0).powf(M1);
    ((C1 + C2 * y) / (1.0 + C3 * y)).powf(M2)
}

fn nits(c: [f64; 3], coding: Option<Hdr>) -> [f64; 3] {
    match coding {
        Some(Hdr::Pq) => c.map(pq_nits),
        Some(Hdr::Hlg) => {
            let (a, b, k) = (0.17883277, 0.28466892, 0.55991073);
            let s = c.map(|e| {
                let e = e.clamp(0.0, 1.0);
                if e <= 0.5 {
                    e * e / 3.0
                } else {
                    (((e - k) / a).exp() + b) / 12.0
                }
            });
            let ys = 0.2627 * s[0] + 0.6780 * s[1] + 0.0593 * s[2];
            s.map(|v| 1000.0 * v * ys.max(0.0).powf(0.2))
        }
        None => {
            let l = c.map(|v| 100.0 * v.clamp(0.0, 1.0).powf(2.4));
            [
                0.6274 * l[0] + 0.3293 * l[1] + 0.0433 * l[2],
                0.0691 * l[0] + 0.9195 * l[1] + 0.0114 * l[2],
                0.0164 * l[0] + 0.0880 * l[1] + 0.8956 * l[2],
            ]
        }
    }
}

fn itp(n: [f64; 3]) -> [f64; 3] {
    let lms = [
        (1688.0 * n[0] + 2146.0 * n[1] + 262.0 * n[2]) / 4096.0,
        (683.0 * n[0] + 2951.0 * n[1] + 462.0 * n[2]) / 4096.0,
        (99.0 * n[0] + 309.0 * n[1] + 3688.0 * n[2]) / 4096.0,
    ]
    .map(pq_code);
    let [l, m, s] = lms;
    [
        0.5 * l + 0.5 * m,
        0.5 * (6610.0 * l - 13613.0 * m + 7003.0 * s) / 4096.0,
        (17933.0 * l - 17390.0 * m - 543.0 * s) / 4096.0,
    ]
}

fn apart(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (x, y) = (itp(a), itp(b));
    720.0 * (0..3).map(|i| (x[i] - y[i]).powi(2)).sum::<f64>().sqrt()
}

fn float_frame_from(size: (u32, u32), pixel_at: impl Fn(u32, u32) -> f32) -> frame::Video {
    let (w, h) = size;
    let mut f = frame::Video::new(crate::ffmpeg::format::Pixel::GBRPF32LE, w, h);
    crate::screen::held::tag(&mut f, None);
    for plane in 0..3 {
        let stride = f.stride(plane);
        let data = f.data_mut(plane);
        for y in 0..h {
            let row = &mut data[y as usize * stride..y as usize * stride + w as usize * 4];
            for (x, dst) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *dst = pixel_at(x as u32, y).to_le_bytes();
            }
        }
    }
    f
}

fn read_floats(picture: Picture, (w, h): (u32, u32)) -> Result<Vec<[f32; 4]>> {
    let raw = match picture {
        Picture::Held(h_buf) => {
            h_buf.read(w as usize * h as usize * crate::screen::held::RGBAF32)?
        }
        Picture::Frame(_) => {
            return Err(Error::Invalid(
                "a model gave a VideoToolbox frame for float RGB input".into(),
            ));
        }
    };
    Ok(rgba_floats(&raw))
}

fn rgba_floats(raw: &[u8]) -> Vec<[f32; 4]> {
    raw.as_chunks::<4>()
        .0
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| {
            [
                f32::from_le_bytes(px[0]),
                f32::from_le_bytes(px[1]),
                f32::from_le_bytes(px[2]),
                f32::from_le_bytes(px[3]),
            ]
        })
        .collect()
}

fn region_stats(
    pixels: &[[f32; 4]],
    (w, _): (u32, u32),
    xs: std::ops::Range<u32>,
    ys: std::ops::Range<u32>,
) -> (f32, f32, f32) {
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    let mut sum = 0.0_f64;
    let mut n = 0usize;
    for y in ys {
        for x in xs.clone() {
            let p = pixels[(y * w + x) as usize];
            for &v in &p[..3] {
                min = min.min(v);
                max = max.max(v);
                sum += f64::from(v);
                n += 1;
            }
        }
    }
    (min, (sum / n.max(1) as f64) as f32, max)
}

fn check_finite(pixels: &[[f32; 4]], label: &str) -> Result<(f32, f32)> {
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for (idx, p) in pixels.iter().enumerate() {
        for (c, &v) in p.iter().enumerate() {
            if !v.is_finite() {
                return Err(Error::Invalid(format!(
                    "{label}: non-finite sample at pixel {idx} channel {c}: {v}"
                )));
            }
            if c < 3 {
                min = min.min(v);
                max = max.max(v);
            }
        }
    }
    Ok((min, max))
}

pub fn check_float(dir: &Path) -> Result<()> {
    use crate::screen::held::{Depth, is_float, picture, rgb};
    const LEVELS: [f32; 4] = [-0.25, 0.5, 4.0, 16.0];
    let size = (256_u32, 256_u32);
    let mut drawn = None;
    let key_path = PathBuf::from("synthetic-float");
    let bands = float_frame_from(size, |_, y| LEVELS[(y as usize / 64).min(3)]);
    let bands_gpu = rgb_picture(
        &mut drawn,
        &bands,
        &key_path,
        size,
        (0, (Depth::Float, None)),
    )?;
    let moving_a = float_frame_from(size, |x, _| {
        if (64..96).contains(&x) {
            4.0
        } else if (160..192).contains(&x) {
            -0.25
        } else {
            0.5
        }
    });
    let moving_b = float_frame_from(size, |x, _| {
        if (80..112).contains(&x) {
            4.0
        } else if (176..208).contains(&x) {
            -0.25
        } else {
            0.5
        }
    });
    let mov_a_gpu = rgb_picture(
        &mut drawn,
        &moving_a,
        &key_path,
        size,
        (0, (Depth::Float, None)),
    )?;
    let mov_b_gpu = rgb_picture(
        &mut drawn,
        &moving_b,
        &key_path,
        size,
        (0, (Depth::Float, None)),
    )?;
    if !is_float(&bands_gpu) || !is_float(&mov_a_gpu) || !is_float(&mov_b_gpu) {
        return Err(Error::Invalid(
            "float retime check expected RGBAF32LE held pictures".into(),
        ));
    }

    let retimes = [Retime::FrameBlend, Retime::AiFast, Retime::AiSlow];
    let mut exr_frame = None;
    println!("float static (256x256 bands: -0.25, 0.5, 4.0, 16.0) & moving bars (t=0.5):");
    for (idx, &r) in retimes.iter().enumerate() {
        crate::interpolate::get_ready(dir, r, false)?;
        let model = crate::interpolate::name(r);
        let static_key = (key_path.clone(), 100 + idx as u64, 0, 1);
        let static_out =
            crate::interpolate::between(r, &static_key, &bands_gpu, &bands_gpu, size, 0.5)?;
        let static_px = read_floats(static_out, size)?;
        let (s_min, s_max) = check_finite(&static_px, model)?;
        let mut band_stats = [(0.0_f32, 0.0_f32, 0.0_f32); 4];
        for b in 0..4 {
            band_stats[b] = region_stats(
                &static_px,
                size,
                16..240,
                (b as u32 * 64 + 8)..(b as u32 * 64 + 56),
            );
            let mean_err = (band_stats[b].1 - LEVELS[b]).abs();
            if mean_err > 1e-2 {
                return Err(Error::Invalid(format!(
                    "{model} static band {} mean {:.4} drifted from {:.4}",
                    LEVELS[b], band_stats[b].1, LEVELS[b]
                )));
            }
        }
        println!(
            "  {:<18} static min={:.4} max={:.4} bands=[{:.4}, {:.4}, {:.4}, {:.4}]",
            model, s_min, s_max, band_stats[0].1, band_stats[1].1, band_stats[2].1, band_stats[3].1
        );

        let mov_key = (key_path.clone(), 200 + idx as u64, 0, 1);
        let mov_out = crate::interpolate::between(r, &mov_key, &mov_a_gpu, &mov_b_gpu, size, 0.5)?;
        let mov_px = read_floats(mov_out, size)?;
        let (m_min, m_max) = check_finite(&mov_px, model)?;
        let hi = region_stats(&mov_px, size, 80..96, 16..240);
        let lo = region_stats(&mov_px, size, 176..192, 16..240);
        println!(
            "  {:<18} moving global=[{:.4}, {:.4}] hi_bar=(min {:.3}, mean {:.3}, max {:.3}) lo_bar=(min {:.3}, mean {:.3}, max {:.3})",
            model, m_min, m_max, hi.0, hi.1, hi.2, lo.0, lo.1, lo.2
        );
        if m_min > -0.1 || m_max < 3.5 {
            return Err(Error::Invalid(format!(
                "{model} moving bars clipped out-of-range values: min={m_min:.4}, max={m_max:.4}"
            )));
        }

        if r == Retime::AiSlow {
            let held_out = crate::interpolate::between(
                r,
                &(key_path.clone(), 300, 0, 1),
                &bands_gpu,
                &bands_gpu,
                size,
                0.5,
            )?;
            if let Picture::Held(h) = held_out {
                exr_frame = Some(picture(h, size, None, (Depth::Float, None))?);
            }
        }
    }

    let held_f = exr_frame.ok_or_else(|| Error::Invalid("missing EMA float frame".into()))?;
    let round_trip = rgb_picture(
        &mut drawn,
        &held_f,
        &key_path,
        size,
        (0, (Depth::Float, None)),
    )?;
    let rt_px = rgba_floats(&rgb(&round_trip)?);
    let plane_len = (size.0 * size.1) as usize * 4;
    let mut planes = vec![0_u8; plane_len * 3];
    for (idx, p) in rt_px.iter().enumerate() {
        let off = idx * 4;
        planes[off..off + 4].copy_from_slice(&p[1].to_le_bytes());
        planes[plane_len + off..plane_len + off + 4].copy_from_slice(&p[2].to_le_bytes());
        planes[plane_len * 2 + off..plane_len * 2 + off + 4].copy_from_slice(&p[0].to_le_bytes());
    }
    let temp = std::env::temp_dir().join("vidcut-float-retime-check.exr");
    let fps = vidcut_core::time::Rational::new(24, 1).map_err(|e| Error::Invalid(e.to_string()))?;
    crate::export::openexr::Writer::still(size, fps).write(&planes, None, &temp)?;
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
    let exr_px = &readback.layer_data.channel_data.pixels;
    let mut exr_bands = [0.0_f32; 4];
    for b in 0..4 {
        exr_bands[b] = region_stats(
            exr_px,
            size,
            16..240,
            (b as u32 * 64 + 8)..(b as u32 * 64 + 56),
        )
        .1;
        if (exr_bands[b] - LEVELS[b]).abs() > 1e-2 {
            return Err(Error::Invalid(format!(
                "OpenEXR round-trip band {} gave {:.4}",
                LEVELS[b], exr_bands[b]
            )));
        }
    }
    println!(
        "  OpenEXR round-trip bands=[{:.4}, {:.4}, {:.4}, {:.4}]",
        exr_bands[0], exr_bands[1], exr_bands[2], exr_bands[3]
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{apart, nits, pq_nits, score};
    use vidcut_core::model::Hdr;

    #[test]
    fn half_of_pq_is_92_nits() {
        assert!((pq_nits(0.5) - 92.245_708_994).abs() < 1e-6);
    }

    #[test]
    fn a_color_is_no_distance_from_itself() {
        let c = nits([0.4, 0.5, 0.6], Some(Hdr::Pq));
        assert_eq!(apart(c, c), 0.0);
    }

    #[test]
    fn pixels_swapped_in_a_block_keep_the_means() {
        let (white, black) = ([255u8; 6], [0u8; 6]);
        let a = [white, black].concat();
        let b = [black, white].concat();
        let s = score(&a, &b, None);
        assert_eq!((s.low, s.mean), (0.0, 0.0));
    }
}
