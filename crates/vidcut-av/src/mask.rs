pub(crate) mod kernels;
mod net;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use vidcut_core::catalog::{self, File};

use crate::error::{Error, Result};
use crate::models::{self, Fetch, Need};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Tiny,
    Large,
}

struct Config {
    embed: u32,
    heads: u32,
    stages: [u32; 4],
    global: &'static [u32],
    windows: [u32; 4],
    bkg: u32,
}

impl Size {
    fn config(self) -> Config {
        match self {
            Self::Tiny => Config {
                embed: 96,
                heads: 1,
                stages: [1, 2, 7, 2],
                global: &[5, 7, 9],
                windows: [8, 4, 14, 7],
                bkg: 7,
            },
            Self::Large => Config {
                embed: 144,
                heads: 2,
                stages: [2, 6, 36, 4],
                global: &[23, 33, 43],
                windows: [8, 4, 16, 8],
                bkg: 7,
            },
        }
    }

    fn model(self) -> &'static catalog::Model {
        match self {
            Self::Tiny => &catalog::SAM21_TINY,
            Self::Large => &catalog::SAM21_LARGE,
        }
    }

    fn file(self) -> &'static File {
        &self.model().files[0]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Click {
    pub at: [f64; 2],
    pub positive: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub logits: Vec<f32>,
    pub object: f32,
}

pub fn needed(dir: &Path, size: Size) -> Vec<Need> {
    let f = size.file();
    match models::present(dir, f) {
        true => Vec::new(),
        false => vec![Need {
            title: f.title.into(),
            bytes: Some(f.bytes),
            system: false,
        }],
    }
}

pub fn get_ready(dir: &Path, size: Size, download: bool) -> Result<()> {
    let missing = needed(dir, size);
    if missing.is_empty() {
        return Ok(());
    }
    if !download {
        return Err(Error::Missing(format!(
            "{} isn't on this computer yet: pass download (--download) to download it into {}, \
             checked against its SHA-256",
            models::listed(&missing),
            dir.display()
        )));
    }
    models::network();
    models::fetch(&Fetch::of(size.file()), dir)?;
    Ok(())
}

type Held = (Size, net::Net);

static NET: Mutex<Option<Held>> = Mutex::new(None);

fn picture_checked((w, h, pixels): (u32, u32, &[[f32; 3]])) -> Result<()> {
    match w == 0 || h == 0 || pixels.len() != w as usize * h as usize {
        true => Err(Error::Invalid(format!(
            "a subject mask needs {w}x{h} pixels, not {}",
            pixels.len()
        ))),
        false => Ok(()),
    }
}

pub fn gpu_checked(acceleration: bool) -> Result<()> {
    if !acceleration {
        return Err(Error::Invalid(
            "the Magic Mask needs a GPU: turn on gpu.acceleration".into(),
        ));
    }
    let on = crate::screen::offscreen()
        .map_err(|e| Error::Invalid(format!("the Magic Mask needs a GPU: {e}")))?;
    match on.adapter.device_type {
        wgpu::DeviceType::Cpu => Err(Error::Invalid(format!(
            "the Magic Mask needs a GPU: {} runs on the CPU",
            on.adapter.name
        ))),
        _ => Ok(()),
    }
}

fn loaded(dir: &Path, size: Size) -> Result<MutexGuard<'static, Option<Held>>> {
    get_ready(dir, size, false)?;
    let mut held = NET.lock().unwrap_or_else(PoisonError::into_inner);
    if held.as_ref().is_none_or(|(s, _)| *s != size) {
        *held = None;
        let path = dir.join(size.file().name);
        let net = net::Net::load(&path, size.model().title, &size.config())?;
        *held = Some((size, net));
    }
    Ok(held)
}

fn net_of(held: &Option<Held>) -> Result<&net::Net> {
    held.as_ref()
        .map(|(_, n)| n)
        .ok_or_else(|| Error::Invalid("no subject mask model".into()))
}

pub fn find(
    dir: &Path,
    size: Size,
    picture: (u32, u32, &[[f32; 3]]),
    subjects: &[Vec<Click>],
) -> Result<Vec<Found>> {
    picture_checked(picture)?;
    let mut held = loaded(dir, size)?;
    let found: Result<Vec<Found>> = (|| {
        let net = net_of(&held)?;
        net.encode((picture.0, picture.1), picture.2)?;
        if let Some(dir) = dumped()? {
            net.dump(&dir, None)?;
        }
        subjects.iter().map(|c| net.decode(c)).collect()
    })();
    if found.is_err() {
        *held = None;
    }
    found
}

pub struct Track {
    held: MutexGuard<'static, Option<Held>>,
    work: net::Work,
    banks: Vec<net::Bank>,
    frames: usize,
    step: usize,
}

impl Track {
    pub fn start(
        dir: &Path,
        size: Size,
        picture: (u32, u32, &[[f32; 3]]),
        subjects: &[Vec<Click>],
        frames: usize,
    ) -> Result<(Self, Vec<Found>)> {
        picture_checked(picture)?;
        Self::start_with(dir, size, subjects, frames, |net| {
            net.encode((picture.0, picture.1), picture.2)
        })
    }

    fn start_frame(
        dir: &Path,
        size: Size,
        frame: &Frame,
        subjects: &[Vec<Click>],
        frames: usize,
    ) -> Result<(Self, Vec<Found>)> {
        Self::start_with(dir, size, subjects, frames, |net| frame.encode_on(net))
    }

    fn start_with(
        dir: &Path,
        size: Size,
        subjects: &[Vec<Click>],
        frames: usize,
        encode: impl FnOnce(&net::Net) -> Result<()>,
    ) -> Result<(Self, Vec<Found>)> {
        let held = loaded(dir, size)?;
        let net = net_of(&held)?;
        let work = net.work();
        let banks = subjects.iter().map(|_| net.bank()).collect();
        let mut track = Self {
            held,
            work,
            banks,
            frames,
            step: 0,
        };
        let found = track.run(|net, work, banks, step| {
            encode(net)?;
            if let Some(dir) = dumped()? {
                net.dump(&dir, Some(step))?;
            }
            (banks.iter_mut().zip(subjects))
                .map(|(bank, clicks)| net.first(work, bank, clicks))
                .collect()
        })?;
        Ok((track, found))
    }

    pub fn next(&mut self, picture: (u32, u32, &[[f32; 3]])) -> Result<Vec<Found>> {
        picture_checked(picture)?;
        self.next_with(|net| net.encode((picture.0, picture.1), picture.2), &[])
    }

    fn next_frame(&mut self, frame: &Frame, clicks: &[Option<&[Click]>]) -> Result<Vec<Found>> {
        self.next_with(|net| frame.encode_on(net), clicks)
    }

    fn next_with(
        &mut self,
        encode: impl FnOnce(&net::Net) -> Result<()>,
        clicks: &[Option<&[Click]>],
    ) -> Result<Vec<Found>> {
        crate::cancel::stop()?;
        let frames = self.frames;
        self.run(|net, work, banks, step| {
            encode(net)?;
            if let Some(dir) = dumped()? {
                net.dump(&dir, Some(step))?;
            }
            (banks.iter_mut().enumerate())
                .map(|(k, bank)| match clicks.get(k).copied().flatten() {
                    Some(clicks) => {
                        *bank = net.bank();
                        net.first(work, bank, clicks)
                    }
                    None => net.next(work, bank, frames),
                })
                .collect()
        })
    }

    fn run(
        &mut self,
        step: impl FnOnce(&net::Net, &net::Work, &mut [net::Bank], usize) -> Result<Vec<Found>>,
    ) -> Result<Vec<Found>> {
        let at = self.step;
        let found = net_of(&self.held).and_then(|net| step(net, &self.work, &mut self.banks, at));
        match found.is_err() {
            true => *self.held = None,
            false => self.step += 1,
        }
        found
    }
}

impl Drop for Track {
    fn drop(&mut self) {
        if let Some((_, net)) = self.held.as_ref() {
            net.clear_groups();
        }
    }
}

const PART_BYTES: usize = 256 << 20;

type Picture = (u32, u32, Vec<[f32; 3]>);

fn ended(frame: i64) -> Error {
    Error::Invalid(format!(
        "the picture of the Magic Mask track ends before frame {frame}"
    ))
}

enum Frame {
    Held(u32, u32, crate::screen::held::Held),
    Cpu(u32, u32, Vec<[f32; 3]>),
}

impl Frame {
    fn byte_size(&self) -> usize {
        match self {
            Self::Held(w, h, _) => *w as usize * *h as usize * crate::screen::held::RGBAF32,
            Self::Cpu(w, h, _) => *w as usize * *h as usize * 12,
        }
    }

    fn encode_on(&self, net: &net::Net) -> Result<()> {
        match self {
            Self::Held(w, h, held) if held.gpu_id() == net.gpu_id() => {
                net.encode_held((*w, *h), held.buffer())
            }
            Self::Held(w, h, held) => {
                let pixels = held_to_pixels(*w, *h, held)?;
                net.encode((*w, *h), &pixels)
            }
            Self::Cpu(w, h, pixels) => net.encode((*w, *h), pixels),
        }
    }
}

fn rgba_triples(row: &[u8]) -> impl Iterator<Item = [f32; 3]> + '_ {
    row.as_chunks::<{ crate::screen::held::RGBAF32 }>()
        .0
        .iter()
        .map(|px| {
            let f = |i: usize| f32::from_le_bytes([px[i], px[i + 1], px[i + 2], px[i + 3]]);
            [f(0), f(4), f(8)]
        })
}

fn rgba_floats_of(frame: &crate::ffmpeg::frame::Video) -> (u32, u32, Vec<[f32; 3]>) {
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    let (stride, data) = (frame.stride(0), frame.data(0));
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let row = &data[y * stride..y * stride + w * crate::screen::held::RGBAF32];
        out.extend(rgba_triples(row));
    }
    (frame.width(), frame.height(), out)
}

fn held_to_pixels(w: u32, h: u32, held: &crate::screen::held::Held) -> Result<Vec<[f32; 3]>> {
    let raw = held.read(w as usize * h as usize * crate::screen::held::RGBAF32)?;
    Ok(rgba_triples(&raw).collect())
}

pub struct Run<'a> {
    pub plan: &'a vidcut_core::render::RenderPlan,
    pub source: &'a Path,
    pub at: i64,
    pub backward: bool,
    pub forward: bool,
    pub decoder: Option<&'a crate::hw::GpuDecoder>,
    pub clip: usize,
}

pub struct Later {
    pub frame: i64,
    pub subject: usize,
    pub clicks: Vec<Click>,
}

fn later_on(later: &[Later], frame: i64, subjects: usize) -> Vec<Option<&[Click]>> {
    (0..subjects)
        .map(|k| {
            (later.iter())
                .find(|l| l.frame == frame && l.subject == k)
                .map(|l| &l.clicks[..])
        })
        .collect()
}

pub fn track(
    dir: &Path,
    size: Size,
    run: &Run,
    (subjects, later): (&[Vec<Click>], &[Later]),
    mut each: impl FnMut(i64, Vec<Found>) -> Result<()>,
) -> Result<()> {
    let frames = run.plan.frames.max(0);
    if run.at < 0 || run.at >= frames {
        return Err(Error::Invalid(format!(
            "the Magic Mask track starts on frame {}, outside its {frames} frames",
            run.at
        )));
    }
    let first = Pictures::read_held(run.plan, (run.at, run.at + 1), run.decoder)?
        .next_held()?
        .ok_or_else(|| ended(run.at))?;
    let count = run.clip;
    let ahead = if run.forward { frames - run.at - 1 } else { 0 };
    let behind = if run.backward { run.at } else { 0 };
    let shown = crate::tracking::Shown {
        path: run.source,
        started: std::time::Instant::now(),
        all: (ahead + behind).max(1) as f64,
    };
    let mut done = 0;
    let mut each = |f: i64, found: Vec<Found>| {
        done += 1;
        shown.report(done);
        each(f, found)
    };
    let n = subjects.len();
    if run.forward && run.at + 1 < frames {
        let (mut track, _) = Track::start_frame(dir, size, &first, subjects, count)?;
        let (tx, rx) = std::sync::mpsc::sync_channel::<Result<Frame>>(1);
        let cancel = crate::cancel::current();
        let yields = crate::first::yields();
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let _guard = cancel.map(crate::cancel::Guard::set);
                if yields {
                    crate::first::as_job();
                }
                let mut pictures =
                    match Pictures::read_held(run.plan, (run.at + 1, frames), run.decoder) {
                        Ok(p) => p,
                        Err(e) => {
                            let _ = tx.send(Err(e));
                            return;
                        }
                    };
                for f in run.at + 1..frames {
                    let next = crate::cancel::stop()
                        .and_then(|()| pictures.next_held()?.ok_or_else(|| ended(f)));
                    let ok = next.is_ok();
                    if tx.send(next).is_err() || !ok {
                        break;
                    }
                }
            });
            let mut result = Ok(());
            for f in run.at + 1..frames {
                let p = match rx.recv() {
                    Ok(Ok(p)) => p,
                    Ok(Err(e)) => {
                        result = Err(e);
                        break;
                    }
                    Err(_) => {
                        result = Err(ended(f));
                        break;
                    }
                };
                let clicks = later_on(later, f, n);
                if let Err(e) = (track.next_frame(&p, &clicks)).and_then(|found| each(f, found)) {
                    result = Err(e);
                    break;
                }
            }
            drop(rx);
            let _ = reader.join();
            result
        })?;
    }
    if run.backward && run.at > 0 {
        let (mut track, _) = Track::start_frame(dir, size, &first, subjects, count)?;
        let per = first.byte_size().max(1);
        let most = (PART_BYTES / per).max(1) as i64;
        let mut end = run.at;
        while end > 0 {
            let start = (end - most).max(0);
            let mut pictures = Pictures::read_held(run.plan, (start, end), run.decoder)?;
            let mut part = Vec::new();
            for f in start..end {
                part.push(pictures.next_held()?.ok_or_else(|| ended(f))?);
            }
            for (f, p) in (start..end).rev().zip(part.iter().rev()) {
                each(f, track.next_frame(p, &later_on(later, f, n))?)?;
            }
            end = start;
        }
    }
    Ok(())
}

pub struct Pictures {
    frames: crate::export::video::VideoFrames,
}

impl Pictures {
    pub fn read(
        plan: &vidcut_core::render::RenderPlan,
        (from, to): (i64, i64),
        decoder: Option<&crate::hw::GpuDecoder>,
    ) -> Result<Self> {
        crate::cancel::stop()?;
        crate::init();
        let size = (plan.width, plan.height);
        let colors = (plan.colors, None, None, None);
        let pixel = crate::ffmpeg::format::Pixel::GBRPF32LE;
        let frames = crate::export::renderer::stream(plan.fps, size, pixel, colors, decoder)?;
        let mut frames = frames.in_frame(size);
        frames.read_pieces(&crate::tracking::pieces(plan, from, to));
        Ok(Self { frames })
    }

    pub fn next_picture(&mut self) -> Result<Option<Picture>> {
        let frame = self.frames.next_frame()?;
        Ok(frame.map(|f| crate::export::still::floats_of(&f)))
    }

    fn read_held(
        plan: &vidcut_core::render::RenderPlan,
        (from, to): (i64, i64),
        decoder: Option<&crate::hw::GpuDecoder>,
    ) -> Result<Self> {
        crate::cancel::stop()?;
        crate::init();
        let size = (plan.width, plan.height);
        let colors = (plan.colors, None, None, None);
        let pixel = crate::ffmpeg::format::Pixel::RGBAF32LE;
        let frames = crate::export::renderer::stream(plan.fps, size, pixel, colors, decoder)?
            .encode_on(Some(crate::export::video::Handoff::Held));
        let mut frames = frames.in_frame(size);
        frames.read_pieces(&crate::tracking::pieces(plan, from, to));
        Ok(Self { frames })
    }

    fn next_held(&mut self) -> Result<Option<Frame>> {
        let Some(f) = self.frames.next_frame()? else {
            return Ok(None);
        };
        if let Some(held) = crate::screen::held::of(&f) {
            return Ok(Some(Frame::Held(f.width(), f.height(), held.clone())));
        }
        let (w, h, pixels) = rgba_floats_of(&f);
        Ok(Some(Frame::Cpu(w, h, pixels)))
    }
}

fn dumped() -> Result<Option<PathBuf>> {
    let Some(dir) = std::env::var_os("VIDCUT_MASK_DUMP") else {
        return Ok(None);
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir)?;
    Ok(Some(dir))
}

fn dump_index() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
