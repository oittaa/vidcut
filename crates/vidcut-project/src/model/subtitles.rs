use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::ops::{Deref, DerefMut};

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_segmentation::UnicodeSegmentation;

use crate::shared::{Shared, SharedVec};

use super::*;

/// How a subtitle track looks burned in, and in an IMSC1 file. A field
/// left out keeps the usual look.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct SubtitleStyle {
    /// Font family. The burn-in uses it when that font is installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Text height as a fraction of the picture height, from 1/1080 to
    /// 400/1080. Usual: 58/1080 (about 0.054).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// `#rrggbb`, `#rgb` or a name such as `yellow`. Usual: white.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Outline color and width. Usual: white, 1 pixel of the timeline wide,
    /// centered on the edge of the letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<SubtitleOutline>,
    /// A box with round corners behind the whole block of text. Usual:
    /// black, half opaque.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<SubtitleBackground>,
    /// Inset from the left and right, as a fraction of the picture width,
    /// and from the top or bottom for a cue placed there, as a fraction of
    /// the height. Usual: wrapped at 90% of the width, the block centered
    /// at 80%, 50% or 20% of the height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<f64>,
    /// The font's bold face. Usual: its regular one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    /// Every letter drawn as a capital (`upper`) or a small letter
    /// (`lower`), whatever the text has. Usual: as the text has them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case: Option<LetterCase>,
    /// A soft copy of the text behind it. An offset of 0 draws nothing.
    /// Usual: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<TitleShadow>,
    /// The words shown as they are spoken, by the cues' word times. A cue
    /// without word times shows all at once. Usual: all at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<SubtitleWords>,
    /// What a cue's color, its own or its speaker's, paints: `text`, all of
    /// it but the words colored in it; `spoken`, the spoken word, or all of
    /// a cue whose words show at once; or `none`. Usual: `spoken` with
    /// `words`, else `text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_color: Option<SpeakerPaint>,
    /// How the lines line up with the longest line: `left`, `center` or
    /// `right`. The block stays where it is. Usual: `center`. On a cue, left
    /// out keeps the track's alignment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<SubtitleAlign>,
    /// Where the block sits, `[x, y]` as fractions of the picture from its
    /// top left, from -4 to 4 across and from -3 to 5 down. It is the point
    /// of the block that `anchor` names. Without an anchor, `x` is the middle
    /// of the longest line, and `y` the middle of the block, or with a
    /// `margin` the edge of a top or bottom cue. Usual: the cue's place. On a
    /// cue, left out keeps the track's position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 2]>,
    /// The point of the block that goes to `position`, or to the cue's
    /// place: a corner, the middle of a side, or `middle`. Across, the block
    /// is as wide as its longest line. Usual: the middle across; down, the
    /// middle, or with a `margin` the top edge of a top cue and the bottom
    /// edge of a bottom cue. On a cue, left out keeps the track's anchor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<TitleAnchor>,
}

/// What a cue's own or its speaker's color paints.
#[derive(Debug, Clone, Copy, PartialEq, Hash, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SpeakerPaint {
    Text,
    Spoken,
    None,
}

impl SpeakerPaint {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Spoken => "spoken",
            Self::None => "none",
        }
    }
}

/// How the lines of a subtitle sit in their block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleAlign {
    Left,
    Center,
    Right,
}

impl SubtitleAlign {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }
}

fn one_upper(c: char) -> char {
    let mut mapped = c.to_uppercase();
    match (mapped.next(), mapped.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

fn one_lower(c: char) -> char {
    let mut mapped = c.to_lowercase();
    match (mapped.next(), mapped.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

/// How a title's letters draw.
#[derive(Debug, Clone, Copy, PartialEq, Hash, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TitleCase {
    #[default]
    Mixed,
    Upper,
    Lower,
    Small,
    Title,
}

impl TitleCase {
    pub(crate) const SMALL_CAPS: f64 = 0.7;

    pub fn word(self) -> &'static str {
        match self {
            Self::Mixed => "mixed",
            Self::Upper => "upper",
            Self::Lower => "lower",
            Self::Small => "small",
            Self::Title => "title",
        }
    }

    pub(crate) fn from_word(word: &str) -> Option<Self> {
        [
            Self::Mixed,
            Self::Upper,
            Self::Lower,
            Self::Small,
            Self::Title,
        ]
        .into_iter()
        .find(|c| c.word() == word)
    }

    pub fn pieces(self, text: &str, before: &str) -> Vec<(String, bool)> {
        match self {
            Self::Mixed => vec![(text.to_string(), false)],
            Self::Upper => vec![(text.chars().map(one_upper).collect(), false)],
            Self::Lower => vec![(text.chars().map(one_lower).collect(), false)],
            Self::Title => {
                let whole = format!("{before}{text}");
                let mut out = String::with_capacity(text.len());
                for (at, word) in whole.split_word_bound_indices() {
                    let mut start = true;
                    for (i, c) in word.char_indices() {
                        if at + i >= before.len() {
                            out.push(if start { one_upper(c) } else { c });
                        }
                        start = matches!(c, '.' | ':');
                    }
                }
                vec![(out, false)]
            }
            Self::Small => {
                let mut out: Vec<(String, bool)> = Vec::new();
                for c in text.chars() {
                    let small = get_general_category(c) == GeneralCategory::LowercaseLetter;
                    if out.last().is_none_or(|(_, s)| *s != small) {
                        out.push((String::new(), small));
                    }
                    let last = out.last_mut().expect("just pushed");
                    last.0.push(if small { one_upper(c) } else { c });
                }
                out
            }
        }
    }
}

/// Letters drawn all as capitals or all as small letters.
#[derive(Debug, Clone, Copy, PartialEq, Hash, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LetterCase {
    Upper,
    Lower,
}

impl LetterCase {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Upper => "upper",
            Self::Lower => "lower",
        }
    }
}

/// How a cue's words show as they are spoken. A word is spoken from its
/// start until the next word starts, the last one until the cue ends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct SubtitleWords {
    /// Usual: `highlight`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show: Option<WordsShow>,
    /// The spoken word's color: `#rrggbb`, `#rgb` or a name such as
    /// `yellow`. Usual: `#ffd400` for `highlight`, the text's color
    /// otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// How large the spoken word starts, as a multiple of the text's size,
    /// from 1 to 2: it eases back to the text's size within 0.2 s, about
    /// its own middle, over the words beside it. Usual: 1, no pop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pop: Option<f64>,
}

/// Which of a cue's words show while it is spoken.
#[derive(Debug, Clone, Copy, PartialEq, Hash, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum WordsShow {
    /// Every word, the spoken one in its color.
    #[default]
    Highlight,
    /// Each word from when it is spoken, the others keeping their room.
    Reveal,
    /// Only the spoken word.
    Word,
}

impl WordsShow {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Highlight => "highlight",
            Self::Reveal => "reveal",
            Self::Word => "word",
        }
    }
}

/// An outline around a subtitle track's or a title's text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct SubtitleOutline {
    /// `#rrggbb`, `#rgb` or a name. Usual: white on a subtitle track, black
    /// on a title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Width in pixels of the timeline, from 0 to 16, whatever the text size
    /// and the timeline size. `0` draws none. Usual: 1 on a subtitle track,
    /// 0 on a title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Half of the width always reaches past the letters. `true` draws it
    /// behind them and leaves them whole. Left out, it goes over them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStroke {
    pub ink: [u8; 3],
    pub width: f64,
    pub outside: bool,
}

impl TextStroke {
    pub const MOST: f64 = 16.0;

    pub fn past_letter(&self) -> f64 {
        self.width / 2.0
    }
}

/// A box behind a subtitle track's or a title's text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubtitleBackground {
    /// `#rrggbb`, `#rgb` or a name.
    pub color: String,
    /// From 0 to 1. `0` draws no box on a subtitle track. On a title, it is
    /// in steps of 1/100. Usual: 1/2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// `true` draws no box and keeps these values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off: Option<bool>,
}

impl SubtitleBackground {
    pub fn is_off(&self) -> bool {
        self.off == Some(true)
    }
}

impl SubtitleStyle {
    pub(crate) const MOST_SIZE: u32 = 400;
    pub const SIZE: f64 = 58.0 / 1080.0;
    pub const LINE: f64 = 1.362;
    pub const STROKE: f64 = 1.0;
    pub const BOX_ACROSS: f64 = 0.3 * 1080.0;
    pub const BOX_DOWN: f64 = 5.0;
    pub const BOX_CORNER: f64 = 0.010;
    pub(crate) const BOX_OPACITY: f64 = 0.5;

    pub fn is_empty(&self) -> bool {
        self.font.is_none()
            && self.size.is_none()
            && self.color.is_none()
            && self.outline.is_none()
            && self.background.is_none()
            && self.margin.is_none()
            && self.bold.is_none()
            && self.case.is_none()
            && self.shadow.is_none()
            && self.words.is_none()
            && self.speaker_color.is_none()
            && self.align.is_none()
            && self.position.is_none()
            && self.anchor.is_none()
    }

    pub fn over(&self, cue: &Self) -> Self {
        Self {
            font: cue.font.clone().or_else(|| self.font.clone()),
            size: cue.size.or(self.size),
            color: cue.color.clone().or_else(|| self.color.clone()),
            outline: cue.outline.clone().or_else(|| self.outline.clone()),
            background: cue.background.clone().or_else(|| self.background.clone()),
            margin: cue.margin.or(self.margin),
            bold: cue.bold.or(self.bold),
            case: cue.case.or(self.case),
            shadow: cue.shadow.clone().or_else(|| self.shadow.clone()),
            words: cue.words.clone().or_else(|| self.words.clone()),
            speaker_color: cue.speaker_color.or(self.speaker_color),
            align: cue.align.or(self.align),
            position: cue.position.or(self.position),
            anchor: cue.anchor.or(self.anchor),
        }
    }

    pub fn line_align(&self) -> SubtitleAlign {
        self.align.unwrap_or(SubtitleAlign::Center)
    }

    pub fn for_cue(&self, cue: Option<&Self>) -> Self {
        match cue {
            Some(over) => self.over(over),
            None => self.clone(),
        }
    }

    pub fn paints(&self) -> SpeakerPaint {
        match (self.speaker_color, &self.words) {
            (Some(p), _) => p,
            (None, Some(_)) => SpeakerPaint::Spoken,
            (None, None) => SpeakerPaint::Text,
        }
    }

    pub fn text_fraction(&self) -> f64 {
        self.size.unwrap_or(Self::SIZE)
    }

    pub fn ink(&self) -> [u8; 3] {
        paint(self.color.as_deref(), [255, 255, 255])
    }

    pub fn stroke(&self) -> Option<TextStroke> {
        stroke_of(self.outline.as_ref(), Self::STROKE, [255, 255, 255])
    }

    pub fn backing(&self) -> Option<([u8; 3], f64)> {
        if self
            .background
            .as_ref()
            .is_some_and(SubtitleBackground::is_off)
        {
            return None;
        }
        let (ink, opacity) = self.background.as_ref().map_or(([0, 0, 0], None), |b| {
            (paint(Some(&b.color), [0, 0, 0]), b.opacity)
        });
        let opacity = opacity.unwrap_or(Self::BOX_OPACITY);
        (opacity > 0.0).then_some((ink, opacity))
    }

    pub fn inset(&self) -> f64 {
        self.margin.unwrap_or(0.05)
    }

    pub fn wrap_width(&self, picture_width: f64, picture_height: f64) -> f64 {
        (picture_width * (1.0 - 2.0 * self.inset())).max(self.text_fraction() * picture_height)
    }

    pub fn anchor(&self, place: Place) -> (f64, f64) {
        let (at, above) = match (self.margin, place) {
            (Some(m), Place::Top) => (m, 0.0),
            (Some(m), Place::Bottom) => (1.0 - m, 1.0),
            (_, Place::Middle) => (0.5, 0.5),
            (None, Place::Top) => (0.2, 0.5),
            (None, Place::Bottom) => (0.8, 0.5),
        };
        (at, self.anchor.map_or(above, |a| a.fractions()[1]))
    }

    pub fn anchor_across(&self) -> f64 {
        self.anchor.map_or(0.5, |a| a.fractions()[0])
    }

    pub fn anchor_in(&self, place: Place) -> TitleAnchor {
        TitleAnchor::at([self.anchor_across(), self.anchor(place).1])
    }

    pub fn usual_position(&self, place: Place) -> [f64; 2] {
        [0.5, self.anchor(place).0]
    }

    pub fn block_top(&self, place: Place, picture_height: f64, lines: f64) -> f64 {
        let (at, above) = self.anchor(place);
        picture_height * at - lines * above
    }

    pub fn block_box(
        &self,
        place: Place,
        (picture_w, picture_h): (f64, f64),
        (wrap, widest): (f64, f64),
        lines: f64,
    ) -> (f64, f64) {
        let (at, above) = self.anchor(place);
        let [x, y] = self.position.unwrap_or([0.5, at]);
        let lined = match self.line_align() {
            SubtitleAlign::Left => 0.0,
            SubtitleAlign::Center => 0.5,
            SubtitleAlign::Right => 1.0,
        };
        let point = lined * (wrap - widest) + self.anchor_across() * widest;
        (picture_w * x - point, picture_h * y - lines * above)
    }
}

pub(super) fn paint(hex: Option<&str>, usual: [u8; 3]) -> [u8; 3] {
    hex.and_then(crate::cue_text::rgb).unwrap_or(usual)
}

pub(super) fn stroke_of(
    o: Option<&SubtitleOutline>,
    usual: f64,
    ink: [u8; 3],
) -> Option<TextStroke> {
    let width = o.and_then(|o| o.size).unwrap_or(usual);
    (width > 0.0).then(|| TextStroke {
        ink: paint(o.and_then(|o| o.color.as_deref()), ink),
        width,
        outside: o.and_then(|o| o.outside).unwrap_or(false),
    })
}

pub(super) fn backing_of(b: Option<&SubtitleBackground>) -> Option<([u8; 3], f64)> {
    let b = b.filter(|b| !b.is_off())?;
    Some((
        paint(Some(&b.color), [0, 0, 0]),
        b.opacity.unwrap_or(Title::BOX_OPACITY),
    ))
}

/// A subtitle track: cues shown over the picture, one language or use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "SubtitleTrack")]
pub struct SubtitleTrack<I = SubtitleTrackId> {
    /// `S<N>`, by place: S1 is the one nearest the video.
    pub id: I,
    /// A name shown in the track header and used in exported file names;
    /// `Subtitle N` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its language, as a code such as `en` or `pt-BR`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Shown in the viewer. One subtitle track at a time is.
    pub shown: bool,
    /// Its destination control (ST1, ST2, …) is on. A paste of cues uses it.
    /// Left out when on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub destination: bool,
    pub locked: bool,
    /// How it looks burned in and in an IMSC1 file.
    #[serde(default, skip_serializing_if = "SubtitleStyle::is_empty")]
    pub style: SubtitleStyle,
    /// Sorted by `start`; cues may overlap.
    pub cues: SharedVec<Cue>,
}

/// One word of a cue. `at` is left out when the word has no start frame.
/// `style` is left out when the word keeps the cue's style. A field left
/// out of `style` keeps the cue's style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
pub struct CueWord {
    /// The frame it starts on, counted from the cue's start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    /// Its own style. The whole value is left out when it keeps the cue's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<SubtitleStyle>,
}

impl CueWord {
    pub(crate) fn at(frame: i64) -> Self {
        Self {
            at: Some(frame),
            style: None,
        }
    }

    pub fn from_times(times: &[i64]) -> Vec<Self> {
        times.iter().copied().map(Self::at).collect()
    }
}

/// A cue with the subtitle track it is on: what `edit.copy` returns for
/// cues and `edit.paste` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrackCue {
    pub track: super::SubtitleSlot,
    #[serde(flatten)]
    pub cue: Cue,
}

/// One subtitle: its text over a span of the timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Cue {
    pub id: CueId,
    pub start: i64,
    /// Frames, at least one.
    pub duration: i64,
    /// Its lines, separated by `\n`. `<i>`, `<b>`, `<u>` and `<font
    /// color="#rrggbb">` mark italic, bold, underlined and colored words.
    pub text: String,
    /// Where it shows on the picture: the bottom unless set.
    #[serde(default, skip_serializing_if = "Place::is_bottom")]
    pub place: Place,
    /// Its words, in order. Left out when no word has a start frame or a
    /// style. A word with no `at` has no start frame. A word with no
    /// `style` keeps the cue's style.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<CueWord>,
    /// The person saying it, as `speakers.list` gives them. Create
    /// Subtitles from Audio sets it when it tells the speakers apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    /// Its own color, `#rrggbb`, instead of its speaker's, painted as the
    /// track's `speaker_color` says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Its own style. A field left out keeps the track's style. The whole
    /// value is left out when the cue keeps the track's style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<SubtitleStyle>,
    /// How its picture goes over the frame: position, zoom, rotation, pitch,
    /// yaw, crop and opacity, with their keyframes. The picture is as large
    /// as the frame. Keyframes count frames from the cue's start, and can be
    /// before or after the cue. The whole value is left out when nothing is
    /// changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Shared<Picture>>,
}

/// Where a cue shows on the picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    #[default]
    Bottom,
    Middle,
    Top,
}

impl Place {
    fn is_bottom(&self) -> bool {
        *self == Self::Bottom
    }
}

impl Cue {
    pub fn end(&self) -> i64 {
        self.start + self.duration
    }

    pub fn has_times(&self) -> bool {
        self.words.iter().any(|w| w.at.is_some())
    }

    pub fn times(&self) -> Vec<i64> {
        if self.has_times() {
            self.words.iter().map(|w| w.at.unwrap_or(0)).collect()
        } else {
            Vec::new()
        }
    }

    pub fn move_keys(&mut self, by: i64) {
        self.renumber(&crate::renumber::Moved(by));
    }
}

pub(super) type NamedSubtitleTrack = SubtitleTrack<String>;

impl<I> SubtitleTrack<I> {
    pub fn new(id: I) -> Self {
        Self {
            id,
            name: None,
            language: None,
            shown: false,
            destination: true,
            locked: false,
            style: SubtitleStyle::default(),
            cues: SharedVec::new(),
        }
    }

    pub(super) fn with_id<J>(self, id: J) -> SubtitleTrack<J> {
        SubtitleTrack {
            id,
            name: self.name,
            language: self.language,
            shown: self.shown,
            destination: self.destination,
            locked: self.locked,
            style: self.style,
            cues: self.cues,
        }
    }

    pub fn display_name(&self, at: usize) -> String {
        match &self.name {
            Some(n) if !n.is_empty() => n.clone(),
            _ => format!("Subtitle {}", at + 1),
        }
    }
}

impl SubtitleTrack {
    pub fn place(at: usize) -> String {
        format!("S{}", at + 1)
    }

    fn named(&self, at: usize) -> NamedSubtitleTrack {
        self.clone().with_id(Self::place(at))
    }

    pub(super) fn all_named(tracks: &[Self]) -> Vec<NamedSubtitleTrack> {
        (tracks.iter().enumerate())
            .map(|(at, t)| t.named(at))
            .collect()
    }

    pub fn sort(&mut self) {
        self.cues.sort_by_key(|c| (c.start, c.end()));
    }
}

#[derive(Debug, Clone, Default)]
pub struct Subtitles {
    tracks: SharedVec<SubtitleTrack>,
}

impl Subtitles {
    pub fn insert(&mut self, at: usize, track: SubtitleTrack) {
        self.tracks.insert(at, track);
    }

    pub fn push(&mut self, track: SubtitleTrack) {
        self.insert(self.tracks.len(), track);
    }

    pub fn remove(&mut self, at: usize) -> SubtitleTrack {
        self.tracks.remove(at)
    }

    pub fn clear(&mut self) {
        self.tracks.clear();
    }

    pub fn retain(&mut self, keep: impl FnMut(&SubtitleTrack) -> bool) {
        self.tracks.retain(keep);
    }

    pub fn arrange(&mut self, from: &[usize]) {
        let tracks = from.iter().map(|&at| self.tracks[at].clone());
        self.tracks = tracks.collect::<Vec<_>>().into();
    }

    pub fn index_of(&self, id: SubtitleTrackId) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == id)
    }

    pub fn same(&self, other: &Self) -> bool {
        SharedVec::ptr_eq(&self.tracks, &other.tracks)
    }

    pub(crate) fn bytes_apart(&self, was: &Self) -> usize {
        let cues = |now: &SubtitleTrack, was: &SubtitleTrack| now.cues.bytes_apart(&was.cues);
        self.tracks.bytes_apart_in(&was.tracks, cues)
    }

    pub(super) fn read(
        named: Vec<NamedSubtitleTrack>,
        mut alloc: impl FnMut() -> SubtitleTrackId,
    ) -> vidcut_base::error::Result<Self> {
        let mut out = Self::default();
        for (at, t) in named.into_iter().enumerate() {
            let want = SubtitleTrack::place(at);
            if t.id != want {
                return Err(vidcut_base::error::Error::invalid(format!(
                    "track {} should be {want}",
                    t.id
                )));
            }
            let id = alloc();
            out.push(t.with_id(id));
        }
        Ok(out)
    }
}

impl From<Vec<SubtitleTrack>> for Subtitles {
    fn from(tracks: Vec<SubtitleTrack>) -> Self {
        Self {
            tracks: tracks.into(),
        }
    }
}

impl FromIterator<SubtitleTrack> for Subtitles {
    fn from_iter<T: IntoIterator<Item = SubtitleTrack>>(tracks: T) -> Self {
        let mut out = Self::default();
        for t in tracks {
            out.push(t);
        }
        out
    }
}

impl Deref for Subtitles {
    type Target = [SubtitleTrack];

    fn deref(&self) -> &[SubtitleTrack] {
        &self.tracks
    }
}

impl DerefMut for Subtitles {
    fn deref_mut(&mut self) -> &mut [SubtitleTrack] {
        &mut self.tracks
    }
}

impl PartialEq for Subtitles {
    fn eq(&self, other: &Self) -> bool {
        self.tracks == other.tracks
    }
}

impl Serialize for Subtitles {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        self.tracks.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Subtitles {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Vec::<SubtitleTrack>::deserialize(d).map(Self::from)
    }
}

impl JsonSchema for Subtitles {
    fn inline_schema() -> bool {
        Vec::<SubtitleTrack>::inline_schema()
    }

    fn schema_name() -> Cow<'static, str> {
        Vec::<SubtitleTrack>::schema_name()
    }

    fn schema_id() -> Cow<'static, str> {
        Vec::<SubtitleTrack>::schema_id()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        Vec::<SubtitleTrack>::json_schema(generator)
    }
}

impl Hash for SubtitleStyle {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let SubtitleStyle {
            font,
            size,
            color,
            outline,
            background,
            margin,
            bold,
            case,
            shadow,
            words,
            speaker_color,
            align,
            position,
            anchor,
        } = self;
        (font, floats_bits(*size), color, outline, background).hash(h);
        (
            floats_bits(*margin),
            bold,
            case,
            shadow,
            words,
            speaker_color,
            align,
            pair_bits(*position),
            anchor,
        )
            .hash(h);
    }
}

impl Eq for SubtitleStyle {}

impl Hash for SubtitleOutline {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let SubtitleOutline {
            color,
            size,
            outside,
        } = self;
        (color, floats_bits(*size), outside).hash(h);
    }
}

impl Eq for SubtitleOutline {}

impl Hash for SubtitleBackground {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let SubtitleBackground {
            color,
            opacity,
            off,
        } = self;
        (color, floats_bits(*opacity), off).hash(h);
    }
}

impl Eq for SubtitleBackground {}

impl Hash for SubtitleWords {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let SubtitleWords { show, color, pop } = self;
        (show, color, floats_bits(*pop)).hash(h);
    }
}

impl Eq for SubtitleWords {}
