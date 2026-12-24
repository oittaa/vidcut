use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use vidcut_base::{Error, Result};
use vidcut_bridge::VoiceoverPhase;
use vidcut_edit::editor::{RecordedVoiceover, VoiceoverTake};
use vidcut_export::sound_file::SoundFile;
use vidcut_play::player::{Block, FromInput, Input, PlayClock};

use crate::env::av_error;
use crate::live::helpers::cancelled;

const POLL: Duration = Duration::from_millis(10);
const SILENT: Duration = Duration::from_secs(5);
const STARTS_WITHIN: Duration = Duration::from_secs(10);
const TAIL: Duration = Duration::from_millis(500);
const SILENCE: [f32; 4096] = [0.0; 4096];

pub(crate) enum Start {
    At(Instant),
    Played(PlayClock),
}

pub(crate) enum Cue {
    Heard,
    Starts(Instant),
}

#[derive(Default)]
struct State {
    counts: Option<Instant>,
    start: Option<Start>,
    began: Option<Instant>,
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

    pub(crate) fn waits(&self) -> bool {
        let state = self.state();
        state.start.is_none() && state.stop.is_none()
    }

    pub(crate) fn phase(&self) -> VoiceoverPhase {
        if self.began().is_some() {
            return VoiceoverPhase::Records;
        }
        (self.state().counts).map_or(VoiceoverPhase::Opens, |until| VoiceoverPhase::Counts {
            until,
        })
    }

    fn began(&self) -> Option<Instant> {
        let mut state = self.state();
        if state.began.is_none() {
            state.began = match state.start.as_ref()? {
                Start::At(at) => Some(*at),
                Start::Played(clock) => clock.began(),
            };
        }
        let reached = state.stop.unwrap_or_else(Instant::now);
        state.began.filter(|at| *at <= reached)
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

    fn room(&self, end: Option<usize>) -> usize {
        end.map_or(usize::MAX, |end| {
            end.saturating_sub(self.file.frames() as usize)
        })
    }

    fn silence(&mut self, frames: usize, end: Option<usize>) -> vidcut_media::error::Result<()> {
        let mut left = frames.min(self.room(end));
        while left > 0 {
            let piece = left.min(SILENCE.len() / self.channels);
            self.file.write(&SILENCE[..piece * self.channels])?;
            left -= piece;
        }
        Ok(())
    }

    fn add(&mut self, block: &Block, end: Option<usize>) -> vidcut_media::error::Result<()> {
        let frames = block.samples.len() / self.channels;
        let (missing, from) = match self.next {
            None => (
                self.frames(self.began, block.at),
                self.frames(block.at, self.began).min(frames),
            ),
            Some(next) if block.skipped => (self.frames(next, block.at), 0),
            Some(_) => (0, 0),
        };
        if from < frames {
            self.next = Some(block.at + Duration::from_secs_f64(frames as f64 / self.rate));
        }
        self.silence(missing, end)?;
        let to = from + (frames - from).min(self.room(end));
        self.file
            .write(&block.samples[from * self.channels..to * self.channels])
    }

    fn broken(self, e: vidcut_media::error::Error) -> Error {
        let path = self.file.path().display().to_string();
        let kept = match self.file.rescue() {
            Ok(0) => "nothing was recorded until then, and the file is empty".into(),
            Ok(_) => "what was recorded until then is in it".into(),
            Err(e) => format!("the file can't be read, as its header wasn't written: {e}"),
        };
        Error::media(format!("writing {path}: {e}; {kept}"))
    }

    fn finish(mut self, asked: &VoiceoverTake, lost: Option<String>) -> Result<RecordedVoiceover> {
        if self.file.frames() == 0 {
            self.file.discard().map_err(av_error)?;
            return Err(Error::invalid("nothing was recorded"));
        }
        if let Err(e) = self.file.finish() {
            return Err(self.broken(e));
        }
        if vidcut_media::cancel::cancelled() {
            self.file.discard().map_err(av_error)?;
            return Err(cancelled());
        }
        Ok(RecordedVoiceover {
            sheet: asked.sheet,
            path: self.file.path().to_path_buf(),
            warnings: lost
                .map(|why| format!("the audio input was lost, and the recording ends there: {why}"))
                .into_iter()
                .collect(),
        })
    }
}

pub(crate) fn record(
    asked: &VoiceoverTake,
    control: Option<&Control>,
    cue: &dyn Fn(Cue),
) -> Result<RecordedVoiceover> {
    let Some(control) = control else {
        return Err(Error::conflict("a voice-over is already being recorded"));
    };
    let input = Input::open(asked.device.clone(), asked.stereo).map_err(av_error)?;
    let rate = f64::from(input.rate);
    let opened = Instant::now();
    let mut due: Option<Instant> = None;
    let mut started = false;
    let mut waiting: Vec<Block> = Vec::new();
    let mut take: Option<Take> = None;
    let mut lost = None;
    loop {
        if vidcut_media::cancel::cancelled() {
            if let Some(t) = take {
                t.file.discard().map_err(av_error)?;
            }
            return Err(cancelled());
        }
        let stop = control.stopped();
        match input.next(POLL) {
            Some(FromInput::Block(block)) => {
                let due = *due.get_or_insert_with(|| {
                    let due = block.at + asked.countdown;
                    if !asked.countdown.is_zero() {
                        control.state().counts = Some(due);
                    }
                    cue(Cue::Heard);
                    due
                });
                let frames = block.samples.len() / usize::from(input.channels);
                if block.at + Duration::from_secs_f64(frames as f64 / rate) > due {
                    waiting.push(block);
                }
            }
            Some(FromInput::Lost(why)) => lost = Some(why),
            None => {}
        }
        if let Some(due) = due.filter(|due| !started && *due <= Instant::now()) {
            started = true;
            cue(Cue::Starts(due));
        }
        if due.is_none() && opened.elapsed() > SILENT {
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
        let Some(mut t) = take.take() else {
            if let Some(why) = lost {
                return Err(Error::media(format!("the audio input was lost: {why}")));
            }
            if stop.is_some() {
                return Err(Error::invalid("stopped before the recording started"));
            }
            if due.is_some_and(|at| at.elapsed() > STARTS_WITHIN) {
                return Err(Error::media(
                    "the timeline didn't start to play within 10 s, so nothing was recorded",
                ));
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
        for block in waiting.drain(..) {
            if let Err(e) = t.add(&block, end) {
                return Err(t.broken(e));
            }
        }
        let full = end.is_some_and(|end| t.file.frames() as usize >= end);
        if full || lost.is_some() || stop.is_some_and(|at| at.elapsed() > TAIL) {
            return t.finish(asked, lost);
        }
        take = Some(t);
    }
}
