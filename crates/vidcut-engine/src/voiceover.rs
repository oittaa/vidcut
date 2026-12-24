use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use vidcut_base::{Error, Result};
use vidcut_edit::editor::{RecordedVoiceover, VoiceoverTake};
use vidcut_export::sound_file::SoundFile;
use vidcut_play::player::{Block, FromInput, Input, PlayClock};

use crate::env::av_error;
use crate::live::helpers::cancelled;

const POLL: Duration = Duration::from_millis(10);
const SILENT: Duration = Duration::from_secs(5);
const TAIL: Duration = Duration::from_millis(500);

pub(crate) enum Start {
    At(Instant),
    Played(PlayClock),
}

#[derive(Default)]
struct State {
    start: Option<Start>,
    stop: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct Control(Mutex<State>);

impl Control {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn start(&self, start: Start) {
        self.state().start = Some(start);
    }

    pub(crate) fn stop(&self) {
        self.state().stop.get_or_insert_with(Instant::now);
    }

    fn began(&self) -> Option<Instant> {
        match self.state().start.as_ref()? {
            Start::At(at) => Some(*at),
            Start::Played(clock) => clock.began(),
        }
    }

    fn stopped(&self) -> Option<Instant> {
        let mut state = self.state();
        if state.stop.is_none()
            && let Some(Start::Played(clock)) = &state.start
            && clock.left()
        {
            state.stop = Some(Instant::now());
        }
        state.stop
    }
}

struct Take {
    file: SoundFile,
    rate: f64,
    channels: usize,
    began: Instant,
    next: Option<Instant>,
}

impl Take {
    fn frames(&self, from: Instant, to: Instant) -> usize {
        let secs = to.saturating_duration_since(from).as_secs_f64();
        (secs * self.rate).round() as usize
    }

    fn write(&mut self, samples: &[f32], end: Option<usize>) -> Result<()> {
        let left = end.map_or(usize::MAX, |end| {
            end.saturating_sub(self.file.frames() as usize) * self.channels
        });
        let written = self.file.write(&samples[..samples.len().min(left)]);
        written.map_err(|e| {
            Error::media(format!(
                "writing {}: {e}; what was recorded until now is in it",
                self.file.path().display()
            ))
        })
    }

    fn add(&mut self, block: &Block, skipped: bool, end: Option<usize>) -> Result<()> {
        let frames = block.samples.len() / self.channels;
        let (missing, from) = match self.next {
            None => (
                self.frames(self.began, block.at),
                self.frames(block.at, self.began).min(frames),
            ),
            Some(next) if skipped => (self.frames(next, block.at), 0),
            Some(_) => (0, 0),
        };
        if from < frames {
            self.next = Some(block.at + Duration::from_secs_f64(frames as f64 / self.rate));
        }
        self.write(&vec![0.0; missing * self.channels], end)?;
        self.write(&block.samples[from * self.channels..], end)
    }
}

pub(crate) fn record(
    asked: &VoiceoverTake,
    control: Option<&Control>,
    listens: &dyn Fn(Instant),
) -> Result<RecordedVoiceover> {
    let Some(control) = control else {
        return Err(Error::conflict("a voice-over is already being recorded"));
    };
    let input = Input::open(asked.device.clone(), asked.stereo).map_err(av_error)?;
    let rate = f64::from(input.rate);
    let opened = Instant::now();
    let mut listening = false;
    let mut skipped = false;
    let mut waiting: Vec<(Block, bool)> = Vec::new();
    let mut take: Option<Take> = None;
    let mut lost = None;
    loop {
        let stop = control.stopped();
        if stop.is_none() && vidcut_media::cancel::cancelled() {
            if let Some(t) = take {
                t.file.discard().map_err(av_error)?;
            }
            return Err(cancelled());
        }
        match input.heard.recv_timeout(POLL) {
            Ok(FromInput::Block(block)) => {
                if !std::mem::replace(&mut listening, true) {
                    listens(block.at);
                }
                waiting.push((block, std::mem::take(&mut skipped)));
            }
            Ok(FromInput::Skipped) => skipped = true,
            Ok(FromInput::Lost(why)) => lost = Some(why),
            Err(RecvTimeoutError::Disconnected) => lost = Some("it closed".into()),
            Err(RecvTimeoutError::Timeout) => {}
        }
        if !listening && opened.elapsed() > SILENT {
            return Err(Error::media("the audio input gave nothing within 5 s"));
        }
        if take.is_none()
            && let Some(began) = control.began()
        {
            let file = SoundFile::create(&asked.folder, &asked.name, input.rate, input.channels);
            take = Some(Take {
                file: file.map_err(av_error)?,
                rate,
                channels: usize::from(input.channels),
                began,
                next: None,
            });
        }
        let Some(t) = &mut take else {
            if let Some(why) = lost {
                return Err(Error::media(format!("the audio input was lost: {why}")));
            }
            if stop.is_some() {
                return Err(Error::invalid("stopped before the recording started"));
            }
            continue;
        };
        let end = [
            asked.secs.map(|s| (s * rate).round() as usize),
            stop.map(|at| t.frames(t.began, at)),
        ]
        .into_iter()
        .flatten()
        .min();
        for (block, skipped) in waiting.drain(..) {
            t.add(&block, skipped, end)?;
        }
        let full = end.is_some_and(|end| t.file.frames() as usize >= end);
        if full || lost.is_some() || stop.is_some_and(|at| at.elapsed() > TAIL) {
            break;
        }
    }
    let file = take.expect("recorded").file;
    if file.frames() == 0 {
        file.discard().map_err(av_error)?;
        return Err(Error::invalid("nothing was recorded"));
    }
    Ok(RecordedVoiceover {
        sheet: asked.sheet,
        path: file.finish().map_err(av_error)?,
        warnings: lost
            .map(|why| format!("the audio input was lost, and the recording ends there: {why}"))
            .into_iter()
            .collect(),
    })
}
