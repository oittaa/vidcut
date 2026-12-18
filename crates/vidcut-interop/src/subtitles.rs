mod srt;
mod ttml;
mod vtt;

use std::path::Path;

use vidcut_base::error::{Error, Result};
use vidcut_project::cue_text::{self as text, Encoding, plain};
use vidcut_project::model::{
    MediaInfo, Project, SheetId, SubtitleFile, SubtitleFileFormat, SubtitleStyle, SubtitleTrack,
    SubtitleTrackId,
};
use vidcut_project::speech::SubtitleFormat;
use vidcut_project::subtitles::{Read, Timed};

pub fn format_of(path: &Path) -> Option<SubtitleFormat> {
    match read_format(path)? {
        SubtitleFileFormat::Srt => Some(SubtitleFormat::Srt),
        SubtitleFileFormat::Srtx => None,
        SubtitleFileFormat::Vtt => Some(SubtitleFormat::Vtt),
        SubtitleFileFormat::Ttml => Some(SubtitleFormat::Ttml),
    }
}

fn read_format(path: &Path) -> Option<SubtitleFileFormat> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "srt" => Some(SubtitleFileFormat::Srt),
        "srtx" => Some(SubtitleFileFormat::Srtx),
        "vtt" | "webvtt" => Some(SubtitleFileFormat::Vtt),
        "ttml" | "dfxp" | "xml" => Some(SubtitleFileFormat::Ttml),
        _ => None,
    }
}

fn extension(format: SubtitleFormat) -> &'static str {
    read_extension(match format {
        SubtitleFormat::Srt => SubtitleFileFormat::Srt,
        SubtitleFormat::Vtt => SubtitleFileFormat::Vtt,
        SubtitleFormat::Ttml => SubtitleFileFormat::Ttml,
    })
}

fn read_extension(format: SubtitleFileFormat) -> &'static str {
    match format {
        SubtitleFileFormat::Srt => "srt",
        SubtitleFileFormat::Srtx => "srtx",
        SubtitleFileFormat::Vtt => "vtt",
        SubtitleFileFormat::Ttml => "ttml",
    }
}

fn sniff(source: &str) -> Option<SubtitleFileFormat> {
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

pub fn pool_item(bytes: &[u8], path: &Path) -> Result<(MediaInfo, SubtitleFile)> {
    let (read, format, encoding) = parse(bytes, path)?;
    let first = read
        .cues
        .iter()
        .min_by(|a, b| a.start.total_cmp(&b.start))
        .ok_or_else(|| Error::invalid(format!("{}: no cues", path.display())))?;
    let end = read.cues.iter().map(|c| c.end).fold(first.end, f64::max);
    let info = MediaInfo {
        format: read_extension(format).to_string(),
        duration: end,
        start_time: first.start,
        ..MediaInfo::default()
    };
    let file = SubtitleFile {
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

fn origin(p: &Project) -> f64 {
    p.start_tc() as f64 / p.fps().as_f64()
}

pub fn collect(
    p: &Project,
    sheet_id: &SheetId,
    ti: usize,
    range: (i64, i64),
    timecode: bool,
) -> Vec<Timed> {
    let fps = p.fps().as_f64();
    let (a, b) = range;
    let (zero, base) = if timecode { (0, origin(p)) } else { (a, 0.0) };
    p.subtitles(sheet_id)[ti]
        .cues
        .iter()
        .filter(|c| c.start < b && c.end() > a && !c.text.trim().is_empty())
        .map(|c| Timed {
            start: base + (c.start.max(a) - zero) as f64 / fps,
            end: base + (c.end().min(b) - zero) as f64 / fps,
            text: c.text.clone(),
            place: c.place,
            words: Vec::new(),
            speaker: c.speaker.as_deref().map(|k| p.speakers.name(k)),
            style: c.style.clone(),
            word_styles: c.words.iter().map(|w| w.style.clone()).collect(),
        })
        .collect()
}

pub struct Beside {
    pub path: std::path::PathBuf,
    pub track: String,
    pub cues: usize,
    pub text: String,
    pub warnings: Vec<String>,
}

pub fn beside(
    p: &Project,
    sheet_id: &SheetId,
    output: &Path,
    range: (i64, i64),
    tracks: Option<&[SubtitleTrackId]>,
    format: Option<SubtitleFormat>,
    timeline: bool,
) -> Result<Vec<Beside>> {
    let format = format.unwrap_or(SubtitleFormat::Srt);
    let chosen: Vec<usize> = match tracks {
        Some(ids) => ids
            .iter()
            .map(|&id| {
                p.subtitle_index_of(sheet_id, id)
                    .ok_or_else(|| Error::not_found(format!("no subtitle track {id}")))
            })
            .collect::<Result<_>>()?,
        None if timeline => (0..p.subtitles(sheet_id).len())
            .filter(|&i| !p.subtitles(sheet_id)[i].cues.is_empty())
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
        let t = &p.subtitles(sheet_id)[ti];
        let tag = match (&t.language, several) {
            (Some(l), _) => Some(l.clone()),
            (None, true) => Some(t.display_name(ti)),
            (None, false) => None,
        };
        let ext = extension(format);
        let mut name = match &tag {
            Some(tag) => format!("{stem}.{tag}.{ext}"),
            None => format!("{stem}.{ext}"),
        };
        if out.iter().any(|b| b.path == dir.join(&name)) {
            name = format!("{stem}.{}.{ext}", SubtitleTrack::place(ti));
        }
        let cues = collect(p, sheet_id, ti, range, timeline);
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
            track: SubtitleTrack::place(ti),
            cues: cues.len(),
            text: written.text,
            warnings: written.warnings,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{format_of, is_file, parse, pool_item};
    use vidcut_project::model::{Place, SubtitleFileFormat};

    use std::path::Path;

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
}
