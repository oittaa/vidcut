use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use vidcut_media::error::{Error, Result};

const HEADER: u64 = 94;
const LENGTHS: usize = 28;
const SAMPLE: u64 = 4;

pub struct SoundFile {
    file: BufWriter<File>,
    path: PathBuf,
    rate: u32,
    channels: u16,
    samples: u64,
}

impl SoundFile {
    pub fn create(folder: &Path, name: &str, rate: u32, channels: u16) -> Result<Self> {
        let failed = |path: &Path, e: std::io::Error| {
            Error::Invalid(format!("writing {}: {e}", path.display()))
        };
        std::fs::create_dir_all(folder).map_err(|e| failed(folder, e))?;
        let mut number = 1;
        let (file, path) = loop {
            let path = folder.join(match number {
                1 => format!("{name}.wav"),
                n => format!("{name} {n}.wav"),
            });
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => break (file, path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
                Err(e) => return Err(failed(&path, e)),
            }
        };
        let mut made = Self {
            file: BufWriter::new(file),
            path,
            rate,
            channels,
            samples: 0,
        };
        match made.header() {
            Ok(()) => Ok(made),
            Err(e) => {
                let e = failed(&made.path, e);
                let _ = made.discard();
                Err(e)
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn frames(&self) -> u64 {
        self.samples / u64::from(self.channels)
    }

    pub fn write(&mut self, samples: &[f32]) -> Result<()> {
        for s in samples {
            self.file.write_all(&s.to_le_bytes()).map_err(Error::Io)?;
        }
        self.samples += samples.len() as u64;
        Ok(())
    }

    pub fn finish(&mut self) -> Result<()> {
        self.header().map_err(Error::Io)?;
        self.file.get_ref().sync_all().map_err(Error::Io)
    }

    pub fn rescue(self) -> Result<u64> {
        let (mut file, _) = self.file.into_parts();
        let frame = u64::from(self.channels) * SAMPLE;
        let written = file.metadata().map_err(Error::Io)?.len();
        let frames = written.saturating_sub(HEADER) / frame;
        file.set_len(HEADER + frames * frame).map_err(Error::Io)?;
        let header = header(self.rate, self.channels, frames);
        file.seek(SeekFrom::Start(0)).map_err(Error::Io)?;
        file.write_all(&header).map_err(Error::Io)?;
        file.sync_all().map_err(Error::Io)?;
        Ok(frames)
    }

    pub fn discard(self) -> Result<()> {
        let Self { file, path, .. } = self;
        drop(file.into_parts());
        std::fs::remove_file(path).map_err(Error::Io)
    }

    fn header(&mut self) -> std::io::Result<()> {
        let header = header(self.rate, self.channels, self.frames());
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header)?;
        self.file.flush()
    }
}

fn header(rate: u32, channels: u16, frames: u64) -> Vec<u8> {
    let frame = channels * SAMPLE as u16;
    let data = frames * u64::from(frame);
    let riff = HEADER - 8 + data;
    let large = u32::try_from(riff).is_err();
    let short = |n: u64| if large { u32::MAX } else { n as u32 };
    let mut h = Vec::with_capacity(HEADER as usize);
    h.extend_from_slice(if large { b"RF64" } else { b"RIFF" });
    h.extend_from_slice(&short(riff).to_le_bytes());
    h.extend_from_slice(b"WAVE");
    h.extend_from_slice(if large { b"ds64" } else { b"JUNK" });
    h.extend_from_slice(&(LENGTHS as u32).to_le_bytes());
    if large {
        for n in [riff, data, frames] {
            h.extend_from_slice(&n.to_le_bytes());
        }
        h.extend_from_slice(&[0; 4]);
    } else {
        h.extend_from_slice(&[0; LENGTHS]);
    }
    h.extend_from_slice(b"fmt ");
    h.extend_from_slice(&18u32.to_le_bytes());
    h.extend_from_slice(&3u16.to_le_bytes());
    h.extend_from_slice(&channels.to_le_bytes());
    h.extend_from_slice(&rate.to_le_bytes());
    h.extend_from_slice(&(rate * u32::from(frame)).to_le_bytes());
    h.extend_from_slice(&frame.to_le_bytes());
    h.extend_from_slice(&32u16.to_le_bytes());
    h.extend_from_slice(&0u16.to_le_bytes());
    h.extend_from_slice(b"fact");
    h.extend_from_slice(&4u32.to_le_bytes());
    h.extend_from_slice(&short(frames).to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&short(data).to_le_bytes());
    h
}
