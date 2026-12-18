use vidcut_project::cue_text::{self as text, Dialect};
use vidcut_project::model::{Place, SubtitleStyle};
use vidcut_project::subtitles::{Read, Timed, ass_tag, clock, marked};

pub(crate) fn time(s: &str) -> Option<f64> {
    let s = s.trim();
    let (hms, frac) = match s.rfind([',', '.']) {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, ""),
    };
    let parts: Vec<&str> = hms.split(':').collect();
    let nums: Option<Vec<f64>> = parts
        .iter()
        .map(|p| {
            let p = p.trim();
            (!p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
                .then(|| p.parse::<f64>().ok())
                .flatten()
        })
        .collect();
    let nums = nums?;
    let secs = match nums.as_slice() {
        [h, m, s] => h * 3600.0 + m * 60.0 + s,
        [m, s] => m * 60.0 + s,
        _ => return None,
    };
    if !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let frac = if frac.is_empty() {
        0.0
    } else {
        frac.parse::<f64>().ok()? / 10f64.powi(frac.len() as i32)
    };
    Some(secs + frac)
}

pub(crate) fn timing(line: &str) -> Option<(f64, f64)> {
    let (a, b) = line.split_once("-->")?;
    let b = b.split_whitespace().next()?;
    Some((time(a)?, time(b)?))
}

fn is_index(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && t.chars().all(|c| c.is_ascii_digit())
}

enum Speaker {
    None,
    Pending,
    Named(Option<String>),
}

struct Pending<'a> {
    line: usize,
    start: f64,
    end: f64,
    speaker: Speaker,
    place: Option<Place>,
    lines: Vec<&'a str>,
}

pub(crate) fn read(source: &str) -> Read {
    read_lines(source, false)
}

pub(crate) fn read_extended(source: &str) -> Read {
    read_lines(source, true)
}

fn finish_cue(c: Option<Pending<'_>>, cues: &mut Vec<Timed>, warnings: &mut Vec<String>) {
    let Some(p) = c else {
        return;
    };
    let (body, place) = text::markup(&p.lines.join("\n"), Dialect::Srt, &[]);
    let cleaned = text::clean(&body)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let speaker = match p.speaker {
        Speaker::Named(name) => name,
        Speaker::None | Speaker::Pending => None,
    };
    if cleaned.is_empty() {
        if speaker.is_some() {
            warnings.push(format!(
                "line {}: cue has only a speaker line and no text, left out",
                p.line
            ));
        }
        return;
    }
    cues.push(Timed {
        start: p.start,
        end: p.end,
        text: cleaned,
        place: place.or(p.place).unwrap_or_default(),
        speaker,
        ..Timed::default()
    });
}

fn read_lines(source: &str, extended: bool) -> Read {
    let lines: Vec<&str> = source.lines().collect();
    let mut cues = Vec::new();
    let mut warnings = Vec::new();
    let mut current: Option<Pending<'_>> = None;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let next_is_timing = lines.get(i + 1).and_then(|l| timing(l)).is_some();
        if is_index(line) && next_is_timing {
            finish_cue(current.take(), &mut cues, &mut warnings);
            i += 1;
            continue;
        }
        if let Some((start, end)) = timing(line) {
            finish_cue(current.take(), &mut cues, &mut warnings);
            current = Some(Pending {
                line: i + 1,
                start,
                end,
                speaker: if extended {
                    Speaker::Pending
                } else {
                    Speaker::None
                },
                place: None,
                lines: Vec::new(),
            });
            i += 1;
            continue;
        }
        match current.as_mut() {
            Some(p) if matches!(p.speaker, Speaker::Pending) => {
                let (marked, place) = text::markup(line, Dialect::Srt, &[]);
                let plain = text::plain(&marked);
                let name = plain.trim();
                p.speaker = Speaker::Named((!name.is_empty()).then(|| name.to_string()));
                p.place = place;
            }
            Some(_) if line.trim().is_empty() => {
                if extended {
                    finish_cue(current.take(), &mut cues, &mut warnings);
                }
            }
            Some(p) => p.lines.push(line),
            None if !line.trim().is_empty() => {
                warnings.push(format!("line {}: text outside a cue, left out", i + 1));
            }
            None => {}
        }
        i += 1;
    }
    finish_cue(current.take(), &mut cues, &mut warnings);
    Read {
        cues,
        warnings,
        language: None,
    }
}

pub(crate) fn write(cues: &[Timed], positions: bool, style: &SubtitleStyle) -> String {
    let mut out = String::new();
    for (n, c) in cues.iter().enumerate() {
        let look = style.for_cue(c.style.as_ref());
        let prefix = match positions {
            true => ass_tag(c.place).unwrap_or(""),
            false => "",
        };
        out.push_str(&format!(
            "{}\r\n{} --> {}\r\n{prefix}{}\r\n\r\n",
            n + 1,
            clock(c.start, ','),
            clock(c.end, ','),
            marked(&c.text, &look, &c.word_styles).replace('\n', "\r\n")
        ));
    }
    out
}
