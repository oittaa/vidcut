use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use vidcut_project::model::{Hdr, Retime, Sharpness, Upscaler};

use crate::export::video::rgb_picture;
use vidcut_ai::upscale::{Out, Picture};
use vidcut_media::decode::{Input, Reading, VideoReader};
use vidcut_media::error::{Error, Result};
use vidcut_media::ffmpeg::frame;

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

fn upscale_depth(u: Upscaler) -> vidcut_media::card::held::Depth {
    match u {
        Upscaler::AiFast | Upscaler::AiSlow | Upscaler::Macos => {
            vidcut_media::card::held::Depth::Float
        }
        _ => vidcut_media::card::held::Depth::Sixteen,
    }
}

pub fn run(
    clip: &Clip,
    count: usize,
    (upscalers, retimes): (&[Upscaler], &[Retime]),
    dir: &Path,
) -> Result<Vec<Row>> {
    use vidcut_media::card::held::Depth;
    let source = decoded(clip, count)?;
    let hdr = vidcut_media::color::Source::of(&source[0]).hdr;
    let mut drawn = None;
    let mut rows = Vec::new();
    let codings = [Some(hdr.unwrap_or(Hdr::Pq)), None];
    let sharp = vidcut_draw::screen::kernel(Some(Sharpness::Medium));
    for coding in codings {
        let space = vidcut_project::model::TimelineSpace::from_hdr(coding);
        let form = (Depth::Sixteen, space);
        let refs = draw_all(&mut drawn, &source, &clip.path, FULL, (0, form))?;
        let truth = refs.iter().map(bytes).collect::<Result<Vec<_>>>()?;
        let small = match upscalers.is_empty() {
            true => Vec::new(),
            false => draw_all(&mut drawn, &source, &clip.path, SMALL, (0, form))?,
        };
        let small_float = match upscalers.iter().any(|&u| upscale_depth(u) == Depth::Float) {
            true => draw_all(
                &mut drawn,
                &source,
                &clip.path,
                SMALL,
                (0, (Depth::Float, space)),
            )?,
            false => Vec::new(),
        };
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
            vidcut_ai::upscale::get_ready(dir, u, false)?;
            let made = match upscale_depth(u) {
                Depth::Float => upscaled(u, &small_float, Depth::Float)?,
                d => upscaled(u, &small, d)?,
            };
            rows.push(Row {
                clip: clip.name.clone(),
                test: "Upscale",
                coding: coding_name(coding),
                model: u.model_name(),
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
        let retime_refs = draw_all(
            &mut drawn,
            &source,
            &clip.path,
            FULL,
            (0, (Depth::Float, space)),
        )?;
        let made_by = |r: Retime| {
            pairs
                .iter()
                .map(|&i| read(between(r, clip, &retime_refs, i)?, Depth::Float))
                .collect::<Result<Vec<_>>>()
        };
        let blend = made_by(Retime::FrameBlend)?;
        let all: Vec<usize> = (0..pairs.len()).collect();
        let blended = scores(&all, |k| score(&blend[k], &truth[pairs[k] + 1], coding));
        let kept: Vec<usize> = all.into_iter().filter(|&k| blended[k].de < CUT).collect();
        let base = average(&kept.iter().map(|&k| blended[k]).collect::<Vec<_>>());
        for &r in retimes {
            vidcut_ai::interpolate::get_ready(dir, r, false)?;
            let made = made_by(r)?;
            rows.push(Row {
                clip: clip.name.clone(),
                test: "Retime",
                coding: coding_name(coding),
                model: r.model_name(),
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
    let hdr = vidcut_media::color::Source::of(&source[0]).hdr;
    let form = (
        vidcut_media::card::held::Depth::Sixteen,
        vidcut_project::model::TimelineSpace::from_hdr(Some(hdr.unwrap_or(Hdr::Pq))),
    );
    let mut drawn = None;
    let path = clip.path.as_path();
    let truth = bytes(&rgb_picture(&mut drawn, &source[k], path, FULL, (0, form))?)?;
    let small = source
        .iter()
        .map(|f| rgb_picture(&mut drawn, f, path, SMALL, (0, form)))
        .collect::<Result<Vec<_>>>()?;
    let small_float = match upscalers
        .iter()
        .any(|&u| upscale_depth(u) == vidcut_media::card::held::Depth::Float)
    {
        true => source
            .iter()
            .map(|f| {
                rgb_picture(
                    &mut drawn,
                    f,
                    path,
                    SMALL,
                    (0, (vidcut_media::card::held::Depth::Float, form.1)),
                )
            })
            .collect::<Result<Vec<_>>>()?,
        false => Vec::new(),
    };
    let sharp = vidcut_draw::screen::kernel(Some(Sharpness::Medium));
    let classic = bytes(&rgb_picture(
        &mut drawn,
        &small[k],
        path,
        FULL,
        (sharp, form),
    )?)?;
    let mut out = vec![("truth".into(), truth), ("classic".into(), classic)];
    for &u in upscalers {
        vidcut_ai::upscale::get_ready(dir, u, false)?;
        let mut made = match upscale_depth(u) {
            vidcut_media::card::held::Depth::Float => {
                upscaled(u, &small_float, vidcut_media::card::held::Depth::Float)?
            }
            d => upscaled(u, &small, d)?,
        };
        out.push((u.model_name().into(), made.swap_remove(k)));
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
    drawn: &mut Option<vidcut_draw::make::Single>,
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
    use vidcut_media::card::held::Depth;
    match Depth::of(f) {
        Depth::Eight => Err(Error::Invalid("an 8-bit picture in a 16-bit pipe".into())),
        Depth::Sixteen => vidcut_media::card::held::rgb(f),
        Depth::Float => Ok(rgb48_of_floats(&vidcut_media::card::held::rgb(f)?)),
    }
}

fn read(picture: Picture, depth: vidcut_media::card::held::Depth) -> Result<Vec<u8>> {
    use vidcut_media::card::held::{Depth, RGB48, RGBAF32};
    let Picture::Held(h) = picture;
    match depth {
        Depth::Eight => Err(Error::Invalid("an 8-bit picture in a 16-bit pipe".into())),
        Depth::Sixteen => h.read(FULL.0 as usize * FULL.1 as usize * RGB48),
        Depth::Float => Ok(rgb48_of_floats(
            &h.read(FULL.0 as usize * FULL.1 as usize * RGBAF32)?,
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

fn upscaled(
    u: Upscaler,
    small: &[frame::Video],
    depth: vidcut_media::card::held::Depth,
) -> Result<Vec<Vec<u8>>> {
    upscaled_pictures(u, small)?
        .into_iter()
        .map(|p| read(p, depth))
        .collect()
}

fn upscaled_pictures(u: Upscaler, small: &[frame::Video]) -> Result<Vec<Picture>> {
    upscaled_pictures_at(u, SMALL, FULL, small)
}

fn upscaled_pictures_at(
    u: Upscaler,
    from: (u32, u32),
    to: (u32, u32),
    small: &[frame::Video],
) -> Result<Vec<Picture>> {
    let name = u.model_name();
    let made = vidcut_ai::upscale::made_size(u, from, to);
    if made != to {
        return Err(Error::Invalid(format!(
            "{name} makes {}x{}, not {}x{}",
            made.0, made.1, to.0, to.1
        )));
    }
    let mut out: Vec<Option<Picture>> = (0..small.len()).map(|_| None).collect();
    let mut first = 0;
    while first < small.len() {
        let last = vidcut_ai::upscale::last_frame(u, first as i64)
            .map_or(small.len() - 1, |l| (l as usize).min(small.len() - 1));
        let (tx, rx) = mpsc::channel();
        let sink: vidcut_ai::upscale::Sink = Box::new(move |outs| {
            let _ = tx.send(outs);
        });
        let space = small
            .first()
            .map_or(vidcut_project::model::TimelineSpace::Sdr, |f| {
                vidcut_media::color::Source::of(f).timeline_space()
            });
        let mut run = vidcut_ai::upscale::open(u, from, made, space, first as i64, sink)?;
        let mut outs = Vec::new();
        for (i, f) in small.iter().enumerate().take(last + 1).skip(first) {
            outs.extend(run.push(i as i64, Some(i as i64), f)?);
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
    vidcut_ai::interpolate::between(r, &key, &refs[i], &refs[i + 2], FULL, 0.5)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Model {
    Upscaler(Upscaler),
    Retime(Retime),
}

pub struct Speed {
    pub per_frame: Duration,
    pub flow: Duration,
    pub frames: usize,
    pub resident: Option<u64>,
    pub peak: Option<u64>,
}

fn allocated() -> Option<u64> {
    let on = vidcut_media::card::offscreen().ok()?;
    on.card
        .device
        .generate_allocator_report()
        .map(|r| r.total_allocated_bytes)
}

fn idle() -> Result<()> {
    let on = vidcut_media::card::offscreen().map_err(Error::Invalid)?;
    on.card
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
            Model::Upscaler(u) => upscale_depth(u),
            Model::Retime(_) => vidcut_media::card::held::Depth::Float,
        },
        vidcut_project::model::TimelineSpace::from_hdr(coding),
    );
    let size = match model {
        Model::Upscaler(_) => SMALL,
        Model::Retime(_) => FULL,
    };
    let inputs = source
        .iter()
        .map(|f| rgb_picture(&mut drawn, f, &clip.path, size, (0, form)))
        .collect::<Result<Vec<_>>>()?;
    let pairs: Vec<usize> = (0..count.saturating_sub(2)).step_by(2).collect();
    let once = || -> Result<(Vec<Picture>, usize)> {
        match model {
            Model::Upscaler(u) => {
                vidcut_ai::upscale::get_ready(dir, u, false)?;
                Ok((upscaled_pictures(u, &inputs)?, inputs.len()))
            }
            Model::Retime(r) => {
                vidcut_ai::interpolate::get_ready(dir, r, false)?;
                let made = pairs
                    .iter()
                    .map(|&i| between(r, clip, &inputs, i))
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
    let flow_before = vidcut_ai::interpolate::macos_flow_spent();
    let clock = Instant::now();
    let (made, frames) = once()?;
    idle()?;
    let spent = clock.elapsed();
    let flow = vidcut_ai::interpolate::macos_flow_spent().saturating_sub(flow_before);
    done.store(true, Ordering::Relaxed);
    let peak = watch.join().unwrap_or(None);
    drop(made);
    Ok(Speed {
        per_frame: spent / frames.max(1) as u32,
        flow: flow / frames.max(1) as u32,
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
    rgb_float_frame_from(size, |x, y| [pixel_at(x, y); 3])
}

fn rgb_float_frame_from(size: (u32, u32), pixel_at: impl Fn(u32, u32) -> [f32; 3]) -> frame::Video {
    let (w, h) = size;
    let mut f = frame::Video::new(vidcut_media::ffmpeg::format::Pixel::GBRPF32LE, w, h);
    vidcut_media::card::held::tag(&mut f, vidcut_project::model::TimelineSpace::Sdr);
    for (plane, channel) in [1, 2, 0].into_iter().enumerate() {
        let stride = f.stride(plane);
        let data = f.data_mut(plane);
        for y in 0..h {
            let row = &mut data[y as usize * stride..y as usize * stride + w as usize * 4];
            for (x, dst) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *dst = pixel_at(x as u32, y)[channel].to_le_bytes();
            }
        }
    }
    f
}

fn speckle(x: u32, y: u32, seed: u32) -> f32 {
    let cell = (x / 48).wrapping_mul(73_856_093) ^ (y / 48).wrapping_mul(19_349_663) ^ seed;
    0.2 + 0.6 * (cell.wrapping_mul(0x9E37_79B1) >> 24) as f32 / 255.0
}

fn read_floats(picture: Picture, (w, h): (u32, u32)) -> Result<Vec<[f32; 4]>> {
    let Picture::Held(held) = picture;
    let raw = held.read(w as usize * h as usize * vidcut_media::card::held::RGBAF32)?;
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

fn round_trip_exr(
    held_f: &frame::Video,
    size: (u32, u32),
    levels: &[f32; 4],
    name: &str,
) -> Result<[f32; 4]> {
    use vidcut_media::card::held::{Depth, rgb};
    let mut drawn = None;
    let key_path = PathBuf::from(name);
    let round_trip = rgb_picture(
        &mut drawn,
        held_f,
        &key_path,
        size,
        (0, (Depth::Float, vidcut_project::model::TimelineSpace::Sdr)),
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
    let temp = std::env::temp_dir().join(format!("vidcut-{name}.exr"));
    let fps =
        vidcut_project::time::Rational::new(24, 1).map_err(|e| Error::Invalid(e.to_string()))?;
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
        if (exr_bands[b] - levels[b]).abs() > 1e-2 {
            return Err(Error::Invalid(format!(
                "OpenEXR round-trip ({name}) band {} gave {:.4}",
                levels[b], exr_bands[b]
            )));
        }
    }
    Ok(exr_bands)
}

fn failed(why: &str) -> Error {
    Error::Invalid(why.into())
}

fn best(times: &[(Duration, Duration)]) -> (Duration, Duration) {
    times
        .iter()
        .skip(1)
        .copied()
        .min_by_key(|t| t.1)
        .unwrap_or_default()
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

pub fn check_sharing(report: &mut dyn Write) -> Result<()> {
    use vidcut_media::card::held::{self, Depth, Held, RGBAF32};
    use wgpu::util::DeviceExt;
    const SIZE: (u32, u32) = (3840, 2160);
    const LEVELS: [f32; 4] = [-0.25, 0.5, 4.0, 16.0];
    const RUNS: usize = 3;
    let on = vidcut_media::card::offscreen().map_err(Error::Invalid)?;
    let (device, queue) = on.card.handles();
    let info = &on.adapter;
    writeln!(
        report,
        "share: one {}x{} float picture, values {} to {}",
        SIZE.0, SIZE.1, -LEVELS[3], LEVELS[3]
    )?;
    writeln!(
        report,
        "drawing device: {:?} on {}",
        info.backend, info.name
    )?;
    if !vidcut_media::card::shared::possible(device) {
        return Err(failed("the drawing device can't share memory"));
    }
    vidcut_media::gpus::set_viewer_gpu(vidcut_media::gpus::adapter_id(
        info.vendor,
        info.device,
        &info.device_pci_bus_id,
    ));
    held::share_again();
    let pixels = SIZE.0 as usize * SIZE.1 as usize;
    let bytes: Vec<u8> = (0..pixels)
        .flat_map(|i| {
            let v = LEVELS[i * LEVELS.len() / pixels];
            [v, -v, v * 0.5, 1.0]
        })
        .flat_map(f32::to_le_bytes)
        .collect();
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("vidcut share check"),
        contents: &bytes,
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_SRC
            | wgpu::BufferUsages::COPY_DST,
    });
    let f = held::picture(
        Held::new(buffer, (device, queue), on.card.id()),
        SIZE,
        Some(0),
        (Depth::Float, vidcut_project::model::TimelineSpace::Sdr),
    )?;
    let (adapter, viewer, viewer_queue) =
        vidcut_media::card::device("vidcut share check", vidcut_media::gpus::in_use().as_ref())
            .map_err(Error::Invalid)?;
    let viewer_info = adapter.get_info();
    writeln!(
        report,
        "viewer device:  {:?} on {}",
        viewer_info.backend, viewer_info.name
    )?;
    let up = viewer.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vidcut share check"),
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let wait = |done| {
        viewer
            .poll(wgpu::PollType::Wait {
                submission_index: Some(done),
                timeout: None,
            })
            .map_err(|e| failed(&e.to_string()))
    };
    let mut memory = Vec::new();
    for _ in 0..=RUNS {
        let clock = Instant::now();
        let down = held::in_memory(&f)?;
        let came_down = clock.elapsed();
        let rgb = vidcut_media::buffers::packed(&down, RGBAF32);
        viewer_queue.write_buffer(&up, 0, &rgb);
        wait(viewer_queue.submit([]))?;
        memory.push((came_down, clock.elapsed()));
    }
    let mut shared = Vec::new();
    let mut imported = None;
    for _ in 0..=RUNS {
        let clock = Instant::now();
        let out = held::shared(&f)
            .ok_or_else(|| failed("the drawing device did not share the picture"))?;
        let copied = clock.elapsed();
        let buffer = held::of(&out)
            .and_then(|h| h.imported_on(&viewer))
            .ok_or_else(|| failed("the shared picture has no shared memory"))?
            .map_err(|e| failed(&format!("the viewer's device did not import it: {e}")))?;
        shared.push((copied, clock.elapsed()));
        imported = Some(buffer);
    }
    let imported = imported.ok_or_else(|| failed("no shared picture"))?;
    let back = Held::new(imported, (&viewer, &viewer_queue), 0).read(bytes.len())?;
    let (memory, shared) = (best(&memory), best(&shared));
    writeln!(
        report,
        "through memory: {:.1} ms (down {:.1} ms, up {:.1} ms)",
        ms(memory.1),
        ms(memory.0),
        ms(memory.1 - memory.0)
    )?;
    writeln!(
        report,
        "on the GPU:     {:.1} ms (copy {:.1} ms, import {:.2} ms)",
        ms(shared.1),
        ms(shared.0),
        ms(shared.1 - shared.0)
    )?;
    writeln!(report, "(the best of {RUNS} runs after one more)")?;
    let floats: Vec<f32> = back
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let (low, high) = floats
        .iter()
        .fold((f32::MAX, f32::MIN), |(l, h), &v| (l.min(v), h.max(v)));
    let same = back.len() == bytes.len() && back == bytes;
    writeln!(
        report,
        "values on the viewer's device: {}, from {low} to {high}",
        match same {
            true => "the same as drawn",
            false => "NOT the same as drawn",
        }
    )?;
    if !same {
        return Err(failed("the viewer's device read other values"));
    }
    if shared.1 >= memory.1 {
        return Err(failed(&format!(
            "the share took {:.1} ms, not less than {:.1} ms through memory",
            ms(shared.1),
            ms(memory.1)
        )));
    }
    writeln!(
        report,
        "PASS: the viewer's device reads the picture on the GPU, {:.1}x as fast as through memory",
        memory.1.as_secs_f64() / shared.1.as_secs_f64()
    )?;
    Ok(())
}

pub fn check_macos(report: &mut dyn Write, dir: &Path, clip: &Clip) -> Result<()> {
    use vidcut_media::card::held::Depth;
    const LEVELS: [f32; 4] = [-0.25, 0.5, 4.0, 16.0];
    const SIDES: (f32, f32) = (0.2, 0.8);
    const FRAMES: usize = 30;
    vidcut_ai::upscale::get_ready(dir, Upscaler::Macos, false)?;
    let name = Upscaler::Macos.model_name();
    let big = FULL;
    writeln!(
        report,
        "{name}: {FRAMES} float frames to {}x{}, bands {LEVELS:?}, the 0.5 band split {SIDES:?}",
        big.0, big.1
    )?;
    let mut drawn = None;
    let path = PathBuf::from("synthetic-float");
    for small in [SMALL, (640, 360)] {
        let rows = small.1 / LEVELS.len() as u32;
        let bands = float_frame_from(small, |x, y| match (y / rows).min(3) {
            1 if x < small.0 / 2 => SIDES.0,
            1 => SIDES.1,
            b => LEVELS[b as usize],
        });
        let picture = rgb_picture(
            &mut drawn,
            &bands,
            &path,
            small,
            (0, (Depth::Float, vidcut_project::model::TimelineSpace::Sdr)),
        )?;
        let frames = (0..FRAMES)
            .map(|_| vidcut_media::buffers::frame_ref(&picture))
            .collect::<Result<Vec<_>>>()?;
        let clock = Instant::now();
        let made = upscaled_pictures_at(Upscaler::Macos, small, big, &frames)?;
        let per_frame = clock.elapsed() / FRAMES as u32;
        let last = made.into_iter().last().ok_or_else(|| failed("no frame"))?;
        let px = read_floats(last, big)?;
        let (low, high) = check_finite(&px, name)?;
        let band = big.1 / LEVELS.len() as u32;
        let ys = |b: u32| (b * band + band / 4)..(b * band + band * 3 / 4);
        let mid = big.0 / 2;
        let means: Vec<f32> = (0..LEVELS.len() as u32)
            .map(|b| region_stats(&px, big, 64..big.0 - 64, ys(b)).1)
            .collect();
        let left = region_stats(&px, big, 64..mid - 64, ys(1)).1;
        let right = region_stats(&px, big, mid + 64..big.0 - 64, ys(1)).1;
        let row = (band + band / 2) * big.0;
        let edge = (0..big.0)
            .find(|&x| px[(row + x) as usize][1] >= 0.5)
            .unwrap_or(0);
        writeln!(
            report,
            "  from {}x{}: bands {means:.4?}, sides [{left:.4}, {right:.4}], edge at x {edge} of {mid}, values {low:.4} to {high:.4}, {:.1} ms a frame",
            small.0,
            small.1,
            ms(per_frame)
        )?;
        for (b, (mean, level)) in means.iter().zip(LEVELS).enumerate() {
            if b != 1 && (mean - level).abs() > 1e-2 {
                return Err(failed(&format!(
                    "from {}x{}, the band of {level} came out as {mean:.4}",
                    small.0, small.1
                )));
            }
        }
        if (left - SIDES.0).abs() > 1e-2 || (right - SIDES.1).abs() > 1e-2 {
            return Err(failed(&format!(
                "from {}x{}, the sides {SIDES:?} came out as [{left:.4}, {right:.4}]",
                small.0, small.1
            )));
        }
        if edge.abs_diff(mid) > 2 {
            return Err(failed(&format!(
                "from {}x{}, the edge moved from x {mid} to x {edge}",
                small.0, small.1
            )));
        }
    }
    check_macos_retime(report, dir, &mut drawn, &path)?;
    check_macos_clip(report, clip)?;
    writeln!(
        report,
        "PASS: the AI of macOS keeps the values outside 0..1 and the place of an edge"
    )?;
    Ok(())
}

fn check_macos_clip(report: &mut dyn Write, clip: &Clip) -> Result<()> {
    use vidcut_media::card::held::{Depth, rgb};
    const FRAMES: usize = 15;
    const GAIN: f32 = 2.0;
    let name = Retime::Macos.model_name();
    let size = FULL;
    let source = decoded(clip, FRAMES)?;
    let coding = vidcut_media::color::Source::of(&source[0])
        .hdr
        .unwrap_or(Hdr::Pq);
    let mut drawn = None;
    let gained = source
        .iter()
        .map(|f| {
            let p = rgb_picture(
                &mut drawn,
                f,
                &clip.path,
                size,
                (
                    0,
                    (
                        Depth::Float,
                        vidcut_project::model::TimelineSpace::from_hdr(Some(coding)),
                    ),
                ),
            )?;
            Ok(rgba_floats(&rgb(&p)?)
                .into_iter()
                .map(|[r, g, b, _]| [r * GAIN, g * GAIN, b * GAIN])
                .collect::<Vec<_>>())
        })
        .collect::<Result<Vec<_>>>()?;
    let path = PathBuf::from("gained-clip");
    let mut fed = None;
    let mut held = |px: &[[f32; 3]], keep: fn(f32) -> f32| {
        let f = rgb_float_frame_from(size, |x, y| px[(y * size.0 + x) as usize].map(keep));
        rgb_picture(
            &mut fed,
            &f,
            &path,
            size,
            (0, (Depth::Float, vidcut_project::model::TimelineSpace::Sdr)),
        )
    };
    let ends: Vec<&[[f32; 3]]> = gained.iter().step_by(2).map(Vec::as_slice).collect();
    let inputs = ends
        .iter()
        .map(|px| held(px, |v| v))
        .collect::<Result<Vec<_>>>()?;
    let clamped = ends
        .iter()
        .map(|px| held(px, |v| v.clamp(0.0, 1.0)))
        .collect::<Result<Vec<_>>>()?;
    let outside = |v: f32| !(0.0..=1.0).contains(&v);
    let over = |v: f32| v - v.clamp(0.0, 1.0);
    let truths: Vec<&[[f32; 3]]> = gained
        .iter()
        .skip(1)
        .step_by(2)
        .map(Vec::as_slice)
        .collect();
    let pixels = truths
        .iter()
        .flat_map(|px| px.iter())
        .filter(|p| p.iter().any(|&v| outside(v)))
        .count();
    let (mut clipped, mut samples) = (0.0_f64, 0_u64);
    for &v in truths.iter().flat_map(|px| px.iter()).flatten() {
        if outside(v) {
            clipped += f64::from(over(v).abs());
            samples += 1;
        }
    }
    let share = pixels as f64 / (truths.len() * size.0 as usize * size.1 as usize) as f64;
    writeln!(
        report,
        "{name}: {} at {} s, {} code values times {GAIN}, every other one of {FRAMES} frames made",
        clip.name,
        clip.start,
        coding_name(Some(coding))
    )?;
    writeln!(
        report,
        "  {:.2}% of the pixels outside 0..1; clipped to 0..1, they are off by {:.4}",
        share * 100.0,
        clipped / samples.max(1) as f64
    )?;
    let mut sums = [[(0.0_f64, 0_u64); 2]; 2];
    let mut spent = Duration::ZERO;
    for (j, truth) in truths.iter().enumerate() {
        let made = |pictures: &[frame::Video], id: u64| {
            let key = (path.clone(), id, 2 * j as i64, 2 * j as i64 + 2);
            let (a, b) = (&pictures[j], &pictures[j + 1]);
            read_floats(
                vidcut_ai::interpolate::between(Retime::Macos, &key, a, b, size, 0.5)?,
                size,
            )
        };
        let clock = Instant::now();
        let moved = made(&inputs, 500)?;
        if j > 0 {
            spent += clock.elapsed();
        }
        let still = made(&clamped, 501)?;
        check_finite(&moved, name)?;
        let (a, b) = (ends[j], ends[j + 1]);
        for (i, t) in truth.iter().enumerate() {
            for c in 0..3 {
                let plain = still[i][c] + 0.5 * (over(a[i][c]) + over(b[i][c]));
                let at = usize::from(!outside(t[c]));
                for (rule, v) in [moved[i][c], plain].into_iter().enumerate() {
                    sums[rule][at].0 += f64::from((v - t[c]).abs());
                    sums[rule][at].1 += 1;
                }
            }
        }
    }
    let mean = |(sum, n): (f64, u64)| sum / n.max(1) as f64;
    writeln!(
        report,
        "  with the optical flow: off by {:.4} outside 0..1 and {:.4} inside, {:.1} ms a frame",
        mean(sums[0][0]),
        mean(sums[0][1]),
        ms(spent / (truths.len() - 1).max(1) as u32)
    )?;
    writeln!(
        report,
        "  the plain mix at the same pixel: off by {:.4} outside 0..1 and {:.4} inside",
        mean(sums[1][0]),
        mean(sums[1][1])
    )?;
    if mean(sums[0][0]) > mean(sums[1][0]) {
        return Err(failed(&format!(
            "{name}: with the optical flow, the values outside 0..1 are off by {:.4}, more than {:.4} with the plain mix",
            mean(sums[0][0]),
            mean(sums[1][0])
        )));
    }
    Ok(())
}

fn check_macos_retime(
    report: &mut dyn Write,
    dir: &Path,
    drawn: &mut Option<vidcut_draw::make::Single>,
    path: &Path,
) -> Result<()> {
    use vidcut_media::card::held::Depth;
    const LEVELS: [f32; 4] = [-0.25, 0.5, 4.0, 16.0];
    const BARS: [(u32, f32); 2] = [(480, 4.0), (1200, 16.0)];
    const WIDE: u32 = 240;
    const MOVE: u32 = 120;
    const MADE: [(u32, u32, f32); 6] = [
        (556, 764, 4.0),
        (496, 524, 0.5),
        (796, 824, 0.5),
        (1276, 1484, 16.0),
        (1216, 1244, 0.5),
        (1516, 1544, 0.5),
    ];
    const FLOW_AT: std::ops::Range<u32> = 616..704;
    let r = Retime::Macos;
    vidcut_ai::interpolate::get_ready(dir, r, false)?;
    let name = r.model_name();
    let size = FULL;
    let float = (0, (Depth::Float, vidcut_project::model::TimelineSpace::Sdr));
    let rows = size.1 / LEVELS.len() as u32;
    let bands = float_frame_from(size, |_, y| LEVELS[(y / rows).min(3) as usize]);
    let bars = |shift: u32| {
        rgb_float_frame_from(size, move |x, y| {
            BARS.iter()
                .find(|(at, _)| (at + shift..at + shift + WIDE).contains(&x))
                .map_or([0.5, speckle(x, y, 1), speckle(x, y, 2)], |&(_, v)| {
                    [v, speckle(x - shift, y, 3), speckle(x - shift, y, 4)]
                })
        })
    };
    let still = rgb_picture(drawn, &bands, path, size, float)?;
    let (a, b) = (
        rgb_picture(drawn, &bars(0), path, size, float)?,
        rgb_picture(drawn, &bars(MOVE), path, size, float)?,
    );
    writeln!(
        report,
        "{name}: {}x{} float pictures, still bands {LEVELS:?}, red bars {BARS:?} with a texture, that move {MOVE} px",
        size.0, size.1
    )?;
    let clock = Instant::now();
    let key = (path.to_path_buf(), 400, 0, 1);
    let made = vidcut_ai::interpolate::between(r, &key, &still, &still, size, 0.5)?;
    let still_took = clock.elapsed();
    let px = read_floats(made, size)?;
    check_finite(&px, name)?;
    let ys = |b: u32| (b * rows + rows / 4)..(b * rows + rows * 3 / 4);
    let means: Vec<f32> = (0..LEVELS.len() as u32)
        .map(|b| region_stats(&px, size, 64..size.0 - 64, ys(b)).1)
        .collect();
    let key = (path.to_path_buf(), 401, 0, 1);
    let made = vidcut_ai::interpolate::between(r, &key, &a, &b, size, 0.5)?;
    let (flow, [forward, backward]) =
        vidcut_ai::interpolate::macos_flow((FLOW_AT, 64..size.1 - 64))?;
    let px = read_floats(made, size)?;
    let (low, high) = check_finite(&px, name)?;
    let red = |xs: std::ops::Range<u32>| {
        let ys = 64..size.1 - 64;
        let n = xs.len() * ys.len();
        let sum: f64 = ys
            .flat_map(|y| xs.clone().map(move |x| (y * size.0 + x) as usize))
            .map(|i| f64::from(px[i][0]))
            .sum();
        (sum / n.max(1) as f64) as f32
    };
    let places: Vec<f32> = MADE.iter().map(|&(from, to, _)| red(from..to)).collect();
    writeln!(
        report,
        "  still bands {means:.4?}, values {low:.4} to {high:.4}; {:.1} ms",
        ms(still_took)
    )?;
    writeln!(
        report,
        "  flow {flow}; over x {FLOW_AT:?}: forward {forward:.1?}, backward {backward:.1?} px; the bars move {MOVE} px"
    )?;
    writeln!(
        report,
        "  made frame, red at x {:?}: {places:.4?}; in place: {:?}",
        MADE.map(|(from, to, _)| from..to),
        MADE.map(|(_, _, level)| level)
    )?;
    for (mean, level) in means.iter().zip(LEVELS) {
        if (mean - level).abs() > 1e-2 {
            return Err(failed(&format!(
                "{name}: the still band of {level} came out as {mean:.4}"
            )));
        }
    }
    Ok(())
}

pub fn check_float(report: &mut dyn Write, dir: &Path) -> Result<()> {
    use vidcut_media::card::held::{Depth, is_float, picture};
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
        (0, (Depth::Float, vidcut_project::model::TimelineSpace::Sdr)),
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
        (0, (Depth::Float, vidcut_project::model::TimelineSpace::Sdr)),
    )?;
    let mov_b_gpu = rgb_picture(
        &mut drawn,
        &moving_b,
        &key_path,
        size,
        (0, (Depth::Float, vidcut_project::model::TimelineSpace::Sdr)),
    )?;
    if !is_float(&bands_gpu) || !is_float(&mov_a_gpu) || !is_float(&mov_b_gpu) {
        return Err(Error::Invalid(
            "float retime check expected RGBAF32LE held pictures".into(),
        ));
    }

    let retimes = [Retime::FrameBlend, Retime::AiFast, Retime::AiSlow];
    let mut exr_frame = None;
    writeln!(
        report,
        "float static (256x256 bands: -0.25, 0.5, 4.0, 16.0) & moving bars (t=0.5):"
    )?;
    for (idx, &r) in retimes.iter().enumerate() {
        vidcut_ai::interpolate::get_ready(dir, r, false)?;
        let model = r.model_name();
        let static_key = (key_path.clone(), 100 + idx as u64, 0, 1);
        let static_out =
            vidcut_ai::interpolate::between(r, &static_key, &bands_gpu, &bands_gpu, size, 0.5)?;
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
        writeln!(
            report,
            "  {:<18} static min={:.4} max={:.4} bands=[{:.4}, {:.4}, {:.4}, {:.4}]",
            model, s_min, s_max, band_stats[0].1, band_stats[1].1, band_stats[2].1, band_stats[3].1
        )?;

        let mov_key = (key_path.clone(), 200 + idx as u64, 0, 1);
        let mov_out =
            vidcut_ai::interpolate::between(r, &mov_key, &mov_a_gpu, &mov_b_gpu, size, 0.5)?;
        let mov_px = read_floats(mov_out, size)?;
        let (m_min, m_max) = check_finite(&mov_px, model)?;
        let hi = region_stats(&mov_px, size, 80..96, 16..240);
        let lo = region_stats(&mov_px, size, 176..192, 16..240);
        writeln!(
            report,
            "  {:<18} moving global=[{:.4}, {:.4}] hi_bar=(min {:.3}, mean {:.3}, max {:.3}) lo_bar=(min {:.3}, mean {:.3}, max {:.3})",
            model, m_min, m_max, hi.0, hi.1, hi.2, lo.0, lo.1, lo.2
        )?;
        if m_min > -0.1 || m_max < 3.5 {
            return Err(Error::Invalid(format!(
                "{model} moving bars clipped out-of-range values: min={m_min:.4}, max={m_max:.4}"
            )));
        }

        if r == Retime::AiSlow {
            let held_out = vidcut_ai::interpolate::between(
                r,
                &(key_path.clone(), 300, 0, 1),
                &bands_gpu,
                &bands_gpu,
                size,
                0.5,
            )?;
            let Picture::Held(h) = held_out;
            exr_frame = Some(picture(
                h,
                size,
                None,
                (Depth::Float, vidcut_project::model::TimelineSpace::Sdr),
            )?);
        }
    }

    let held_f = exr_frame.ok_or_else(|| Error::Invalid("missing EMA float frame".into()))?;
    let exr_bands = round_trip_exr(&held_f, size, &LEVELS, "float-retime-check")?;
    writeln!(
        report,
        "  OpenEXR round-trip (EMA-VFI) bands=[{:.4}, {:.4}, {:.4}, {:.4}]",
        exr_bands[0], exr_bands[1], exr_bands[2], exr_bands[3]
    )?;

    let small_size = (64_u32, 64_u32);
    let small_bands = float_frame_from(small_size, |_, y| LEVELS[(y as usize / 16).min(3)]);
    let chunk = (0..vidcut_ai::upscale::nanovsr::FRAMES)
        .map(|_| {
            rgb_picture(
                &mut drawn,
                &small_bands,
                &key_path,
                small_size,
                (0, (Depth::Float, vidcut_project::model::TimelineSpace::Sdr)),
            )
        })
        .collect::<Result<Vec<_>>>()?;
    if !is_float(&chunk[0]) {
        return Err(Error::Invalid(
            "float upscale check expected RGBAF32LE held pictures".into(),
        ));
    }
    for (u, short_label, exr_name) in [
        (Upscaler::AiFast, "AI Fast (NanoVSR)", "float-nanovsr-check"),
        (
            Upscaler::AiSlow,
            "AI Slow (FlashVSR+)",
            "float-flashvsr-check",
        ),
    ] {
        vidcut_ai::upscale::get_ready(dir, u, false)?;
        let scale_model = u.model_name();
        let upscaled_out = upscaled_pictures_at(u, small_size, size, &chunk)?;
        let Picture::Held(first_held) = &upscaled_out[0];
        let first_held = first_held.clone();
        let mut first_px = None;
        for (idx, pic) in upscaled_out.into_iter().enumerate() {
            let px = read_floats(pic, size)?;
            check_finite(&px, &format!("{scale_model} frame {idx}"))?;
            if idx == 0 {
                first_px = Some(px);
            }
        }
        let scale_px =
            first_px.ok_or_else(|| Error::Invalid(format!("missing {scale_model} frame 0")))?;
        let (u_min, u_max) = check_finite(&scale_px, scale_model)?;
        let mut scale_bands = [0.0_f32; 4];
        for b in 0..4 {
            scale_bands[b] = region_stats(
                &scale_px,
                size,
                16..240,
                (b as u32 * 64 + 16)..(b as u32 * 64 + 48),
            )
            .1;
            if (scale_bands[b] - LEVELS[b]).abs() > 1e-2 {
                return Err(Error::Invalid(format!(
                    "{scale_model} static band {} mean {:.4} drifted from {:.4}",
                    LEVELS[b], scale_bands[b], LEVELS[b]
                )));
            }
        }
        writeln!(
            report,
            "  {:<19} static 64->256 min={:.4} max={:.4} bands=[{:.4}, {:.4}, {:.4}, {:.4}]",
            short_label,
            u_min,
            u_max,
            scale_bands[0],
            scale_bands[1],
            scale_bands[2],
            scale_bands[3]
        )?;
        let exr_scale_f = picture(
            first_held,
            size,
            None,
            (Depth::Float, vidcut_project::model::TimelineSpace::Sdr),
        )?;
        let exr_scale_bands = round_trip_exr(&exr_scale_f, size, &LEVELS, exr_name)?;
        writeln!(
            report,
            "  OpenEXR round-trip ({short_label}) bands=[{:.4}, {:.4}, {:.4}, {:.4}]",
            exr_scale_bands[0], exr_scale_bands[1], exr_scale_bands[2], exr_scale_bands[3]
        )?;
    }

    check_float_clips(report, dir)
}

type FloatPair<'a> = (&'a [[f32; 4]], &'a [[f32; 3]]);

struct LinearEval {
    total_rmse: f64,
    hi1_rmse: f64,
    n_hi1: usize,
    de_per: Vec<f64>,
}

fn score_linear_hdr(
    report: &mut dyn Write,
    name: &str,
    label: &str,
    (w, h): (u32, u32),
    pairs: &[FloatPair<'_>],
    to_bt709: bool,
    gamut_709_to_2020: [[f64; 3]; 3],
) -> Result<LinearEval> {
    let mul3 = |m: [[f64; 3]; 3], c: [f64; 3]| -> [f64; 3] {
        [
            m[0][0] * c[0] + m[0][1] * c[1] + m[0][2] * c[2],
            m[1][0] * c[0] + m[1][1] * c[1] + m[1][2] * c[2],
            m[2][0] * c[0] + m[2][1] * c[1] + m[2][2] * c[2],
        ]
    };
    let n_pix = (w * h) as usize;
    let stride = w as usize;
    let mut de_per = Vec::with_capacity(pairs.len());
    let (mut de_sum, mut sq_all, mut sq_hi1, mut sq_hi4, mut sq_neg, mut sq_seam) =
        (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    let (mut n_all, mut n_hi1, mut n_hi4, mut n_neg, mut n_seam) = (0usize, 0, 0, 0, 0);
    for &(rgba, gt) in pairs {
        let mut f_de = 0.0_f64;
        for y in 0..h as usize {
            for x in 0..stride {
                let idx = y * stride + x;
                let a = [rgba[idx][0], rgba[idx][1], rgba[idx][2]];
                let b = gt[idx];
                let na = a.map(|v| f64::from(v.max(0.0)) * vidcut_media::color::REFERENCE_WHITE);
                let nb = b.map(|v| f64::from(v.max(0.0)) * vidcut_media::color::REFERENCE_WHITE);
                let (na, nb) = if !to_bt709 {
                    (na, nb)
                } else {
                    (mul3(gamut_709_to_2020, na), mul3(gamut_709_to_2020, nb))
                };
                f_de += apart(na, nb);
                for c in 0..3 {
                    let d = f64::from(a[c]) - f64::from(b[c]);
                    let d2 = d * d;
                    sq_all += d2;
                    n_all += 1;
                    if b[c] > 1.0 {
                        sq_hi1 += d2;
                        n_hi1 += 1;
                    }
                    if b[c] > 4.0 {
                        sq_hi4 += d2;
                        n_hi4 += 1;
                    }
                    if b[c] < 0.0 {
                        sq_neg += d2;
                        n_neg += 1;
                    }
                }
                let gt_in = b.iter().all(|&v| (0.0..=1.0).contains(&v));
                for (dx, dy) in [(1usize, 0usize), (0usize, 1usize)] {
                    if x + dx < stride && y + dy < h as usize {
                        let qidx = (y + dy) * stride + (x + dx);
                        let q_in = gt[qidx].iter().all(|&v| (0.0..=1.0).contains(&v));
                        if gt_in != q_in {
                            for c in 0..3 {
                                let gp = f64::from(rgba[qidx][c]) - f64::from(a[c]);
                                let gg = f64::from(gt[qidx][c]) - f64::from(b[c]);
                                let gd = gp - gg;
                                sq_seam += gd * gd;
                                n_seam += 1;
                            }
                        }
                    }
                }
            }
        }
        de_per.push(f_de / n_pix as f64);
        de_sum += f_de;
    }
    let rmse = |sq: f64, n: usize| (sq / n.max(1) as f64).sqrt();
    let mean_de = de_sum / (pairs.len().max(1) * n_pix) as f64;
    let total_rmse = rmse(sq_all, n_all);
    let hi1_rmse = rmse(sq_hi1, n_hi1);
    let neg_rmse = rmse(sq_neg, n_neg);
    writeln!(
        report,
        "{:<18} {:<24} {:>3} {:>6.2} {:>7.4} {:>7.4} {:>7.4} {:>7.4} {:>7.4}",
        name,
        label,
        pairs.len(),
        mean_de,
        total_rmse,
        hi1_rmse,
        rmse(sq_hi4, n_hi4),
        neg_rmse,
        rmse(sq_seam, n_seam),
    )?;
    Ok(LinearEval {
        total_rmse,
        hi1_rmse,
        n_hi1,
        de_per,
    })
}

fn check_float_clips(report: &mut dyn Write, dir: &Path) -> Result<()> {
    use vidcut_media::card::held::Depth;
    let (w, h) = (1280_u32, 720_u32);
    let size = (w, h);
    let n_pix = (w * h) as usize;
    let media = vidcut_media::testdata::root().join("media");
    let gamut_709_to_2020 = vidcut_media::color::to_bt2020(vidcut_media::color::Colors {
        matrix: vidcut_media::color::Matrix::Bt709,
        full_range: true,
        hdr: None,
        wide_gamut: false,
        primaries: vidcut_media::color::Primaries::Bt709,
        gamma26: false,
    });
    let mul3 = |m: [[f64; 3]; 3], c: [f64; 3]| -> [f64; 3] {
        [
            m[0][0] * c[0] + m[0][1] * c[1] + m[0][2] * c[2],
            m[1][0] * c[0] + m[1][1] * c[1] + m[1][2] * c[2],
            m[2][0] * c[0] + m[2][1] * c[1] + m[2][2] * c[2],
        ]
    };
    let to_float_frame = |pixels: &[[f32; 3]]| -> frame::Video {
        let mut f = frame::Video::new(vidcut_media::ffmpeg::format::Pixel::GBRPF32LE, w, h);
        vidcut_media::card::held::tag(&mut f, vidcut_project::model::TimelineSpace::Sdr);
        for (plane, src_ch) in [(0usize, 1usize), (1, 2), (2, 0)] {
            let stride = f.stride(plane);
            let data = f.data_mut(plane);
            for y in 0..h as usize {
                let row = &mut data[y * stride..y * stride + w as usize * 4];
                for (x, dst) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    *dst = pixels[y * w as usize + x][src_ch].to_le_bytes();
                }
            }
        }
        f
    };
    let specs = [
        (
            "hdr10plus-bt2020",
            media.join("hdr10plus-croatia-av1").join("B_1.mp4"),
            16.0,
            Hdr::Pq,
            false,
        ),
        (
            "hdr10plus-bt709",
            media.join("hdr10plus-croatia-av1").join("B_1.mp4"),
            16.0,
            Hdr::Pq,
            true,
        ),
        (
            "hlg-croatia-bt2020",
            media.join("hlg-croatia-av1").join("D_3.mp4"),
            16.0,
            Hdr::Hlg,
            false,
        ),
        (
            "dv84-hlg-bt2020",
            media
                .join("dolby-vision-84-hevc")
                .join("Test Jellyfin 1080p DV P8.4.mp4"),
            8.0,
            Hdr::Hlg,
            false,
        ),
    ];

    writeln!(report)?;
    writeln!(
        report,
        "linear-HDR manifest clips (1280x720, Retime mid-frames & Upscale 320x180->1280x720, scene white = 1.0):"
    )?;
    writeln!(
        report,
        "{:<18} {:<24} {:>3} {:>6} {:>7} {:>7} {:>7} {:>7} {:>7}",
        "clip", "model", "n", "dE", "rmse", "hi>1", "hi>4", "neg", "seam"
    )?;

    let mut tested = 0usize;
    vidcut_ai::upscale::get_ready(dir, Upscaler::AiFast, false)?;
    vidcut_ai::upscale::get_ready(dir, Upscaler::AiSlow, false)?;
    for (name, path, start, coding, to_bt709) in specs {
        if !path.exists() {
            writeln!(report, "  {name:<18} skipped (missing {})", path.display())?;
            continue;
        }
        tested += 1;
        let count = 26_usize;
        let clip = Clip {
            name: name.into(),
            path: path.clone(),
            start,
        };
        let raw = decoded(&clip, count)?;
        let mut drawn = None;
        let rgbs = draw_all(
            &mut drawn,
            &raw,
            &path,
            size,
            (
                0,
                (
                    Depth::Sixteen,
                    vidcut_project::model::TimelineSpace::from_hdr(Some(coding)),
                ),
            ),
        )?;
        let gamut_pq_to_709 = vidcut_media::color::output_gamut(
            vidcut_project::model::TimelineSpace::from_hdr(Some(coding)),
            vidcut_project::model::TimelineSpace::Sdr,
        );
        let mut seq = Vec::with_capacity(count);
        for f in &rgbs {
            let b = vidcut_media::card::held::rgb(f)?;
            let mut pix = Vec::with_capacity(n_pix);
            for p in 0..n_pix {
                let c = sample(&b, p);
                let mut lin =
                    nits(c, Some(coding)).map(|v| v / vidcut_media::color::REFERENCE_WHITE);
                if to_bt709 {
                    lin = mul3(gamut_pq_to_709, lin);
                }
                pix.push([lin[0] as f32, lin[1] as f32, lin[2] as f32]);
            }
            seq.push(pix);
        }
        let upload = |clamp01: bool| -> Result<Vec<frame::Video>> {
            let mut d = None;
            let key_path = PathBuf::from(if clamp01 { "hdr-clamp" } else { "hdr-float" });
            seq.iter()
                .map(|px| {
                    let src: Vec<[f32; 3]> = if clamp01 {
                        px.iter().map(|p| p.map(|v| v.clamp(0.0, 1.0))).collect()
                    } else {
                        px.clone()
                    };
                    let f = to_float_frame(&src);
                    rgb_picture(
                        &mut d,
                        &f,
                        &key_path,
                        size,
                        (0, (Depth::Float, vidcut_project::model::TimelineSpace::Sdr)),
                    )
                })
                .collect()
        };
        let gpu_full = upload(false)?;
        let gpu_clamp = upload(true)?;
        let pairs: Vec<usize> = (0..count - 2).step_by(2).collect();

        let mut eval_retime = |label: &str,
                               inputs: &[frame::Video],
                               r: Retime,
                               indices: &[usize]|
         -> Result<LinearEval> {
            let mut outs = Vec::with_capacity(indices.len());
            for &k in indices {
                let key = (
                    PathBuf::from(format!("{name}-{label}")),
                    k as u64,
                    k as i64,
                    k as i64 + 2,
                );
                let out = vidcut_ai::interpolate::between(
                    r,
                    &key,
                    &inputs[k],
                    &inputs[k + 2],
                    size,
                    0.5,
                )?;
                let rgba = read_floats(out, size)?;
                check_finite(&rgba, &format!("{name} {label} frame {}", k + 1))?;
                outs.push(rgba);
            }
            let scored: Vec<FloatPair<'_>> = outs
                .iter()
                .zip(indices)
                .map(|(rgba, &k)| (rgba.as_slice(), seq[k + 1].as_slice()))
                .collect();
            score_linear_hdr(
                report,
                name,
                label,
                size,
                &scored,
                to_bt709,
                gamut_709_to_2020,
            )
        };

        let fb = eval_retime("Frame Blend", &gpu_full, Retime::FrameBlend, &pairs)?;
        let kept: Vec<usize> = pairs
            .into_iter()
            .zip(fb.de_per)
            .filter_map(|(k, de)| (de < CUT).then_some(k))
            .collect();
        if kept.is_empty() {
            return Err(Error::Invalid(format!("{name}: no non-cut pairs found")));
        }
        eval_retime("Frame Blend (kept)", &gpu_full, Retime::FrameBlend, &kept)?;
        for (model_label, clamp_label, r) in [
            (
                "AI Fast (RIFE 4.25)",
                "AI Fast (clamped 0..1)",
                Retime::AiFast,
            ),
            (
                "AI Slow (EMA-VFI)",
                "AI Slow (clamped 0..1)",
                Retime::AiSlow,
            ),
        ] {
            let full_e = eval_retime(model_label, &gpu_full, r, &kept)?;
            let clamp_e = eval_retime(clamp_label, &gpu_clamp, r, &kept)?;
            if full_e.n_hi1 > 0
                && (full_e.total_rmse >= clamp_e.total_rmse || full_e.hi1_rmse >= clamp_e.hi1_rmse)
            {
                return Err(Error::Invalid(format!(
                    "{name} {model_label}: float rmse/hi>1 ({:.4}/{:.4}) did not beat clamped 0..1 ({:.4}/{:.4})",
                    full_e.total_rmse, full_e.hi1_rmse, clamp_e.total_rmse, clamp_e.hi1_rmse
                )));
            }
        }

        let small_size = (320_u32, 180_u32);
        let inner: Vec<usize> = (2..count - 2).collect();
        let sharp = vidcut_draw::screen::kernel(Some(Sharpness::Medium));
        let mut down_drawn = None;
        let small_full = draw_all(
            &mut down_drawn,
            &gpu_full,
            &PathBuf::from(format!("{name}-small-full")),
            small_size,
            (0, (Depth::Float, vidcut_project::model::TimelineSpace::Sdr)),
        )?;
        let small_clamp = draw_all(
            &mut down_drawn,
            &gpu_clamp,
            &PathBuf::from(format!("{name}-small-clamp")),
            small_size,
            (0, (Depth::Float, vidcut_project::model::TimelineSpace::Sdr)),
        )?;
        let classic_frames = draw_all(
            &mut down_drawn,
            &small_full,
            &PathBuf::from(format!("{name}-classic")),
            size,
            (
                sharp,
                (Depth::Float, vidcut_project::model::TimelineSpace::Sdr),
            ),
        )?;
        let classic_px = classic_frames
            .iter()
            .enumerate()
            .map(|(idx, f)| {
                let px = rgba_floats(&vidcut_media::card::held::rgb(f)?);
                check_finite(&px, &format!("{name} Classic frame {idx}"))?;
                Ok(px)
            })
            .collect::<Result<Vec<_>>>()?;
        let mut score_upscale = |label: &str, frames: &[Vec<[f32; 4]>]| -> Result<LinearEval> {
            let scored: Vec<FloatPair<'_>> = inner
                .iter()
                .map(|&k| (frames[k].as_slice(), seq[k].as_slice()))
                .collect();
            score_linear_hdr(
                report,
                name,
                label,
                size,
                &scored,
                to_bt709,
                gamut_709_to_2020,
            )
        };
        score_upscale("Classic (Upscale)", &classic_px)?;
        let mut run_upscaler =
            |u: Upscaler, label: &str, small: &[frame::Video]| -> Result<LinearEval> {
                let pics = upscaled_pictures_at(u, small_size, size, small)?;
                let px = pics
                    .into_iter()
                    .enumerate()
                    .map(|(idx, p)| {
                        let v = read_floats(p, size)?;
                        check_finite(&v, &format!("{name} {label} frame {idx}"))?;
                        Ok(v)
                    })
                    .collect::<Result<Vec<_>>>()?;
                score_upscale(label, &px)
            };
        for (u, full_label, clamp_label) in [
            (
                Upscaler::AiFast,
                "AI Fast (NanoVSR 5.4M)",
                "AI Fast (NanoVSR 0..1)",
            ),
            (
                Upscaler::AiSlow,
                "AI Slow (FlashVSR+)",
                "AI Slow (FlashVSR 0..1)",
            ),
        ] {
            let scale_full = run_upscaler(u, full_label, &small_full)?;
            let scale_clamp = run_upscaler(u, clamp_label, &small_clamp)?;
            if scale_full.n_hi1 > 0
                && (scale_full.total_rmse >= scale_clamp.total_rmse
                    || scale_full.hi1_rmse >= scale_clamp.hi1_rmse)
            {
                return Err(Error::Invalid(format!(
                    "{name} {full_label}: float rmse/hi>1 ({:.4}/{:.4}) did not beat clamped 0..1 ({:.4}/{:.4})",
                    scale_full.total_rmse,
                    scale_full.hi1_rmse,
                    scale_clamp.total_rmse,
                    scale_clamp.hi1_rmse
                )));
            }
        }
    }
    if tested == 0 {
        return Err(Error::Invalid(
            "no linear-HDR manifest clips found; run scripts/fetch-test-media.sh".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{apart, nits, pq_nits, score};
    use vidcut_project::model::Hdr;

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
