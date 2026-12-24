use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use vidcut_project::playback::SoundDevice;

use vidcut_media::error::{Error, Result};

const OPENS_WITHIN: Duration = Duration::from_secs(5);

pub struct Block {
    pub at: Instant,
    pub samples: Vec<f32>,
}

pub enum Heard {
    Block(Block),
    Skipped,
    Lost(String),
}

pub struct Input {
    pub rate: u32,
    pub channels: u16,
    pub heard: mpsc::Receiver<Heard>,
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
        let (tx, heard) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("vidcut-audio-in".into())
            .spawn(move || match open_stream(device.as_deref(), stereo, tx) {
                Ok((stream, rate, channels)) => {
                    if ready.send(Ok((rate, channels))).is_ok() {
                        let _ = stopped.recv();
                    }
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready.send(Err(e));
                }
            })
            .map_err(Error::Io)?;
        let (rate, channels) = opened
            .recv_timeout(OPENS_WITHIN)
            .map_err(|_| Error::Invalid("the audio input didn't open within 5 s".into()))??;
        Ok(Self {
            rate,
            channels,
            heard,
            stop: Some(stop),
            thread: Some(thread),
        })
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

fn open_stream(
    device: Option<&str>,
    stereo: bool,
    heard: mpsc::Sender<Heard>,
) -> Result<(cpal::Stream, u32, u16)> {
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
    let kept = if stereo { config.channels.min(2) } else { 1 };
    let stream = match found.sample_format() {
        F::I8 => build::<i8>(&device, config, kept, heard),
        F::I16 => build::<i16>(&device, config, kept, heard),
        F::I24 => build::<cpal::I24>(&device, config, kept, heard),
        F::I32 => build::<i32>(&device, config, kept, heard),
        F::U8 => build::<u8>(&device, config, kept, heard),
        F::U16 => build::<u16>(&device, config, kept, heard),
        F::U24 => build::<cpal::U24>(&device, config, kept, heard),
        F::U32 => build::<u32>(&device, config, kept, heard),
        F::F32 => build::<f32>(&device, config, kept, heard),
        F::F64 => build::<f64>(&device, config, kept, heard),
        other => {
            return Err(Error::Invalid(format!(
                "the audio input gives {other} samples, which vidcut doesn't read"
            )));
        }
    }
    .map_err(refused)?;
    stream.play().map_err(refused)?;
    Ok((stream, config.sample_rate, kept))
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    kept: u16,
    heard: mpsc::Sender<Heard>,
) -> std::result::Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    use cpal::traits::DeviceTrait;
    let errors = heard.clone();
    device.build_input_stream::<T, _, _>(
        config,
        move |data, info| {
            let t = info.timestamp();
            let at = Instant::now() - t.callback.duration_since(t.capture);
            let samples = data
                .chunks_exact(usize::from(config.channels))
                .flat_map(|frame| &frame[..usize::from(kept)])
                .map(|s| s.to_sample::<f32>())
                .collect();
            let _ = heard.send(Heard::Block(Block { at, samples }));
        },
        move |e| {
            use cpal::ErrorKind as K;
            let _ = match e.kind() {
                K::Xrun => errors.send(Heard::Skipped),
                K::DeviceChanged | K::RealtimeDenied => Ok(()),
                _ => errors.send(Heard::Lost(e.to_string())),
            };
        },
        None,
    )
}
