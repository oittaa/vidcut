use super::{Clip, ClipAudio, Cue, Generator, Picture, Timed, Title};

#[derive(Debug, Clone, Copy)]
pub enum KeyOwner<'a> {
    Clip(Timed<&'a Clip>),
    Cue(&'a Cue),
}

impl<'a> From<Timed<&'a Clip>> for KeyOwner<'a> {
    fn from(clip: Timed<&'a Clip>) -> Self {
        Self::Clip(clip)
    }
}

impl<'a> KeyOwner<'a> {
    pub fn clip(self) -> Option<&'a Clip> {
        match self {
            Self::Clip(c) => Some(c.clip),
            Self::Cue(_) => None,
        }
    }

    pub fn picture(self) -> Option<&'a Picture> {
        match self {
            Self::Clip(c) => c.clip.picture.as_deref(),
            Self::Cue(q) => q.picture.as_deref(),
        }
    }

    pub fn title(self) -> Option<&'a Title> {
        self.clip()?.title()
    }

    pub fn audio(self) -> Option<&'a ClipAudio> {
        self.clip()?.audio.as_ref()
    }

    pub fn generator(self) -> Option<&'a Generator> {
        self.clip()?.generator()
    }

    pub fn start(self) -> i64 {
        match self {
            Self::Clip(c) => c.start,
            Self::Cue(q) => q.start,
        }
    }

    pub fn end(self) -> i64 {
        match self {
            Self::Clip(c) => c.end(),
            Self::Cue(q) => q.end(),
        }
    }

    pub fn times(self) -> KeyTimes {
        let start = self.start();
        let from = match self {
            Self::Clip(c) => c.content_at(start),
            Self::Cue(_) => 0,
        };
        KeyTimes { start, from }
    }

    pub fn content_at(self, t: i64) -> i64 {
        self.times().content_at(t)
    }

    pub fn key_at(self, t: f64) -> f64 {
        self.times().key_at(t)
    }

    pub fn time_of(self, frame: f64) -> f64 {
        self.times().time_of(frame)
    }

    pub fn key_time(self, frame: i64) -> f64 {
        self.times().key_time(frame)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyTimes {
    start: i64,
    from: i64,
}

impl KeyTimes {
    pub fn content_at(self, t: i64) -> i64 {
        self.from + t - self.start
    }

    pub fn key_at(self, t: f64) -> f64 {
        self.from as f64 + t - self.start as f64
    }

    pub fn time_of(self, frame: f64) -> f64 {
        self.start as f64 + frame - self.from as f64
    }

    pub fn key_time(self, frame: i64) -> f64 {
        self.time_of(frame as f64)
    }
}
