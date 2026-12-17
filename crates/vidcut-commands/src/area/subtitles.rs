use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use vidcut_project::model::Place;
pub(crate) use vidcut_project::model::SubtitleStyle;
use vidcut_project::speech::{
    FindSpeech, HearFrom, SpeechParams, SubtitleFormat, SubtitleTimeBase,
};
use vidcut_project::time::{RangeSpec, TimeSpec};

use crate::OneOrMany;
use crate::area::Area;
use crate::types::CueRef;
use vidcut_project::model::MediaId;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", content = "params")]
pub enum SubtitlesCommand {
    /// Subtitle cues with their times in frames: every track's, or `track`'s;
    /// those in `range` only, if given.
    #[serde(rename = "subtitles.list")]
    SubtitlesList {
        #[serde(default)]
        track: Option<String>,
        #[serde(default)]
        range: Option<RangeSpec>,
    },
    /// Add a cue: `text` from `at` (default: the playhead) to `end`, or for
    /// `duration`. Without either it lasts 3 s. It changes no other cue, so
    /// it can overlap them. On `track` (default: the shown subtitle track; S1
    /// is made when there is none). Returns its id.
    #[serde(rename = "subtitles.add")]
    SubtitlesAdd {
        /// Its lines, separated by a line break. `<i>`, `<b>`, `<u>` and
        /// `<font color="#rrggbb">` style words.
        text: String,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        end: Option<TimeSpec>,
        #[serde(default)]
        duration: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
        #[serde(default)]
        place: Option<Place>,
        /// The frame each word of `text` starts on, counted from the cue's
        /// start, in order: one for each word, words being parted by spaces
        /// and line breaks.
        #[serde(default)]
        words: Option<Vec<i64>>,
        /// The person saying it, as `speakers.list` gives them, or a name.
        #[serde(default)]
        speaker: Option<String>,
        /// Its own color instead of its speaker's: `#rrggbb`, `#rgb` or a
        /// name such as `yellow`.
        #[serde(default)]
        color: Option<String>,
    },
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
    SubtitlesSet {
        cue: CueRef,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        start: Option<TimeSpec>,
        #[serde(default)]
        end: Option<TimeSpec>,
        #[serde(default)]
        place: Option<Place>,
        /// The frame each word starts on, counted from the cue's start, in
        /// order: one for each word of its text. `[]` clears them.
        #[serde(default)]
        words: Option<Vec<i64>>,
        /// The person saying it, as `speakers.list` gives them, or a name.
        /// `""` takes it away.
        #[serde(default)]
        speaker: Option<String>,
        /// Its own color instead of its speaker's: `#rrggbb`, `#rgb` or a
        /// name such as `yellow`. `""` goes back to its speaker's.
        #[serde(default)]
        color: Option<String>,
        /// Its own style. A field left out keeps the track's. `{}` drops it.
        /// `align` is `left`, `center` or `right`. `position` is `[x, y]`,
        /// fractions of the picture from the top left, from -4 to 4 across
        /// and from -3 to 5 down.
        #[serde(default)]
        style: Option<SubtitleStyle>,
    },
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
        track: Option<String>,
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
    SubtitlesImport {
        #[serde(default)]
        path: Option<PathBuf>,
        /// A subtitle item in the pool, instead of `path`.
        #[serde(default)]
        media: Option<MediaId>,
        /// The subtitle track to add them to, or the next new one. They
        /// overwrite the cues there. Default: the shown track, else a new one.
        /// A new track takes the file's language when it names one, and is
        /// shown. With no cue to put, no track is made.
        #[serde(default)]
        track: Option<String>,
        /// Place the first cue here, the others after it as in the file.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// The file is timed in the timeline's timecode (true, the default)
        /// or from the timeline's start (false).
        #[serde(default)]
        timecode: Option<bool>,
        /// How the file's times count frames. Default: `auto`.
        #[serde(default)]
        time_base: Option<SubtitleTimeBase>,
    },
    /// Write a subtitle track's cues to a file: SRT, WebVTT or TTML (IMSC1).
    #[serde(rename = "subtitles.export")]
    SubtitlesExport {
        out: PathBuf,
        /// Default: the shown subtitle track.
        #[serde(default)]
        track: Option<String>,
        /// Default: from the extension of `out`.
        #[serde(default)]
        format: Option<SubtitleFormat>,
        /// The cues in this range only, cut to it.
        #[serde(default)]
        range: Option<RangeSpec>,
        /// Times in the timeline's timecode (the default), or from the start
        /// of `range` (false).
        #[serde(default)]
        timecode: Option<bool>,
        #[serde(default)]
        overwrite: bool,
    },
    /// Create Subtitles from Audio: transcribe the speech of the tracks heard
    /// (`tracks`) over `range` (default: In–Out when both are set, else
    /// everything) on this computer, on the GPU unless the preferences turn
    /// it off, and add it as cues to a subtitle track. The model files are
    /// downloaded once, into the cache folder, when `download` allows it.
    #[serde(rename = "subtitles.transcribe")]
    SubtitlesTranscribe {
        #[serde(default)]
        range: Option<RangeSpec>,
        /// The tracks heard, such as `["A1"]`, muted or not; the others
        /// aren't. Default: the tracks playback hears, those not muted, or
        /// the soloed ones.
        #[serde(default)]
        tracks: Option<Vec<String>>,
        /// The subtitle track for the cues. Default: a new one with `look`,
        /// else the highest one, or a new one when there is none.
        #[serde(default)]
        track: Option<String>,
        /// A subtitle look's name, built in or yours (`looks.list`), which
        /// sets the track's style and the usual `chars` and `lines`. Built
        /// in: `Pop`, the spoken word yellow and popping, in bold capitals,
        /// 20 characters on one line; `Highlight`, the spoken word yellow;
        /// `Reveal`, each word shown as it is spoken; `Word`, only the
        /// spoken word, large; `Plain`, the usual style. Names match
        /// whatever their case.
        #[serde(default)]
        look: Option<String>,
        /// Characters per line, 1 to 60. Default: `look`'s, else 42.
        #[serde(default)]
        chars: Option<u32>,
        /// Lines per cue: 1 or 2. Default: `look`'s, else 1.
        #[serde(default)]
        lines: Option<u32>,
        /// Frames left between a cue and the next, 0 to 10.
        #[serde(default)]
        gap: u32,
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
        hear: Option<HearFrom>,
        #[serde(flatten)]
        speech: Box<SpeechParams>,
    },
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
    SubtitlesRetime {
        /// Default: the shown subtitle track.
        #[serde(default)]
        track: Option<String>,
        /// The tracks heard, such as `["A1"]`, muted or not; the others
        /// aren't. Default: the tracks playback hears, those not muted, or
        /// the soloed ones.
        #[serde(default)]
        tracks: Option<Vec<String>>,
        /// Also match the cues' words to the words Parakeet Ultra hears.
        #[serde(default)]
        words: bool,
        /// For `words`: `media` (the default), each heard clip's file's words,
        /// `mix` or `transcript`, as `subtitles.transcribe` takes it.
        #[serde(default)]
        hear: Option<HearFrom>,
        /// The language spoken, as a code such as `en`, for `words`.
        /// Default: the model tells it from the longest stretch of speech.
        #[serde(default)]
        language: Option<String>,
        /// The largest offset looked for, earlier or later. Default: 60 s.
        #[serde(default)]
        max_offset: Option<TimeSpec>,
        /// Download what hearing needs if this computer doesn't have it yet:
        /// transcribe.cpp's library and Silero VAD, and Parakeet Ultra for
        /// `words`, each checked against its SHA-256. Without it, a missing
        /// one is an error that says what would be downloaded.
        #[serde(default)]
        download: bool,
        /// How the speech to hear is found: `sound` (the default), everything
        /// louder than `sound_db`; `voice`, the built-in voice-activity
        /// model, which misses singing, speech over music and shouts such as
        /// a countdown; or `none`, all of the audio. Words kept for a file are used again only when they
        /// were found the same way, at the same `sound_db`; without `find`,
        /// either way does.
        #[serde(default)]
        find: Option<FindSpeech>,
        /// For `find: sound`: sound quieter than this, in dBFS, for half a
        /// second or more is silence and isn't heard. Default: -40.
        #[serde(default)]
        sound_db: Option<f64>,
    },
    /// Synchronize Word Timings (for a track) or Update Word Timings (for
    /// `cues`): time each word of the cues to the speech. The words heard, as
    /// `subtitles.transcribe` hears them (`hear`) with Parakeet Ultra, are
    /// matched to the cues' words in order across the cues timed, so cues off
    /// from the speech still find their words. A word matched starts where it
    /// is heard, kept inside its cue; the others are spread between their
    /// matched neighbors by their characters. The answer counts the words
    /// matched and names the cues with none.
    #[serde(rename = "subtitles.time_words")]
    SubtitlesTimeWords {
        /// Default: the track of `cues` when given, else the shown subtitle
        /// track.
        #[serde(default)]
        track: Option<String>,
        /// These cues only (`q3`, or `S1@15s`), outside In–Out marks too unless
        /// `range` is also given. Default: the track's cues in `range`.
        #[serde(default)]
        cues: Option<OneOrMany<CueRef>>,
        /// Limit to cues in this range. When `cues` is omitted, default:
        /// In–Out when both are set, else everything.
        #[serde(default)]
        range: Option<RangeSpec>,
        /// The tracks heard, such as `["A1"]`, muted or not; the others
        /// aren't. Default: the tracks playback hears, those not muted, or
        /// the soloed ones.
        #[serde(default)]
        tracks: Option<Vec<String>>,
        /// `media` (the default), each heard clip's file's words, `mix` or
        /// `transcript`, as `subtitles.transcribe` takes it.
        #[serde(default)]
        hear: Option<HearFrom>,
        /// The language spoken, as a code such as `en`. Default: the model
        /// tells it from the longest stretch of speech.
        #[serde(default)]
        language: Option<String>,
        /// Download what hearing needs if this computer doesn't have it yet:
        /// transcribe.cpp's library, Silero VAD and Parakeet Ultra, each
        /// checked against its SHA-256. Without it, a missing one is an
        /// error that says what would be downloaded.
        #[serde(default)]
        download: bool,
        /// How the speech to hear is found: `sound` (the default), everything
        /// louder than `sound_db`; `voice`, the built-in voice-activity
        /// model, which misses singing, speech over music and shouts such as
        /// a countdown; or `none`, all of the audio. Words kept for a file are used again only when they
        /// were found the same way, at the same `sound_db`; without `find`,
        /// either way does.
        #[serde(default)]
        find: Option<FindSpeech>,
        /// For `find: sound`: sound quieter than this, in dBFS, for half a
        /// second or more is silence and isn't heard. Default: -40.
        #[serde(default)]
        sound_db: Option<f64>,
    },
}

impl Area for SubtitlesCommand {
    fn method(&self) -> &'static str {
        match self {
            Self::SubtitlesList { .. } => "subtitles.list",
            Self::SubtitlesAdd { .. } => "subtitles.add",
            Self::SubtitlesSet { .. } => "subtitles.set",
            Self::SubtitlesSetWord { .. } => "subtitles.set_word",
            Self::SubtitlesMatchSpeaker { .. } => "subtitles.match_speaker",
            Self::SubtitlesMove { .. } => "subtitles.move",
            Self::SubtitlesRemove { .. } => "subtitles.remove",
            Self::SubtitlesSplit { .. } => "subtitles.split",
            Self::SubtitlesJoin { .. } => "subtitles.join",
            Self::SubtitlesImport { .. } => "subtitles.import",
            Self::SubtitlesExport { .. } => "subtitles.export",
            Self::SubtitlesTranscribe { .. } => "subtitles.transcribe",
            Self::SubtitlesRetime { .. } => "subtitles.retime",
            Self::SubtitlesTimeWords { .. } => "subtitles.time_words",
        }
    }

    fn reads(&self) -> bool {
        matches!(
            self,
            Self::SubtitlesList { .. } | Self::SubtitlesExport { .. }
        )
    }

    fn paths_mut(&mut self) -> Vec<&mut PathBuf> {
        match self {
            Self::SubtitlesExport { out: path, .. } => vec![path],
            Self::SubtitlesImport { path, .. } => path.iter_mut().collect(),
            Self::SubtitlesTranscribe { speech, .. } => speech
                .model_file
                .iter_mut()
                .chain(speech.vad_file.iter_mut())
                .collect(),
            _ => Vec::new(),
        }
    }
}
