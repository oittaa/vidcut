use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::SubtitleStyle;
use vidcut_project::time::{RangeEnd, RangeSpec, TimeContext, TimeSpec};

use crate::OneOrMany;
use crate::area::{Area, bind_cue};
use crate::types::JobKind;
use crate::types::{
    CueRef, SubtitleTrackRef, SubtitlesAdd, SubtitlesExport, SubtitlesImport, SubtitlesRetime,
    SubtitlesSet, SubtitlesTimeWords, SubtitlesTranscribe,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", content = "params")]
pub enum SubtitlesCommand {
    /// Subtitle cues with their times in frames: every track's, or `track`'s;
    /// those in `range` only, if given.
    #[serde(rename = "subtitles.list")]
    SubtitlesList {
        #[serde(default)]
        track: Option<SubtitleTrackRef>,
        #[serde(default)]
        range: Option<RangeSpec>,
    },
    /// Add a cue: `text` from `at` (default: the playhead) to `end`, or for
    /// `duration`. Without either it lasts 3 s. It changes no other cue, so
    /// it can overlap them. On `track` (default: the shown subtitle track; S1
    /// is made when there is none). Returns its id.
    #[serde(rename = "subtitles.add")]
    SubtitlesAdd(SubtitlesAdd),
    /// Change a cue (`q3`, or `S1@15s` for the cue on S1 at 15 s): its text,
    /// its start or end (each moves that edge alone), where it shows, its
    /// words' times, its speaker, its own color, or its own style. A style
    /// field left out keeps the track's style. `{}` drops the cue's style.
    /// Moving an edge keeps each word on its frame. New text
    /// with as many words keeps their times; with another number of words,
    /// they are read again from the words kept for the clips' files under
    /// it, as `subtitles.time_words` reads them, else spread over the cue by
    /// their characters.
    #[serde(rename = "subtitles.set")]
    SubtitlesSet(SubtitlesSet),
    /// Set the style of one word of a cue (`q3`, or `S1@15s`). `word` counts
    /// from 0, in the order of the words of the cue's text. A style field
    /// left out keeps the cue's style, which keeps the track's where the cue
    /// leaves a field out. `{}` drops the word's style. The other words stay
    /// as they are.
    #[serde(rename = "subtitles.set_word")]
    SubtitlesSetWord {
        cue: CueRef,
        /// The word, counted from 0.
        word: usize,
        /// Its own style. A field left out keeps the cue's. `{}` drops it.
        style: SubtitleStyle,
    },
    /// Apply to All: `cue`'s own color becomes its speaker's, and every cue
    /// of that speaker on its track takes its place and drops a color of
    /// its own. Returns the cues changed.
    #[serde(rename = "subtitles.match_speaker")]
    SubtitlesMatchSpeaker { cue: CueRef },
    /// Move cues by `by` (`+12f`, `-1s`) or so the first starts at `to`; with
    /// `track`, onto that subtitle track.
    #[serde(rename = "subtitles.move")]
    SubtitlesMove {
        cues: OneOrMany<CueRef>,
        #[serde(default)]
        by: Option<TimeSpec>,
        #[serde(default)]
        to: Option<TimeSpec>,
        #[serde(default)]
        track: Option<SubtitleTrackRef>,
    },
    /// Remove cues (`q3`, or `S1@15s`).
    #[serde(rename = "subtitles.remove")]
    SubtitlesRemove { cues: OneOrMany<CueRef> },
    /// Split a cue at `at` (default: the playhead). Both parts keep its text.
    #[serde(rename = "subtitles.split")]
    SubtitlesSplit {
        cue: CueRef,
        #[serde(default)]
        at: Option<TimeSpec>,
    },
    /// Join cues of one track into the first: from its start to the last
    /// one's end. Each cue must start where the one before it ends. The
    /// result keeps only the first cue's text, words and keyframes.
    #[serde(rename = "subtitles.join")]
    SubtitlesJoin { cues: OneOrMany<CueRef> },
    /// Put a subtitle file's cues on a subtitle track: SRT, SRTX, WebVTT, or TTML
    /// (`.ttml`, `.dfxp`, `.xml`, IMSC1 too), in UTF-8, UTF-16 or
    /// Windows-1252, a file (`path`) or a subtitle item in the pool (`media`),
    /// whose file is read again. Each time goes to the nearest frame. A cue
    /// that starts before the timeline starts is left out. The answer's
    /// `placed` says how: `at`, `timecode` (the file's times read as the
    /// timeline's timecode) or `start` (counted from the timeline's start).
    /// Without `at`, `playhead` is the end of the last cue.
    #[serde(rename = "subtitles.import")]
    SubtitlesImport(SubtitlesImport),
    /// Write a subtitle track's cues to a file: SRT, WebVTT or TTML (IMSC1).
    #[serde(rename = "subtitles.export")]
    SubtitlesExport(SubtitlesExport),
    /// Create Subtitles from Audio: transcribe the speech of the tracks heard
    /// (`tracks`) over `range` (default: In–Out when both are set, else
    /// everything) on this computer, on the GPU unless the preferences turn
    /// it off, and add it as cues to a subtitle track. The model files are
    /// downloaded once, into the cache folder, when `download` allows it.
    #[serde(rename = "subtitles.transcribe")]
    SubtitlesTranscribe(SubtitlesTranscribe),
    /// Re-time a subtitle track to the timeline's speech. Where the built-in
    /// voice-activity model hears speech is lined up with where the cues
    /// show, so it needs no words and works for any language, translations
    /// too: one offset, and a speed change where one fits better, snapped
    /// to a frame-rate ratio such as 25/23.976 when it is near one. The
    /// answer says how clearly the best offset stands out from the next
    /// best more than 2 s away; when it isn't 1.25 times as high, nothing
    /// moves and the error gives the numbers. With `words`, the speech's
    /// words are read too, as `subtitles.transcribe` reads them (`hear`) with
    /// Parakeet Ultra, and the cues whose first word is in a run of 3 or more
    /// words matching them check the result. Then the simplest
    /// correction that puts 90% of them within 0.5 s of their words wins:
    /// one offset, an offset and a speed, an offset for each section between
    /// jumps, or else each of those cues moved to its words. A dry run
    /// answers the same and moves nothing. Only the tracks heard
    /// (`tracks`) count.
    #[serde(rename = "subtitles.retime")]
    SubtitlesRetime(SubtitlesRetime),
    /// Synchronize Word Timings (for a track) or Update Word Timings (for
    /// `cues`): time each word of the cues to the speech. The words heard, as
    /// `subtitles.transcribe` hears them (`hear`) with Parakeet Ultra, are
    /// matched to the cues' words in order across the cues timed, so cues off
    /// from the speech still find their words. A word matched starts where it
    /// is heard, kept inside its cue; the others are spread between their
    /// matched neighbors by their characters. The answer counts the words
    /// matched and names the cues with none.
    #[serde(rename = "subtitles.time_words")]
    SubtitlesTimeWords(SubtitlesTimeWords),
}

impl Area for SubtitlesCommand {
    fn method(&self) -> &'static str {
        match self {
            Self::SubtitlesList { .. } => "subtitles.list",
            Self::SubtitlesAdd(_) => "subtitles.add",
            Self::SubtitlesSet(_) => "subtitles.set",
            Self::SubtitlesSetWord { .. } => "subtitles.set_word",
            Self::SubtitlesMatchSpeaker { .. } => "subtitles.match_speaker",
            Self::SubtitlesMove { .. } => "subtitles.move",
            Self::SubtitlesRemove { .. } => "subtitles.remove",
            Self::SubtitlesSplit { .. } => "subtitles.split",
            Self::SubtitlesJoin { .. } => "subtitles.join",
            Self::SubtitlesImport(_) => "subtitles.import",
            Self::SubtitlesExport(_) => "subtitles.export",
            Self::SubtitlesTranscribe(_) => "subtitles.transcribe",
            Self::SubtitlesRetime(_) => "subtitles.retime",
            Self::SubtitlesTimeWords(_) => "subtitles.time_words",
        }
    }

    fn reads(&self) -> bool {
        matches!(self, Self::SubtitlesList { .. } | Self::SubtitlesExport(_))
    }

    fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        match self {
            Self::SubtitlesExport(p) => vec![&mut p.out],
            Self::SubtitlesImport(p) => p.path.iter_mut().collect(),
            Self::SubtitlesTranscribe(p) => p
                .speech
                .model_file
                .iter_mut()
                .chain(p.speech.vad_file.iter_mut())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn need_job_meta(&self) -> (&'static str, JobKind) {
        match self {
            Self::SubtitlesTimeWords(SubtitlesTimeWords { cues: Some(_), .. }) => {
                ("Update Word Timings", JobKind::WordTimes)
            }
            Self::SubtitlesTimeWords(_) => ("Synchronize Word Timings", JobKind::WordTimes),
            Self::SubtitlesRetime(_) => ("Re-time Subtitles to Speech", JobKind::Retime),
            Self::SubtitlesTranscribe(_) => ("Create Subtitles from Audio", JobKind::Subtitles),
            _ => ("Analyze", JobKind::Measure),
        }
    }

    fn bind_playhead(&mut self, context: &TimeContext) {
        let range = match self {
            Self::SubtitlesTranscribe(SubtitlesTranscribe {
                range: Some(range), ..
            })
            | Self::SubtitlesTimeWords(SubtitlesTimeWords {
                range: Some(range), ..
            }) => Some(range),
            _ => None,
        };
        if let Some(range) = range
            && let Ok((a, b)) = context.range(range)
        {
            *range = RangeSpec {
                start: TimeSpec::Frames(a),
                end: RangeEnd::At(TimeSpec::Frames(b)),
            };
        }
        if let Self::SubtitlesTimeWords(SubtitlesTimeWords {
            cues: Some(cues), ..
        }) = self
        {
            match cues {
                OneOrMany::One(c) => bind_cue(c, context),
                OneOrMany::Many(cs) => {
                    for c in cs {
                        bind_cue(c, context);
                    }
                }
            }
        }
    }
}
