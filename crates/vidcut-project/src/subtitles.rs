mod languages;
mod spoken;

use crate::model::{Place, SubtitleStyle};

use crate::cue_text as text;
pub use crate::cue_text::{Encoding, Tag, Token, color, plain, rgb, tokens};
pub use languages::three_letter;
pub use spoken::{Piece, Shown, cased, cased_markup, marked, parts, pieces, shown};
pub use vtt::settings as vtt_settings;

pub mod vtt {
    use crate::model::{Place, SubtitleStyle};

    fn percent(v: f64) -> String {
        let p = v * 100.0;
        let s = format!("{p:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }

    pub fn settings(place: Place, look: &SubtitleStyle) -> String {
        let (at, above) = look.anchor(place);
        let [x, y] = match (look.position, look.anchor) {
            (Some(p), _) => p,
            (None, Some(_)) => [0.5, at],
            (None, None) => {
                return match place {
                    Place::Top => "line:0".into(),
                    Place::Middle => "line:50%,center".into(),
                    Place::Bottom => String::new(),
                };
            }
        };
        let edge = match above {
            a if a <= 0.0 => "",
            a if a >= 1.0 => ",end",
            _ => ",center",
        };
        let (side, align) = match look.anchor_across() {
            a if a <= 0.0 => (",line-left", " align:left"),
            a if a >= 1.0 => (",line-right", " align:right"),
            _ => ("", ""),
        };
        format!(
            "position:{}%{side} line:{}%{edge}{align}",
            percent(x),
            percent(y)
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Timed {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub place: Place,
    pub words: Vec<f64>,
    pub speaker: Option<String>,
    pub style: Option<SubtitleStyle>,
    pub word_styles: Vec<Option<SubtitleStyle>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Read {
    pub cues: Vec<Timed>,
    pub warnings: Vec<String>,
    pub language: Option<String>,
}

const CLOSE: f64 = 0.001;

pub fn close(a: [f64; 2], b: [f64; 2]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < CLOSE)
}

pub fn clock(secs: f64, separator: char) -> String {
    let ms = (secs.max(0.0) * 1000.0).round() as i64;
    format!(
        "{:02}:{:02}:{:02}{separator}{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

pub fn ass_tag(place: Place) -> Option<&'static str> {
    match place {
        Place::Bottom => None,
        Place::Middle => Some("{\\an5}"),
        Place::Top => Some("{\\an8}"),
    }
}

pub fn normalize(text: &str) -> String {
    let lines: Vec<String> = text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .map(String::from)
        .collect();
    self::text::render(&self::text::tokens(&lines.join("\n")))
}

pub fn words(text: &str) -> Vec<String> {
    plain(text).split_whitespace().map(String::from).collect()
}

pub fn spread_words(text: &str, duration: i64) -> Vec<i64> {
    let words = words(text);
    let total: usize = words.iter().map(|w| w.chars().count() + 1).sum();
    let mut before = 0;
    words
        .iter()
        .map(|w| {
            let at = (before as f64 / total.max(1) as f64 * duration as f64).floor() as i64;
            before += w.chars().count() + 1;
            at.clamp(0, (duration - 1).max(0))
        })
        .collect()
}

pub fn fill_times(known: &[Option<f64>], weights: &[f64], start: f64, end: f64) -> Vec<f64> {
    let n = known.len();
    let mut at = vec![0.0; n + 1];
    for i in 0..n {
        at[i + 1] = at[i] + weights.get(i).copied().unwrap_or(1.0).max(0.0);
    }
    let mut out: Vec<f64> = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        if let Some(t) = known[i] {
            out.push(t);
            i += 1;
            continue;
        }
        let j = (i..n).find(|&k| known[k].is_some()).unwrap_or(n);
        let (t0, w0) = match i.checked_sub(1) {
            Some(b) => (out[b], at[b]),
            None => (start, 0.0),
        };
        let (t1, w1) = match known.get(j).copied().flatten() {
            Some(t) => (t, at[j]),
            None => (end, at[n]),
        };
        for &w in &at[i..j] {
            let share = if w1 > w0 { (w - w0) / (w1 - w0) } else { 0.0 };
            out.push(t0 + share * (t1 - t0));
        }
        i = j;
    }
    let mut last = f64::MIN;
    for t in &mut out {
        last = t.max(last);
        *t = last;
    }
    out
}
