use crate::bridge;
use eframe::egui::{self, RichText};
use vidcut_commands::{MediaCommand, MediaSet, OneOrMany, Request};
use vidcut_project::model::{
    ColorSpace, Hdr, Media, MediaDetails, MediaId, StartTimecode, StreamDetails, VideoInfo,
};
use vidcut_project::time::format_timecode;

use crate::controls::ask::Ask;
use crate::controls::theme::dim;

#[derive(Default)]
pub(super) struct ClipInfo {
    pub(super) open: bool,
    media: Option<MediaId>,
    asked: Option<(MediaId, Ask)>,
    read: Option<(MediaId, Result<MediaDetails, String>)>,
    typing: Option<(MediaId, &'static str, String)>,
}

type Section = (String, Vec<(String, String)>);

const NOTE_ROWS: [(&str, &str); 7] = [
    ("Date Created", "created"),
    ("Camera", "camera"),
    ("Reel Name", "reel"),
    ("Scene", "scene"),
    ("Shot", "shot"),
    ("Take", "take"),
    ("Comment", "comment"),
];

pub(crate) fn bytes(n: u64) -> String {
    match n {
        b if b >= 1_000_000_000 => format!("{:.2} GB", b as f64 / 1e9),
        b if b >= 1_000_000 => format!("{:.1} MB", b as f64 / 1e6),
        b => format!("{:.0} kB", b as f64 / 1e3),
    }
}

fn bit_rate(bits: u64) -> String {
    match bits {
        b if b >= 1_000_000 => format!("{:.1} Mb/s", b as f64 / 1e6),
        b => format!("{:.0} kb/s", b as f64 / 1e3),
    }
}

fn clock(secs: f64) -> String {
    let whole = secs.max(0.0) as i64;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        whole / 3600,
        whole / 60 % 60,
        whole % 60,
        ((secs - whole as f64) * 1000.0) as i64
    )
}

pub(super) fn start_label(tc: &StartTimecode) -> String {
    if tc.rate.as_f64() > 1000.0 {
        clock(tc.count as f64 / tc.rate.as_f64())
    } else {
        format_timecode(tc.count, tc.rate, 0, tc.drop_frame)
    }
}

fn length(m: &Media) -> Option<String> {
    if m.subtitles.is_some() || m.is_font() {
        return None;
    }
    match &m.info.video {
        Some(v) if v.still => None,
        Some(v) => {
            let frames = v.fps.secs_to_frames(v.duration);
            Some(format_timecode(frames, v.fps, 0, false))
        }
        None => Some(clock(m.info.duration)),
    }
}

fn told(key: &str, value: &str) -> bool {
    let v = value.trim();
    let nothing = v.is_empty()
        || (key == "language" && v == "und")
        || (key == "vendor_id" && v.chars().all(|c| matches!(c, '[' | ']' | '0')))
        || (key == "handler_name"
            && matches!(
                v,
                "VideoHandler" | "SoundHandler" | "SubtitleHandler" | "DataHandler"
            ));
    !nothing
}

fn depth(v: &VideoInfo) -> String {
    let bits = bridge::ask().pixel_depth(&v.pix_fmt);
    match bridge::ask().pixel_chroma(&v.pix_fmt) {
        Some(c) => format!("{bits}-bit {c}"),
        None => format!("{bits}-bit"),
    }
}

fn dynamic_range(v: &VideoInfo) -> String {
    let mut s = match v.hdr {
        Some(Hdr::Pq) => "HDR (PQ)".to_string(),
        Some(Hdr::Hlg) => "HDR (HLG)".to_string(),
        None => "SDR".to_string(),
    };
    if let Some(d) = v.dolby_vision {
        s.push_str(&format!(", Dolby Vision {}.{}", d.profile, d.compatibility));
    }
    if v.hdr10plus {
        s.push_str(", HDR10+");
    }
    s
}

fn audio_line(a: &vidcut_project::model::AudioInfo) -> String {
    let channels = match a.channels {
        1 => "mono".to_string(),
        2 => "stereo".to_string(),
        n => format!("{n} channels"),
    };
    format!(
        "{} {} kHz {channels}",
        a.codec.to_uppercase(),
        f64::from(a.sample_rate) / 1000.0
    )
}

pub(super) fn scene_shot_take(m: &Media) -> [Option<String>; 3] {
    [("Scene", &m.scene), ("Shot", &m.shot), ("Take", &m.take)]
        .map(|(word, value)| value.as_ref().map(|v| format!("{word} {v}")))
}

pub(super) fn camera_label(name: &str) -> String {
    format!("Camera {name}")
}

pub(super) fn glance(m: &Media) -> Vec<String> {
    if let Some(f) = &m.font {
        return vec![
            f.family.clone(),
            f.style.clone(),
            format!("weight {}", f.weight),
            if f.italic { "italic" } else { "upright" }.into(),
        ];
    }
    if let Some(s) = &m.subtitles {
        return vec![
            format!("{} subtitles", crate::controls::text::format_name(s.format)),
            format!("{} cues", s.cues),
            s.language.clone().unwrap_or_else(|| "no language".into()),
            s.encoding.clone(),
        ];
    }
    let mut out = Vec::new();
    out.extend(m.camera.as_deref().map(camera_label));
    out.extend(scene_shot_take(m).into_iter().flatten());
    if let Some(v) = &m.info.video {
        let (w, h) = v.display_size();
        out.push(format!("{w}×{h}"));
        if !v.still {
            out.push(match v.vfr {
                true => format!("{} fps (variable)", v.fps.decimal()),
                false => format!("{} fps", v.fps.decimal()),
            });
        }
        out.push(v.codec_display());
        out.push(depth(v));
        out.push(dynamic_range(v));
        if v.fields.is_some() {
            out.push("interlaced".into());
        }
    }
    out.extend(length(m));
    if let Some(tc) = &m.info.timecode {
        out.push(format!("TC {}", start_label(tc)));
    }
    match m.info.audio.as_slice() {
        [] => {}
        [one] => out.push(audio_line(one)),
        [first, rest @ ..] => out.push(format!("{} (+{})", audio_line(first), rest.len())),
    }
    out.push(bytes(m.size));
    out
}

fn stream_rows(s: &StreamDetails) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let display = if s.kind == "video" {
        Some(vidcut_project::model::format_codec_display(
            &s.codec,
            s.profile.as_deref(),
            s.level,
            s.pix_fmt.as_deref(),
        ))
    } else {
        None
    };
    let codec = match (display, &s.codec_name, &s.profile) {
        (Some(d), _, _) => d,
        (None, n, Some(p)) if !n.is_empty() => format!("{n}, {p}"),
        (None, n, None) if !n.is_empty() => n.clone(),
        (None, _, Some(p)) => format!("{}, {p}", s.codec),
        _ => s.codec.clone(),
    };
    rows.push(("Codec".into(), codec));
    if let Some(f) = &s.pix_fmt {
        let mut text = f.clone();
        if let Some(b) = s.bits {
            text.push_str(&format!(", {b}-bit"));
        }
        if let Some(c) = &s.chroma {
            text.push_str(&format!(" {c}"));
        }
        rows.push(("Pixels".into(), text));
    }
    let color: Vec<String> = [&s.primaries, &s.transfer, &s.matrix, &s.range]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    if !color.is_empty() {
        rows.push(("Color tags".into(), color.join(" / ")));
    }
    if let Some(r) = s.sample_rate {
        rows.push(("Sample rate".into(), format!("{r} Hz")));
    }
    match (&s.layout, s.channels) {
        (Some(l), Some(n)) => rows.push(("Channels".into(), format!("{n} ({l})"))),
        (None, Some(n)) => rows.push(("Channels".into(), n.to_string())),
        _ => {}
    }
    if let Some(f) = &s.sample_format {
        rows.push(("Samples".into(), f.clone()));
    }
    if let Some(b) = s.bit_rate {
        rows.push(("Bit rate".into(), bit_rate(b)));
    }
    for (k, v) in s.tags.iter().filter(|(k, v)| told(k, v)) {
        rows.push((k.clone(), v.clone()));
    }
    rows
}

fn sections(
    project: Option<&vidcut_project::model::Project>,
    transcribed: &std::collections::HashSet<MediaId>,
    m: &Media,
    read: Option<&MediaDetails>,
) -> Vec<Section> {
    let mut file = vec![
        ("Name".to_string(), m.name.clone()),
        ("Path".into(), m.path.display().to_string()),
        (
            "Size".into(),
            format!("{} ({} bytes)", bytes(m.size), m.size),
        ),
    ];
    if let Some(t) = u64::try_from(m.mtime_ns / 1_000_000)
        .ok()
        .filter(|&ms| ms > 0)
        .and_then(vidcut_project::when::local_time)
    {
        file.push(("Modified".into(), t.minutes()));
    }
    if !m.bin.is_empty() {
        file.push(("Bin".into(), m.bin.clone()));
    }
    if let Some(c) = &m.color {
        file.push(("Clip Color".into(), c.clone()));
    }
    if m.subtitles.is_none() && !m.is_font() {
        let values = [
            &m.created, &m.camera, &m.reel, &m.scene, &m.shot, &m.take, &m.comment,
        ];
        for ((row, _), value) in NOTE_ROWS.iter().zip(values) {
            file.push(((*row).into(), value.clone().unwrap_or_default()));
        }
    }
    let mut out: Vec<Section> = vec![("File".into(), file)];
    let mut format = vec![(
        "Container".to_string(),
        read.map_or_else(|| m.info.format.clone(), |d| d.format.clone()),
    )];
    if let Some(l) = length(m) {
        format.push(("Duration".into(), format!("{l} ({:.3} s)", m.info.duration)));
    }
    if let Some(tc) = &m.info.timecode {
        format.push(("Start timecode".into(), start_label(tc)));
    }
    if let Some(b) = read.and_then(|d| d.bit_rate) {
        format.push(("Bit rate".into(), bit_rate(b)));
    }
    for (k, v) in read
        .map(|d| &d.tags)
        .into_iter()
        .flatten()
        .filter(|(k, v)| told(k, v))
    {
        format.push((k.clone(), v.clone()));
    }
    out.push(("Format".into(), format));
    if let Some(f) = &m.font {
        out.push((
            "Font".into(),
            vec![
                ("Family".into(), f.family.clone()),
                ("Style".into(), f.style.clone()),
                ("Weight".into(), f.weight.to_string()),
                ("Italic".into(), if f.italic { "yes" } else { "no" }.into()),
            ],
        ));
    }
    if let Some(v) = &m.info.video {
        let (w, h) = v.display_size();
        let mut rows = vec![("Size".to_string(), format!("{}×{}", v.width, v.height))];
        if (w, h) != (v.width, v.height) {
            rows.push(("Shown as".into(), format!("{w}×{h}")));
        }
        if !v.still {
            rows.push((
                "Frame rate".into(),
                format!(
                    "{} fps{}{}",
                    v.fps.decimal(),
                    if v.fps.is_whole() {
                        String::new()
                    } else {
                        format!(" ({})", v.fps)
                    },
                    if v.vfr { ", variable" } else { "" }
                ),
            ));
        }
        if read.is_none() {
            rows.push((
                "Pixel format".into(),
                format!("{}, {}", v.pix_fmt, depth(v)),
            ));
        }
        rows.push(("Dynamic range".into(), dynamic_range(v)));
        rows.push((
            "Scan".into(),
            match v.fields {
                Some(vidcut_project::model::FieldOrder::Top) => "interlaced, top field first",
                Some(vidcut_project::model::FieldOrder::Bottom) => "interlaced, bottom field first",
                None => "progressive",
            }
            .into(),
        ));
        if v.rotation != 0 {
            rows.push(("Rotation".into(), format!("{}°", v.rotation)));
        }
        if let Some(d) = &v.mastering {
            rows.push((
                "Mastering display".into(),
                format!("{:.4}–{:.0} cd/m²", d.min_nits, d.max_nits),
            ));
        }
        if let Some(l) = &v.light {
            rows.push((
                "Light levels".into(),
                format!("MaxCLL {}, MaxFALL {} cd/m²", l.max_cll, l.max_fall),
            ));
        }
        if m.color_space != ColorSpace::Tagged {
            rows.push((
                "Input Color Space".into(),
                format!("{:?}, in place of its tags", m.color_space),
            ));
        }
        if let Some(lut) = &m.input_lut {
            rows.push(("Input LUT".into(), lut.display().to_string()));
        }
        if v.alpha {
            rows.push(("Alpha Mode".into(), m.alpha_mode.title().into()));
        }
        if let Some(p) = project.filter(|_| !m.upscale.is_off()) {
            rows.push((
                "Upscale".into(),
                crate::controls::upscale::described(vidcut_project::model::upscale_of(
                    m.upscale,
                    &p.settings,
                )),
            ));
        }
        out.push(("Video".into(), rows));
    }
    for s in read.map(|d| d.streams.as_slice()).unwrap_or_default() {
        let title = format!("Stream {} ({})", s.index, s.kind);
        out.push((title, stream_rows(s)));
    }
    if read.is_none() {
        for (i, a) in m.info.audio.iter().enumerate() {
            out.push((
                format!("Audio {}", i + 1),
                vec![("Sound".into(), audio_line(a))],
            ));
        }
    }
    let mut vidcut = Vec::new();
    if let Some(px) = &m.proxy {
        vidcut.push(("Proxy".to_string(), format!("{}×{}", px.width, px.height)));
    }
    if app_transcribed(transcribed, m.id) {
        vidcut.push(("Transcript".into(), "its words are kept with it".into()));
    }
    if let Some(f) = &m.fingerprint {
        vidcut.push(("Fingerprint".into(), f.clone()));
    }
    if !vidcut.is_empty() {
        out.push(("In vidcut".into(), vidcut));
    }
    out
}

fn as_text(sections: &[Section]) -> String {
    let mut s = String::new();
    for (title, rows) in sections {
        s.push_str(title);
        s.push('\n');
        for (k, v) in rows {
            s.push_str(&format!("  {k}: {v}\n"));
        }
    }
    s
}

impl crate::panels::pool::PoolUi {
    fn note_field(
        &mut self,
        ui: &mut egui::Ui,
        m: &Media,
        key: &'static str,
        now: &str,
    ) -> Option<Request> {
        let mut text = match &self.clip_info.typing {
            Some((id, field, draft)) if *id == m.id && *field == key => draft.clone(),
            _ => now.to_string(),
        };
        let field = ui.add(egui::TextEdit::singleline(&mut text).desired_width(160.0));
        let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let mut send = None;
        if field.lost_focus() && !cancelled && text != now {
            let mut set = MediaSet::new(OneOrMany::One(m.id));
            match key {
                "created" => set.created = Some(text.clone()),
                "camera" => set.camera = Some(text.clone()),
                "reel" => set.reel = Some(text.clone()),
                "scene" => set.scene = Some(text.clone()),
                "shot" => set.shot = Some(text.clone()),
                "take" => set.take = Some(text.clone()),
                "comment" => set.comment = Some(text.clone()),
                _ => {}
            }
            send = Some(Request::Media(MediaCommand::MediaSet(set)));
        }
        if field.has_focus() {
            self.clip_info.typing = Some((m.id, key, text));
        } else if self
            .clip_info
            .typing
            .as_ref()
            .is_some_and(|(id, field, _)| *id == m.id && *field == key)
        {
            self.clip_info.typing = None;
        }
        send
    }

    pub(crate) fn clip_info_window(
        &mut self,
        project: Option<&vidcut_project::model::Project>,
        chosen: Option<MediaId>,
        transcribed: &std::collections::HashSet<MediaId>,
        live: &bridge::Bridge,
        ctx: &egui::Context,
    ) -> Option<Request> {
        if !self.clip_info.open {
            return None;
        }
        let p = project?;
        let id = self.clip_info.media.or(chosen);
        let m = id.and_then(|id| p.media(id)).cloned();
        if let Some(m) = &m {
            let fresh = self
                .clip_info
                .read
                .as_ref()
                .is_some_and(|(r, _)| *r == m.id);
            let asking = self
                .clip_info
                .asked
                .as_ref()
                .is_some_and(|(a, _)| *a == m.id);
            if !fresh && !asking && m.subtitles.is_none() && !m.is_font() {
                let ask = Ask::send_request(
                    live,
                    ctx,
                    Request::Media(MediaCommand::MediaDetails { media: m.id }),
                );
                self.clip_info.asked = Some((m.id, ask));
            }
        }
        if let Some((id, ask)) = &self.clip_info.asked
            && let Some(answer) = ask.take()
        {
            let read = answer.map_err(|e| e.message).and_then(|r| match r.result {
                vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::MediaDetails(a)) => {
                    Ok(a.details)
                }
                _ => Err("unexpected media details answer".into()),
            });
            self.clip_info.read = Some((*id, read));
            self.clip_info.asked = None;
        }
        let mut open = true;
        let mut send = None;
        crate::controls::dialog::tool_window(ctx, "Clip Info", &mut open, [520.0, 620.0], |ui| {
            let Some(m) = &m else {
                crate::controls::dialog::note(ui, "Select a clip in Media");
                return;
            };
            let read = match &self.clip_info.read {
                Some((id, r)) if *id == m.id => Some(r),
                _ => None,
            };
            let details = read.and_then(|r| r.as_ref().ok());
            let all = sections(Some(p), transcribed, m, details);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&m.name).strong());
                if ui.button("Copy").clicked() {
                    ui.ctx().copy_text(as_text(&all));
                }
            });
            match read {
                None if m.subtitles.is_none() && !m.is_font() => {
                    ui.label(dim("Reading the file…"));
                }
                Some(Err(e)) => {
                    ui.label(dim(format!("The file couldn't be read again: {e}")));
                }
                _ => {}
            }
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Grid::new("clip-info")
                        .num_columns(2)
                        .spacing([12.0, 3.0])
                        .show(ui, |ui| {
                            for (title, rows) in &all {
                                ui.label(RichText::new(title).strong());
                                ui.end_row();
                                for (k, v) in rows {
                                    ui.label(dim(k));
                                    match NOTE_ROWS.iter().find(|(row, _)| *row == k) {
                                        Some(&(_, key)) if title == "File" => {
                                            if let Some(req) = self.note_field(ui, m, key, v) {
                                                send = Some(req);
                                            }
                                        }
                                        _ => {
                                            ui.add(egui::Label::new(v).wrap());
                                        }
                                    }
                                    ui.end_row();
                                }
                            }
                        });
                });
        });
        if !open {
            self.clip_info.open = false;
        }
        send
    }
}

fn app_transcribed(transcribed: &std::collections::HashSet<MediaId>, id: MediaId) -> bool {
    transcribed.contains(&id)
}

impl crate::panels::pool::PoolUi {
    pub(crate) fn open_clip_info(&mut self, media: Option<MediaId>) {
        self.clip_info.media = media;
        self.clip_info.open = true;
    }
}

#[cfg(test)]
mod tests {
    use vidcut_project::model::StartTimecode;
    use vidcut_project::time::Rational;

    use super::{start_label, told};

    #[test]
    fn an_undetermined_language_tag_is_left_out() {
        assert!(!told("language", "und"));
    }

    #[test]
    fn a_broadcast_wavs_time_reference_reads_as_a_time_of_day() {
        let tc = StartTimecode {
            count: 48_000 * 3661 + 24_000,
            rate: Rational::new(48_000, 1).unwrap(),
            drop_frame: false,
        };
        assert_eq!(start_label(&tc), "01:01:01.500");
    }

    #[test]
    fn a_recorded_timecode_reads_as_frames() {
        let tc = StartTimecode {
            count: 25 * 3600 + 12,
            rate: Rational::new(25, 1).unwrap(),
            drop_frame: false,
        };
        assert_eq!(start_label(&tc), "01:00:00:12");
    }
}
