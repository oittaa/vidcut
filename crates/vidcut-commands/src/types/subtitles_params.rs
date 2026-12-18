use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::{MediaId, Place, SubtitleStyle};
use vidcut_project::speech::{
    FindSpeech, HearFrom, SpeechParams, SubtitleFormat, SubtitleTimeBase,
};
use vidcut_project::time::{RangeSpec, TimeSpec};

use crate::OneOrMany;
use crate::types::{CueRef, SubtitleTrackRef, TrackRef};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SubtitlesAdd {
    /// Its lines, separated by a line break. `<i>`, `<b>`, `<u>` and
    /// `<font color="#rrggbb">` style words.
    pub text: String,
    #[serde(default)]
    pub at: Option<TimeSpec>,
    #[serde(default)]
    pub end: Option<TimeSpec>,
    #[serde(default)]
    pub duration: Option<TimeSpec>,
    #[serde(default)]
    pub track: Option<SubtitleTrackRef>,
    #[serde(default)]
    pub place: Option<Place>,
    /// The frame each word of `text` starts on, counted from the cue's
    /// start, in order: one for each word, words being parted by spaces
    /// and line breaks.
    #[serde(default)]
    pub words: Option<Vec<i64>>,
    /// The person saying it, as `speakers.list` gives them, or a name.
    #[serde(default)]
    pub speaker: Option<String>,
    /// Its own color instead of its speaker's: `#rrggbb`, `#rgb` or a
    /// name such as `yellow`.
    #[serde(default)]
    pub color: Option<String>,
}

impl SubtitlesAdd {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            at: None,
            end: None,
            duration: None,
            track: None,
            place: None,
            words: None,
            speaker: None,
            color: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SubtitlesSet {
    pub cue: CueRef,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub start: Option<TimeSpec>,
    #[serde(default)]
    pub end: Option<TimeSpec>,
    #[serde(default)]
    pub place: Option<Place>,
    /// The frame each word starts on, counted from the cue's start, in
    /// order: one for each word of its text. `[]` clears them.
    #[serde(default)]
    pub words: Option<Vec<i64>>,
    /// The person saying it, as `speakers.list` gives them, or a name.
    /// `""` takes it away.
    #[serde(default)]
    pub speaker: Option<String>,
    /// Its own color instead of its speaker's: `#rrggbb`, `#rgb` or a
    /// name such as `yellow`. `""` goes back to its speaker's.
    #[serde(default)]
    pub color: Option<String>,
    /// Its own style. A field left out keeps the track's. `{}` drops it.
    /// `align` is `left`, `center` or `right`. `position` is `[x, y]`,
    /// fractions of the picture from the top left, from -4 to 4 across
    /// and from -3 to 5 down.
    #[serde(default)]
    pub style: Option<SubtitleStyle>,
}

impl SubtitlesSet {
    pub fn new(cue: CueRef) -> Self {
        Self {
            cue,
            text: None,
            start: None,
            end: None,
            place: None,
            words: None,
            speaker: None,
            color: None,
            style: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SubtitlesImport {
    #[serde(default)]
    pub path: Option<PathBuf>,
    /// A subtitle item in the pool, instead of `path`.
    #[serde(default)]
    pub media: Option<MediaId>,
    /// The subtitle track to add them to, or the next new one. They
    /// overwrite the cues there. Default: the shown track, else a new one.
    /// A new track takes the file's language when it names one, and is
    /// shown. With no cue to put, no track is made.
    #[serde(default)]
    pub track: Option<SubtitleTrackRef>,
    /// Place the first cue here, the others after it as in the file.
    #[serde(default)]
    pub at: Option<TimeSpec>,
    /// The file is timed in the timeline's timecode (true, the default)
    /// or from the timeline's start (false).
    #[serde(default)]
    pub timecode: Option<bool>,
    /// How the file's times count frames. Default: `auto`.
    #[serde(default)]
    pub time_base: Option<SubtitleTimeBase>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SubtitlesExport {
    pub out: PathBuf,
    /// Default: the shown subtitle track.
    #[serde(default)]
    pub track: Option<SubtitleTrackRef>,
    /// Default: from the extension of `out`.
    #[serde(default)]
    pub format: Option<SubtitleFormat>,
    /// The cues in this range only, cut to it.
    #[serde(default)]
    pub range: Option<RangeSpec>,
    /// Times in the timeline's timecode (the default), or from the start
    /// of `range` (false).
    #[serde(default)]
    pub timecode: Option<bool>,
    #[serde(default)]
    pub overwrite: bool,
}

impl SubtitlesExport {
    pub fn new(out: PathBuf) -> Self {
        Self {
            out,
            track: None,
            format: None,
            range: None,
            timecode: None,
            overwrite: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SubtitlesTranscribe {
    #[serde(default)]
    pub range: Option<RangeSpec>,
    /// The tracks heard, such as `["A1"]`, muted or not; the others
    /// aren't. Default: the tracks playback hears, those not muted, or
    /// the soloed ones.
    #[serde(default)]
    pub tracks: Option<Vec<TrackRef>>,
    /// The subtitle track for the cues. Default: a new one with `look`,
    /// else the highest one, or a new one when there is none.
    #[serde(default)]
    pub track: Option<SubtitleTrackRef>,
    /// A subtitle look's name, built in or yours (`looks.list`), which
    /// sets the track's style and the usual `chars` and `lines`. Built
    /// in: `Pop`, the spoken word yellow and popping, in bold capitals,
    /// 20 characters on one line; `Highlight`, the spoken word yellow;
    /// `Reveal`, each word shown as it is spoken; `Word`, only the
    /// spoken word, large; `Plain`, the usual style. Names match
    /// whatever their case.
    #[serde(default)]
    pub look: Option<String>,
    /// Characters per line, 1 to 60. Default: `look`'s, else 42.
    #[serde(default)]
    pub chars: Option<u32>,
    /// Lines per cue: 1 or 2. Default: `look`'s, else 1.
    #[serde(default)]
    pub lines: Option<u32>,
    /// Frames left between a cue and the next, 0 to 10.
    #[serde(default)]
    pub gap: u32,
    /// `media`: the words of each heard clip's file, kept from before when
    /// the same model made them in the language asked, else transcribed
    /// and kept (Transcribe Audio), placed through the clips. Where two
    /// tracks have the same word at once, the first track's is kept (V1,
    /// V2, …, then A1, A2, …). `mix`: the mix of the tracks heard over
    /// `range`, which keeps nothing. `transcript`: the words each file
    /// has already, whichever model made them, in their language; only
    /// a file without any is transcribed with `model` and `language`,
    /// and kept. Default: `media` over the whole timeline with a model
    /// that times words and no `model_file`; else `mix`, so a part of a
    /// long recording is all that is heard.
    #[serde(default)]
    pub hear: Option<HearFrom>,
    #[serde(flatten)]
    pub speech: Box<SpeechParams>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SubtitlesRetime {
    /// Default: the shown subtitle track.
    #[serde(default)]
    pub track: Option<SubtitleTrackRef>,
    /// The tracks heard, such as `["A1"]`, muted or not; the others
    /// aren't. Default: the tracks playback hears, those not muted, or
    /// the soloed ones.
    #[serde(default)]
    pub tracks: Option<Vec<TrackRef>>,
    /// Also match the cues' words to the words Parakeet Ultra hears.
    #[serde(default)]
    pub words: bool,
    /// For `words`: `media` (the default), each heard clip's file's words,
    /// `mix` or `transcript`, as `subtitles.transcribe` takes it.
    #[serde(default)]
    pub hear: Option<HearFrom>,
    /// The language spoken, as a code such as `en`, for `words`.
    /// Default: the model tells it from the longest stretch of speech.
    #[serde(default)]
    pub language: Option<String>,
    /// The largest offset looked for, earlier or later. Default: 60 s.
    #[serde(default)]
    pub max_offset: Option<TimeSpec>,
    /// Download what hearing needs if this computer doesn't have it yet:
    /// transcribe.cpp's library and Silero VAD, and Parakeet Ultra for
    /// `words`, each checked against its SHA-256. Without it, a missing
    /// one is an error that says what would be downloaded.
    #[serde(default)]
    pub download: bool,
    /// How the speech to hear is found: `sound` (the default), everything
    /// louder than `sound_db`; `voice`, the built-in voice-activity
    /// model, which misses singing, speech over music and shouts such as
    /// a countdown; or `none`, all of the audio. Words kept for a file are used again only when they
    /// were found the same way, at the same `sound_db`; without `find`,
    /// either way does.
    #[serde(default)]
    pub find: Option<FindSpeech>,
    /// For `find: sound`: sound quieter than this, in dBFS, for half a
    /// second or more is silence and isn't heard. Default: -40.
    #[serde(default)]
    pub sound_db: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct SubtitlesTimeWords {
    /// Default: the track of `cues` when given, else the shown subtitle
    /// track.
    #[serde(default)]
    pub track: Option<SubtitleTrackRef>,
    /// These cues only (`q3`, or `S1@15s`), outside In–Out marks too unless
    /// `range` is also given. Default: the track's cues in `range`.
    #[serde(default)]
    pub cues: Option<OneOrMany<CueRef>>,
    /// Limit to cues in this range. When `cues` is omitted, default:
    /// In–Out when both are set, else everything.
    #[serde(default)]
    pub range: Option<RangeSpec>,
    /// The tracks heard, such as `["A1"]`, muted or not; the others
    /// aren't. Default: the tracks playback hears, those not muted, or
    /// the soloed ones.
    #[serde(default)]
    pub tracks: Option<Vec<TrackRef>>,
    /// `media` (the default), each heard clip's file's words, `mix` or
    /// `transcript`, as `subtitles.transcribe` takes it.
    #[serde(default)]
    pub hear: Option<HearFrom>,
    /// The language spoken, as a code such as `en`. Default: the model
    /// tells it from the longest stretch of speech.
    #[serde(default)]
    pub language: Option<String>,
    /// Download what hearing needs if this computer doesn't have it yet:
    /// transcribe.cpp's library, Silero VAD and Parakeet Ultra, each
    /// checked against its SHA-256. Without it, a missing one is an
    /// error that says what would be downloaded.
    #[serde(default)]
    pub download: bool,
    /// How the speech to hear is found: `sound` (the default), everything
    /// louder than `sound_db`; `voice`, the built-in voice-activity
    /// model, which misses singing, speech over music and shouts such as
    /// a countdown; or `none`, all of the audio. Words kept for a file are used again only when they
    /// were found the same way, at the same `sound_db`; without `find`,
    /// either way does.
    #[serde(default)]
    pub find: Option<FindSpeech>,
    /// For `find: sound`: sound quieter than this, in dBFS, for half a
    /// second or more is silence and isn't heard. Default: -40.
    #[serde(default)]
    pub sound_db: Option<f64>,
}
