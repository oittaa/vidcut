mod languages;
mod spoken;
mod srt;
mod ttml;
mod vtt;

use std::path::Path;

use crate::error::{Error, Result};
use crate::model::{Place, SubtitleFileFormat, SubtitleStyle};
use crate::request::SubtitleFormat;

use crate::cue_text as text;
pub use crate::cue_text::{Encoding, Tag, Token, color, plain, rgb, tokens};
pub use languages::three_letter;
pub use spoken::{
    HIGHLIGHT, POP_SECS, Piece, Shown, cased, cased_markup, marked, parts, pieces, shown,
};
pub use vtt::settings as vtt_settings;

#[derive(Debug, Clone, PartialEq)]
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

pub(crate) fn close(a: [f64; 2], b: [f64; 2]) -> bool {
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

pub fn format_of(path: &Path) -> Option<SubtitleFormat> {
    match read_format(path)? {
        SubtitleFileFormat::Srt => Some(SubtitleFormat::Srt),
        SubtitleFileFormat::Srtx => None,
        SubtitleFileFormat::Vtt => Some(SubtitleFormat::Vtt),
        SubtitleFileFormat::Ttml => Some(SubtitleFormat::Ttml),
    }
}

pub fn read_format(path: &Path) -> Option<SubtitleFileFormat> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "srt" => Some(SubtitleFileFormat::Srt),
        "srtx" => Some(SubtitleFileFormat::Srtx),
        "vtt" | "webvtt" => Some(SubtitleFileFormat::Vtt),
        "ttml" | "dfxp" | "xml" => Some(SubtitleFileFormat::Ttml),
        _ => None,
    }
}

pub fn extension(format: SubtitleFormat) -> &'static str {
    read_extension(match format {
        SubtitleFormat::Srt => SubtitleFileFormat::Srt,
        SubtitleFormat::Vtt => SubtitleFileFormat::Vtt,
        SubtitleFormat::Ttml => SubtitleFileFormat::Ttml,
    })
}

pub fn read_extension(format: SubtitleFileFormat) -> &'static str {
    match format {
        SubtitleFileFormat::Srt => "srt",
        SubtitleFileFormat::Srtx => "srtx",
        SubtitleFileFormat::Vtt => "vtt",
        SubtitleFileFormat::Ttml => "ttml",
    }
}

pub fn sniff(source: &str) -> Option<SubtitleFileFormat> {
    let head = source.trim_start();
    if head.starts_with("WEBVTT") {
        Some(SubtitleFileFormat::Vtt)
    } else if head.starts_with('<') {
        Some(SubtitleFileFormat::Ttml)
    } else if head.lines().take(4).any(|l| l.contains("-->")) {
        Some(SubtitleFileFormat::Srt)
    } else {
        None
    }
}

pub fn is_file(path: &Path) -> bool {
    read_format(path).is_some()
}

pub fn pool_item(
    bytes: &[u8],
    path: &Path,
) -> Result<(crate::model::MediaInfo, crate::model::SubtitleFile)> {
    let (read, format, encoding) = parse(bytes, path)?;
    let first = read
        .cues
        .iter()
        .min_by(|a, b| a.start.total_cmp(&b.start))
        .ok_or_else(|| Error::invalid(format!("{}: no cues", path.display())))?;
    let end = read.cues.iter().map(|c| c.end).fold(first.end, f64::max);
    let info = crate::model::MediaInfo {
        format: read_extension(format).to_string(),
        duration: end,
        start_time: first.start,
        video: None,
        audio: Vec::new(),
        timecode: None,
    };
    let file = crate::model::SubtitleFile {
        format,
        encoding: encoding.name().to_string(),
        cues: read.cues.len(),
        language: read.language.clone(),
        first: plain(&first.text),
        warnings: read.warnings.clone(),
    };
    Ok((info, file))
}

pub fn parse(bytes: &[u8], path: &Path) -> Result<(Read, SubtitleFileFormat, Encoding)> {
    let (source, encoding) = text::decode(bytes);
    let format = match (sniff(&source), read_format(path)) {
        (Some(SubtitleFileFormat::Srt), Some(SubtitleFileFormat::Srtx)) => SubtitleFileFormat::Srtx,
        (Some(f), _) | (None, Some(f)) => f,
        (None, None) => {
            return Err(Error::invalid(format!(
                "{}: not a subtitle file vidcut reads (SRT, SRTX, WebVTT, TTML)",
                path.display()
            )));
        }
    };
    let mut read = match format {
        SubtitleFileFormat::Srt => srt::read(&source),
        SubtitleFileFormat::Srtx => srt::read_extended(&source),
        SubtitleFileFormat::Vtt => vtt::read(&source)?,
        SubtitleFileFormat::Ttml => ttml::read(&source)?,
    };
    read.cues.retain(|c| !c.text.trim().is_empty());
    Ok((read, format, encoding))
}

pub struct Writing<'a> {
    pub language: Option<&'a str>,
    pub frame_rate: Option<f64>,
    pub positions: bool,
    pub style: &'a SubtitleStyle,
    pub timeline_height: u32,
}

pub struct Written {
    pub text: String,
    pub warnings: Vec<String>,
}

pub fn write(cues: &[Timed], format: SubtitleFormat, how: &Writing) -> Written {
    let (text, warnings) = match format {
        SubtitleFormat::Srt => (srt::write(cues, how.positions, how.style), Vec::new()),
        SubtitleFormat::Vtt => (vtt::write(cues, how.style), Vec::new()),
        SubtitleFormat::Ttml => ttml::write(
            cues,
            how.language,
            how.frame_rate,
            how.style,
            how.timeline_height,
        ),
    };
    Written { text, warnings }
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

pub fn origin(p: &crate::model::Project) -> f64 {
    p.start_tc() as f64 / p.fps().as_f64()
}

pub struct Beside {
    pub path: std::path::PathBuf,
    pub track: String,
    pub cues: usize,
    pub text: String,
    pub warnings: Vec<String>,
}

pub fn beside(
    p: &crate::model::Project,
    output: &Path,
    range: (i64, i64),
    tracks: Option<&[String]>,
    format: Option<SubtitleFormat>,
    timeline: bool,
) -> Result<Vec<Beside>> {
    let format = format.unwrap_or(SubtitleFormat::Srt);
    let chosen: Vec<usize> = match tracks {
        Some(ids) => ids
            .iter()
            .map(|id| {
                p.subtitle_index(id)
                    .ok_or_else(|| Error::not_found(format!("no subtitle track {id}")))
            })
            .collect::<Result<_>>()?,
        None if timeline => (0..p.subtitles.len())
            .filter(|&i| !p.subtitles[i].cues.is_empty())
            .collect(),
        None => Vec::new(),
    };
    let stem = output
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = output.parent().unwrap_or(Path::new(""));
    let several = chosen.len() > 1;
    let mut out: Vec<Beside> = Vec::new();
    for ti in chosen {
        let t = &p.subtitles[ti];
        let tag = match (&t.language, several) {
            (Some(l), _) => Some(l.clone()),
            (None, true) => Some(t.display_name()),
            (None, false) => None,
        };
        let ext = extension(format);
        let mut name = match &tag {
            Some(tag) => format!("{stem}.{tag}.{ext}"),
            None => format!("{stem}.{ext}"),
        };
        if out.iter().any(|b| b.path == dir.join(&name)) {
            name = format!("{stem}.{}.{ext}", t.id);
        }
        let cues = crate::ops::subtitles::collect(p, ti, range, timeline);
        let written = write(
            &cues,
            format,
            &Writing {
                language: t.language.as_deref(),
                frame_rate: Some(p.fps().as_f64()),
                positions: !timeline,
                style: &t.style,
                timeline_height: p.height(),
            },
        );
        out.push(Beside {
            path: dir.join(name),
            track: t.id.clone(),
            cues: cues.len(),
            text: written.text,
            warnings: written.warnings,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::{format_of, is_file, parse, pool_item};
    use crate::model::{Place, SubtitleFileFormat};
    use crate::ops::subtitles::import;
    use crate::test_support::Fixture;

    #[test]
    fn srtx_reads_first_line_as_speaker_and_rest_as_text() {
        let raw = "1\n00:00:01,000 --> 00:00:03,000\nSpeaker 1\nLine one\nLine two\n\n";
        let (read, format, _) = parse(raw.as_bytes(), Path::new("show.srtx")).unwrap();
        assert_eq!(format, SubtitleFileFormat::Srtx);
        assert_eq!(read.cues.len(), 1);
        assert_eq!(read.cues[0].start, 1.0);
        assert_eq!(read.cues[0].end, 3.0);
        assert_eq!(read.cues[0].speaker.as_deref(), Some("Speaker 1"));
        assert_eq!(read.cues[0].text, "Line one\nLine two");
    }

    #[test]
    fn srtx_consumes_a_blank_or_whitespace_speaker_line() {
        let raw = "1\n00:00:01,000 --> 00:00:02,000\n\nHello\n\n\
                   2\n00:00:03,000 --> 00:00:04,000\n   \nWorld\n";
        let (read, _, _) = parse(raw.as_bytes(), Path::new("a.srtx")).unwrap();
        let got: Vec<(Option<&str>, &str)> = read
            .cues
            .iter()
            .map(|c| (c.speaker.as_deref(), c.text.as_str()))
            .collect();
        assert_eq!(got, vec![(None, "Hello"), (None, "World")]);
    }

    #[test]
    fn srtx_leaves_out_and_warns_for_a_cue_with_only_a_speaker_line() {
        let raw = "1\n00:00:01,000 --> 00:00:02,000\nSpeaker 1\n\n\
                   2\n00:00:03,000 --> 00:00:04,000\nSpeaker 2\nHello\n";
        let (read, _, _) = parse(raw.as_bytes(), Path::new("a.srtx")).unwrap();
        assert_eq!(read.cues.len(), 1);
        assert_eq!(read.cues[0].speaker.as_deref(), Some("Speaker 2"));
        assert_eq!(read.cues[0].text, "Hello");
        assert_eq!(
            read.warnings,
            vec!["line 2: cue has only a speaker line and no text, left out"]
        );
    }

    #[test]
    fn srtx_ends_a_cue_on_the_second_blank_line_after_timecode() {
        let raw = "1\n00:00:01,000 --> 00:00:02,000\n\n\nStray\n";
        let (read, _, _) = parse(raw.as_bytes(), Path::new("a.srtx")).unwrap();
        assert!(read.cues.is_empty());
        assert_eq!(read.warnings, vec!["line 5: text outside a cue, left out"]);
    }

    #[test]
    fn srtx_reads_uppercase_extension() {
        let raw = "1\n00:00:01,000 --> 00:00:02,500\nNikki\nHello\n";
        let (read, format, _) = parse(raw.as_bytes(), Path::new("SHOW.SRTX")).unwrap();
        assert_eq!(format, SubtitleFileFormat::Srtx);
        assert_eq!(read.cues[0].speaker.as_deref(), Some("Nikki"));
        assert_eq!(read.cues[0].text, "Hello");
    }

    #[test]
    fn srtx_keeps_markup_in_cue_text() {
        let raw = "1\n00:00:01,000 --> 00:00:02,500\nNikki\n<i>Hi</i>\n";
        let (read, _, _) = parse(raw.as_bytes(), Path::new("a.srtx")).unwrap();
        assert_eq!(read.cues[0].text, "<i>Hi</i>");
    }

    #[test]
    fn srtx_reads_ass_place_in_cue_text() {
        let raw = "1\n00:00:01,000 --> 00:00:02,500\nNikki\n{\\an8}Hi\n";
        let (read, _, _) = parse(raw.as_bytes(), Path::new("a.srtx")).unwrap();
        assert_eq!(read.cues[0].text, "Hi");
        assert_eq!(read.cues[0].place, Place::Top);
    }

    #[test]
    fn srtx_strips_markup_from_the_speaker_line() {
        let raw = "1\n00:00:01,000 --> 00:00:02,500\n<i>Nikki</i>\nHi\n";
        let (read, _, _) = parse(raw.as_bytes(), Path::new("a.srtx")).unwrap();
        assert_eq!(read.cues[0].speaker.as_deref(), Some("Nikki"));
    }

    #[test]
    fn srtx_reads_ass_place_from_the_speaker_line() {
        let raw = "1\n00:00:01,000 --> 00:00:02,500\n{\\an8}Nikki\nHi\n";
        let (read, _, _) = parse(raw.as_bytes(), Path::new("a.srtx")).unwrap();
        assert_eq!(read.cues[0].speaker.as_deref(), Some("Nikki"));
        assert_eq!(read.cues[0].place, Place::Top);
    }

    #[test]
    fn srtx_is_a_subtitle_file_but_not_an_export_format() {
        assert!(is_file(Path::new("a.srtx")));
        assert!(is_file(Path::new("A.SRTX")));
        assert_eq!(format_of(Path::new("a.srtx")), None);
    }

    #[test]
    fn srtx_pool_item_reports_srtx_format_and_first_cue() {
        let raw = "1\n00:00:01,000 --> 00:00:02,000\nNikki\nHello there\n";
        let (info, file) = pool_item(raw.as_bytes(), Path::new("talk.srtx")).unwrap();
        assert_eq!(info.format, "srtx");
        assert_eq!(file.format, SubtitleFileFormat::Srtx);
        assert_eq!(file.first, "Hello there");
    }

    #[test]
    fn importing_srtx_sets_each_cues_speaker() {
        let raw = "1\n00:00:01,000 --> 00:00:02,000\nNikki\nHello there\n";
        let (read, _, _) = parse(raw.as_bytes(), Path::new("talk.srtx")).unwrap();
        let mut p = Fixture::new(&[]).editor.project().clone();
        import(&mut p, read, None, None, None, None).unwrap();
        assert_eq!(p.subtitles[0].cues[0].speaker.as_deref(), Some("Nikki"));
        assert_eq!(p.subtitles[0].cues[0].text, "Hello there");
    }

    #[test]
    fn exporting_to_an_srtx_path_without_format_is_refused() {
        let mut f = Fixture::new(&[]);
        f.ok(json!({
            "method": "subtitles.add",
            "params": {"text": "Hi", "at": "0f", "duration": "25f"}
        }));
        let e = f.err(json!({
            "method": "subtitles.export",
            "params": {"out": "out.srtx"}
        }));
        assert_eq!(
            e.message,
            "out.srtx: name a format (srt, vtt, ttml) or use one of their extensions"
        );
    }
}
