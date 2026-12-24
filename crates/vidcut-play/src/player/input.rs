use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use vidcut_project::playback::SoundDevice;

use vidcut_media::error::{Error, Result};

use super::ring::Ring;

const OPENS_WITHIN: Duration = Duration::from_secs(5);
const HELD_SECS: usize = 5;
const HELD_BLOCKS: usize = 4096;
const PIECE: usize = 512;

pub struct Block {
    pub at: Instant,
    pub samples: Vec<f32>,
    pub skipped: bool,
}

pub enum Heard {
    Block(Block),
    Lost(String),
}

struct Stamp {
    at: Instant,
    frames: usize,
    skipped: bool,
}

struct Held {
    ring: Ring,
    blocks: AtomicUsize,
    skipped: AtomicBool,
    lost: OnceLock<String>,
}

struct Opened {
    stream: cpal::Stream,
    rate: u32,
    held: Arc<Held>,
    stamps: mpsc::Receiver<Stamp>,
}

pub struct Input {
    pub rate: u32,
    pub channels: u16,
    held: Arc<Held>,
    stamps: mpsc::Receiver<Stamp>,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

pub fn input_devices() -> Result<Vec<SoundDevice>> {
    use cpal::traits::HostTrait;
    let host = cpal::default_host();
    let devices = host
        .input_devices()
        .map_err(|e| Error::Invalid(format!("listing audio inputs: {e}")))?;
    Ok(super::output::listed(devices, host.default_input_device()))
}

impl Input {
    pub fn open(device: Option<String>, stereo: bool) -> Result<Self> {
        let (stop, stopped) = mpsc::channel::<()>();
        let (ready, opened) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("vidcut-audio-in".into())
            .spawn(move || match open_stream(device.as_deref(), stereo) {
                Ok(Opened {
                    stream,
                    rate,
                    held,
                    stamps,
                }) => {
                    if ready.send(Ok((rate, held, stamps))).is_ok() {
                        let _ = stopped.recv();
                    }
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready.send(Err(e));
                }
            })
            .map_err(Error::Io)?;
        let (rate, held, stamps) = opened
            .recv_timeout(OPENS_WITHIN)
            .map_err(|_| Error::Invalid("the audio input didn't open within 5 s".into()))??;
        Ok(Self {
            rate,
            channels: held.ring.channels() as u16,
            held,
            stamps,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    pub fn next(&self, wait: Duration) -> Option<Heard> {
        match self.stamps.recv_timeout(wait) {
            Ok(stamp) => Some(Heard::Block(self.held.take(&stamp))),
            Err(RecvTimeoutError::Timeout) => self.held.lost.get().cloned().map(Heard::Lost),
            Err(RecvTimeoutError::Disconnected) => Some(Heard::Lost(
                (self.held.lost.get()).map_or("it closed".into(), String::clone),
            )),
        }
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Held {
    fn put<T>(&self, stamps: &SyncSender<Stamp>, at: Instant, data: &[T], channels: usize)
    where
        T: cpal::Sample,
        f32: cpal::FromSample<T>,
    {
        let kept = self.ring.channels();
        let frames = data.len() / channels;
        let full = self.blocks.load(Ordering::Acquire) >= HELD_BLOCKS;
        if full || self.ring.room() < frames as u64 {
            self.skipped.store(true, Ordering::Release);
            return;
        }
        let mut piece = [0.0f32; PIECE];
        for frames in data.chunks(PIECE / kept * channels) {
            let mut filled = 0;
            for frame in frames.chunks_exact(channels) {
                for s in &frame[..kept] {
                    piece[filled] = s.to_sample::<f32>();
                    filled += 1;
                }
            }
            self.ring.push(&piece[..filled]);
        }
        self.blocks.fetch_add(1, Ordering::AcqRel);
        let _ = stamps.try_send(Stamp {
            at,
            frames,
            skipped: self.skipped.swap(false, Ordering::AcqRel),
        });
    }

    fn take(&self, stamp: &Stamp) -> Block {
        self.blocks.fetch_sub(1, Ordering::AcqRel);
        let mut samples = vec![0.0; stamp.frames * self.ring.channels()];
        self.ring.pop(&mut samples);
        Block {
            at: stamp.at,
            samples,
            skipped: stamp.skipped,
        }
    }
}

fn open_stream(device: Option<&str>, stereo: bool) -> Result<Opened> {
    use cpal::SampleFormat as F;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let device = match device {
        None => host
            .default_input_device()
            .ok_or_else(|| Error::Invalid("no audio input".into()))?,
        Some(id) => host
            .input_devices()
            .ok()
            .and_then(|mut all| all.find(|d| d.id().is_ok_and(|d| d.to_string() == id)))
            .ok_or_else(|| Error::Invalid(format!("the audio input {id} isn't connected")))?,
    };
    let refused = |e: cpal::Error| Error::Invalid(format!("the audio input won't open: {e}"));
    let found = device.default_input_config().map_err(refused)?;
    let config = found.config();
    if config.channels == 0 || config.sample_rate == 0 {
        return Err(Error::Invalid("the audio input has no channels".into()));
    }
    let kept = if stereo { config.channels.min(2) } else { 1 };
    let held = Arc::new(Held {
        ring: Ring::new(config.sample_rate as usize * HELD_SECS, kept),
        blocks: AtomicUsize::new(0),
        skipped: AtomicBool::new(false),
        lost: OnceLock::new(),
    });
    let (heard, stamps) = mpsc::sync_channel(HELD_BLOCKS);
    let stream = match found.sample_format() {
        F::I8 => build::<i8>(&device, config, held.clone(), heard),
        F::I16 => build::<i16>(&device, config, held.clone(), heard),
        F::I24 => build::<cpal::I24>(&device, config, held.clone(), heard),
        F::I32 => build::<i32>(&device, config, held.clone(), heard),
        F::U8 => build::<u8>(&device, config, held.clone(), heard),
        F::U16 => build::<u16>(&device, config, held.clone(), heard),
        F::U24 => build::<cpal::U24>(&device, config, held.clone(), heard),
        F::U32 => build::<u32>(&device, config, held.clone(), heard),
        F::F32 => build::<f32>(&device, config, held.clone(), heard),
        F::F64 => build::<f64>(&device, config, held.clone(), heard),
        other => {
            return Err(Error::Invalid(format!(
                "the audio input gives {other} samples, which vidcut doesn't read"
            )));
        }
    }
    .map_err(refused)?;
    stream.play().map_err(refused)?;
    Ok(Opened {
        stream,
        rate: config.sample_rate,
        held,
        stamps,
    })
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    held: Arc<Held>,
    stamps: SyncSender<Stamp>,
) -> std::result::Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    use cpal::traits::DeviceTrait;
    let errors = held.clone();
    device.build_input_stream::<T, _, _>(
        config,
        move |data, info| {
            let t = info.timestamp();
            let now = Instant::now();
            let at = (now.checked_sub(t.callback.duration_since(t.capture))).unwrap_or(now);
            held.put(&stamps, at, data, usize::from(config.channels));
        },
        move |e| {
            use cpal::ErrorKind as K;
            match e.kind() {
                K::Xrun => errors.skipped.store(true, Ordering::Release),
                K::DeviceChanged | K::RealtimeDenied => {}
                _ => {
                    let _ = errors.lost.set(e.to_string());
                }
            }
        },
        None,
    )
}
