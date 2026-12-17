use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_base::error::{Error, Result};
use vidcut_project::model::{
    LetterCase, SubtitleBackground, SubtitleOutline, SubtitleStyle, SubtitleWords, TextStroke,
    Title, TitleAlign, TitleAnchor, TitleKind, TitleShadow, TitleStyle, WordsShow,
};

/// What a look styles: a subtitle track, or a title.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LookKind {
    Subtitles,
    Titles,
}

impl LookKind {
    pub const ALL: [Self; 2] = [Self::Subtitles, Self::Titles];

    pub fn folder(self) -> &'static str {
        match self {
            Self::Subtitles => "subtitles",
            Self::Titles => "titles",
        }
    }
}

/// A subtitle track's look: its style, and how Create Subtitles from Audio
/// lays out the cues it makes with it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubtitleLook {
    /// Characters per line, 1 to 60. Usual: 42.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chars: Option<u32>,
    /// Lines per cue: 1 or 2. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<u32>,
    /// The track's style, as `track.set` takes it.
    #[serde(default, skip_serializing_if = "SubtitleStyle::is_empty")]
    pub style: SubtitleStyle,
}

impl SubtitleLook {
    pub const CHARS: u32 = 42;
    pub const LINES: u32 = 1;

    pub fn chars(&self) -> u32 {
        self.chars.unwrap_or(Self::CHARS)
    }

    pub fn lines(&self) -> u32 {
        self.lines.unwrap_or(Self::LINES)
    }
}

/// A title's look: all of a title but its text, as `titles.add` takes it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TitleLook {
    /// `text`, `lower_third` or `scroll`. Usual: `text`.
    #[serde(default, skip_serializing_if = "TitleKind::is_text")]
    pub kind: TitleKind,
    /// How it lines up: `left`, `middle` or `right`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<TitleAlign>,
    /// The point of a title's text that goes to its position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<TitleAnchor>,
    /// `[x, y]` as fractions of the picture. Usual: the kind's place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 2]>,
    /// `[x, y]` across and down, each from 1/4 to 4. Usual: `[1, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<[f64; 2]>,
    /// Degrees turned counterclockwise. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    /// The opacity of the clip's Composite, from 0 to 1. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    #[serde(default, skip_serializing_if = "TitleStyle::is_empty")]
    pub style: TitleStyle,
}

impl TitleLook {
    pub fn of(t: &Title, opacity: Option<f64>) -> Self {
        Self {
            kind: t.kind,
            align: t.align,
            anchor: t.anchor,
            position: t.position,
            zoom: t.zoom,
            rotation: t.rotation,
            opacity: opacity.filter(|o| *o != 1.0),
            style: t.style.clone(),
        }
    }

    pub fn on(&self, text: &str) -> Title {
        Title {
            kind: self.kind,
            align: self.align,
            anchor: self.anchor,
            style: self.style.clone(),
            position: self.position,
            zoom: self.zoom,
            rotation: self.rotation,
            ..Title::new(text)
        }
    }
}

/// A look's content: a subtitle track's or a title's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Styled {
    Subtitles(SubtitleLook),
    Titles(TitleLook),
}

impl Styled {
    pub fn kind(&self) -> LookKind {
        match self {
            Self::Subtitles(_) => LookKind::Subtitles,
            Self::Titles(_) => LookKind::Titles,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub name: String,
    pub description: &'static str,
    pub built_in: bool,
    pub styled: Styled,
}

impl Look {
    pub fn json(&self) -> serde_json::Value {
        let mut v = serde_json::json!({
            "name": self.name,
            "kind": self.styled.kind(),
            "built_in": self.built_in,
        });
        if !self.description.is_empty() {
            v["description"] = self.description.into();
        }
        let (key, look) = match &self.styled {
            Styled::Subtitles(l) => ("subtitles", serde_json::to_value(l)),
            Styled::Titles(l) => ("titles", serde_json::to_value(l)),
        };
        v[key] = look.unwrap_or_default();
        v
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    pub path: PathBuf,
    pub name: String,
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Listing {
    pub looks: Vec<Look>,
    pub refused: Vec<Refused>,
}

pub fn dir() -> PathBuf {
    vidcut_system::dirs::config().join("looks")
}

fn subtitle(name: &str, description: &'static str, look: SubtitleLook) -> Look {
    Look {
        name: name.into(),
        description,
        built_in: true,
        styled: Styled::Subtitles(look),
    }
}

fn title(name: &str, description: &'static str, look: TitleLook) -> Look {
    Look {
        name: name.into(),
        description,
        built_in: true,
        styled: Styled::Titles(look),
    }
}

fn spoken(size: f64, show: WordsShow, pop: Option<f64>, upper: bool) -> SubtitleStyle {
    SubtitleStyle {
        size: Some(size),
        outline: Some(SubtitleOutline {
            color: Some("#000000".into()),
            size: Some((0.16 * size * 1080.0).min(TextStroke::MOST)),
            outside: Some(true),
        }),
        background: boxed("#000000", 0.0),
        margin: Some(0.15),
        bold: Some(true),
        case: upper.then_some(LetterCase::Upper),
        shadow: shade(0.75, [0.003, 0.005], 20.0),
        words: Some(SubtitleWords {
            show: Some(show),
            color: None,
            pop,
        }),
        ..SubtitleStyle::default()
    }
}

fn laid(chars: u32, style: SubtitleStyle) -> SubtitleLook {
    SubtitleLook {
        chars: Some(chars),
        lines: Some(1),
        style,
    }
}

fn bare() -> Option<SubtitleOutline> {
    Some(SubtitleOutline {
        color: None,
        size: Some(0.0),
        outside: None,
    })
}

fn shade(opacity: f64, offset: [f64; 2], blur: f64) -> Option<TitleShadow> {
    Some(TitleShadow {
        color: None,
        opacity: Some(opacity),
        offset: Some(offset),
        blur: Some(blur),
        off: None,
    })
}

fn boxed(color: &str, opacity: f64) -> Option<SubtitleBackground> {
    Some(SubtitleBackground {
        color: color.into(),
        opacity: Some(opacity),
        off: None,
    })
}

pub fn built_in(kind: LookKind) -> Vec<Look> {
    match kind {
        LookKind::Subtitles => vec![
            subtitle("Plain", "The usual style", SubtitleLook::default()),
            subtitle(
                "Pop",
                "The spoken word yellow and popping, in bold capitals",
                laid(20, spoken(0.075, WordsShow::Highlight, Some(1.25), true)),
            ),
            subtitle(
                "Highlight",
                "The spoken word yellow",
                laid(32, spoken(0.065, WordsShow::Highlight, None, false)),
            ),
            subtitle(
                "Reveal",
                "Each word shown as it is spoken",
                laid(32, spoken(0.065, WordsShow::Reveal, None, false)),
            ),
            subtitle(
                "Word",
                "Only the spoken word, large",
                laid(20, spoken(0.1, WordsShow::Word, Some(1.15), true)),
            ),
        ],
        LookKind::Titles => vec![
            title("Plain", "The usual title", TitleLook::default()),
            title(
                "Headline",
                "Large white words with a deep, soft shadow",
                TitleLook {
                    style: TitleStyle {
                        size: Some(0.12),
                        outline: bare(),
                        shadow: shade(1.0, [0.005, 0.009], 30.0),
                        ..TitleStyle::default()
                    },
                    ..TitleLook::default()
                },
            ),
            title(
                "Callout",
                "Large yellow words with a thick outline",
                TitleLook {
                    style: TitleStyle {
                        size: Some(0.11),
                        color: Some("#ffd400".into()),
                        outline: Some(SubtitleOutline {
                            color: None,
                            size: Some(TextStroke::MOST),
                            outside: Some(true),
                        }),
                        shadow: shade(0.8, [0.004, 0.007], 15.0),
                        ..TitleStyle::default()
                    },
                    ..TitleLook::default()
                },
            ),
            title(
                "Caption",
                "Words on a dark box, low in the picture",
                TitleLook {
                    position: Some([0.5, 0.82]),
                    style: TitleStyle {
                        size: Some(0.055),
                        outline: bare(),
                        background: boxed("#000000", 0.6),
                        ..TitleStyle::default()
                    },
                    ..TitleLook::default()
                },
            ),
            title(
                "News",
                "A lower third on a blue bar",
                TitleLook {
                    kind: TitleKind::LowerThird,
                    style: TitleStyle {
                        size: Some(0.05),
                        outline: bare(),
                        background: boxed("#0b5cad", 0.92),
                        ..TitleStyle::default()
                    },
                    ..TitleLook::default()
                },
            ),
            title(
                "Soft",
                "A lower third with a soft shadow",
                TitleLook {
                    kind: TitleKind::LowerThird,
                    style: TitleStyle {
                        size: Some(0.055),
                        outline: bare(),
                        shadow: shade(1.0, [0.0025, 0.004], 15.0),
                        ..TitleStyle::default()
                    },
                    ..TitleLook::default()
                },
            ),
        ],
    }
}

fn reserved(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix)
            .is_some_and(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9'))
    };
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT")
}

pub fn checked_name(what: &str, name: &str) -> Result<String> {
    let n = name.trim();
    let ok = !n.is_empty()
        && !n.starts_with('.')
        && !n.ends_with('.')
        && !n.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        && !reserved(n);
    if ok {
        Ok(n.to_string())
    } else {
        Err(Error::usage(format!(
            "{what} name {name:?}: without / \\ : * ? \" < > |, \
             not starting or ending with a dot"
        )))
    }
}

pub fn parse_toml(text: &str, kind: LookKind) -> std::result::Result<Styled, String> {
    match kind {
        LookKind::Subtitles => Ok(Styled::Subtitles(
            toml::from_str(text).map_err(|e| e.message().to_string())?,
        )),
        LookKind::Titles => Ok(Styled::Titles(
            toml::from_str(text).map_err(|e| e.message().to_string())?,
        )),
    }
}

pub fn format_toml(styled: &Styled) -> Result<String> {
    match styled {
        Styled::Subtitles(l) => toml::to_string(l),
        Styled::Titles(l) => toml::to_string(l),
    }
    .map_err(|e| Error::internal(e.to_string()))
}
