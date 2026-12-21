use std::collections::{HashMap, HashSet};
use vidcut_project::model::SheetId;

use eframe::egui;
use vidcut_commands::{
    CueRef, MediaCommand, OneOrMany, ProjectCommand, Request, SubtitleTrackRef, SubtitlesCommand,
    SubtitlesTimeWords, SubtitlesTranscribe, TrackRef,
};
use vidcut_project::catalog::{
    self, File, MOSS_GGUF, Need, PARAKEET_ULTRA_GGUF, WESPEAKER_ONNX, file_of,
};
use vidcut_project::model::{CueId, MediaId, Project, SubtitleSlot, SubtitleTrackId, TrackId};
use vidcut_project::speech::{
    FindSpeech, GoogleOptions, HearFrom, SpeakerModel, SpeechModel, SpeechParams, XaiOptions,
};
use vidcut_project::time::{Keyword, RangeEnd, RangeSpec, TimeSpec};
use vidcut_settings::looks::{Look, LookKind, Styled};
use vidcut_settings::preferences::{PreferencesPatch, ServicesPatch};

use crate::bridge;
use crate::controls::dialog;
use crate::controls::number::{Number, slider};
use crate::controls::theme;
use crate::frame::workspace::{Workspace, dim, escape_cancels};
use crate::panels::library::look_tiles::{Tiles, Took};

const PLAIN: &str = "Plain";

const MODELS: [(SpeechModel, &str); 5] = [
    (
        SpeechModel::ParakeetUltra,
        "European languages · times each word",
    ),
    (SpeechModel::WhisperLargeV3, "languages · times each phrase"),
    (SpeechModel::Qwen3Asr, "languages · estimated times"),
    (
        SpeechModel::Xai,
        "languages · times each word · on xAI's servers",
    ),
    (
        SpeechModel::Google,
        "languages · times each word · on Google's servers",
    ),
];

#[derive(Debug, Clone, PartialEq)]
enum Onto {
    Highest,
    Track(SubtitleTrackId),
    New,
}

#[derive(Debug, Clone)]
struct Settings {
    model: SpeechModel,
    language: Option<String>,
    in_out: bool,
    onto: Onto,
    chars: u32,
    lines: u32,
    gap: u32,
    from_media: bool,
    look: String,
    find: FindSpeech,
    sound_db: f64,
    speakers: bool,
    speaker_model: SpeakerModel,
    xai: XaiOptions,
    google: GoogleOptions,
    keyterms: String,
    codes: String,
    transcript: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            model: SpeechModel::default(),
            language: None,
            in_out: true,
            onto: Onto::Highest,
            chars: 42,
            lines: 1,
            gap: 0,
            from_media: true,
            look: PLAIN.into(),
            find: FindSpeech::Sound,
            sound_db: vidcut_project::transcript::SOUND_DB,
            speakers: false,
            speaker_model: SpeakerModel::Auto,
            xai: XaiOptions::default(),
            google: GoogleOptions::default(),
            keyterms: String::new(),
            codes: String::new(),
            transcript: true,
        }
    }
}

const XAI_VOICE_GATE: f64 = 0.5;

fn split_list(text: &str) -> Vec<String> {
    text.split([',', '\n'])
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect()
}

fn hearing(s: &Settings, speech: &mut SpeechParams, send: bool, transcribing: bool) {
    speech.model = Some(s.model);
    speech.language = s.language.clone();
    speech.find = Some(s.find);
    if s.find == FindSpeech::Sound && s.sound_db != vidcut_project::transcript::SOUND_DB {
        speech.sound_db = Some(s.sound_db);
    }
    if s.speakers {
        speech.speakers = true;
        if s.speaker_model != SpeakerModel::Auto && !s.model.paid() {
            speech.speaker_model = s.speaker_model;
        }
    }
    speech.send = send;
    match s.model {
        SpeechModel::Xai => {
            let xai = XaiOptions {
                keyterm: split_list(&s.keyterms),
                multichannel: s.xai.multichannel && transcribing,
                ..s.xai.clone()
            };
            if xai != XaiOptions::default() {
                speech.xai = Some(xai);
            }
        }
        SpeechModel::Google => {
            let google = GoogleOptions {
                language_codes: split_list(&s.codes),
                ..s.google.clone()
            };
            if google != GoogleOptions::default() {
                speech.google = Some(google);
            }
        }
        _ => {}
    }
}

fn languages(model: SpeechModel) -> Vec<&'static str> {
    vidcut_project::catalog::speech(model).languages.to_vec()
}

fn wanted(s: &Settings) -> Vec<&'static File> {
    let mut out: Vec<&'static File> = file_of(s.model).into_iter().collect();
    if s.speakers && !s.model.paid() {
        out.push(catalog::speaker_file(
            s.language.as_deref(),
            s.speaker_model,
        ));
        out.push(&WESPEAKER_ONNX);
    }
    out
}

fn find_rows(ui: &mut egui::Ui, s: &mut Settings) {
    dialog::row(ui, "Find Speech By", |ui| {
        dialog::switch(ui, |ui| {
            ui.selectable_value(&mut s.find, FindSpeech::Sound, "Sound Level");
            ui.selectable_value(&mut s.find, FindSpeech::Voice, "Voice");
            ui.selectable_value(&mut s.find, FindSpeech::None, "None");
        });
    });
    if s.find == FindSpeech::Sound {
        dialog::row(ui, "Silence Below", |ui| {
            ui.add(
                Number::new(&mut s.sound_db)
                    .range(-80.0..=-10.0)
                    .speed(0.5)
                    .suffix(" dBFS"),
            );
        });
    }
}

fn speakers_of(s: &Settings) -> Option<&'static File> {
    catalog::speakers_by(s.language.as_deref(), s.speaker_model)
}

fn speaker_title(f: &File) -> &'static str {
    match f == &MOSS_GGUF {
        true => "MOSS",
        false => "Nemotron 3",
    }
}

fn service_rows(ui: &mut egui::Ui, s: &mut Settings, transcribing: bool) {
    if s.speakers && !s.model.paid() {
        let automatic = match speakers_of(&Settings {
            speaker_model: SpeakerModel::Auto,
            ..s.clone()
        }) {
            Some(f) => format!("Automatic ({})", speaker_title(f)),
            None => "Automatic".into(),
        };
        dialog::row(ui, "Speakers By", |ui| {
            dialog::switch(ui, |ui| {
                ui.selectable_value(&mut s.speaker_model, SpeakerModel::Auto, automatic);
                ui.selectable_value(&mut s.speaker_model, SpeakerModel::Moss, "MOSS");
                ui.selectable_value(&mut s.speaker_model, SpeakerModel::Nemotron, "Nemotron 3");
            });
        });
    }
    match s.model {
        SpeechModel::Xai => {
            dialog::row(ui, "Key Terms", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut s.keyterms)
                        .hint_text("names, jargon")
                        .desired_width(220.0),
                );
            });
            dialog::row(ui, "Numbers", |ui| {
                ui.checkbox(&mut s.xai.format, "As Digits");
            });
            dialog::row(ui, "Filler Words", |ui| {
                let mut keep = s.xai.filler_words.unwrap_or(true);
                if ui.checkbox(&mut keep, "Keep Them").changed() {
                    s.xai.filler_words = (!keep).then_some(false);
                }
            });
            dialog::row(ui, "Skip Non-Speech", |ui| {
                let mut v = s.xai.vad_threshold.unwrap_or(XAI_VOICE_GATE);
                ui.label(dim("Keep All"));
                let slid = ui
                    .add(slider(&mut v, 0.0..=1.0).show_value(false))
                    .changed();
                ui.label(dim("Skip Most"));
                let typed = ui
                    .add(
                        Number::new(&mut v)
                            .range(0.0..=1.0)
                            .speed(0.01)
                            .fixed_decimals(2),
                    )
                    .changed();
                if slid || typed {
                    s.xai.vad_threshold = Some(v);
                }
                if s.xai.vad_threshold.is_some() && ui.button("Reset").clicked() {
                    s.xai.vad_threshold = None;
                }
            });
            if transcribing {
                dialog::row(ui, "Channels", |ui| {
                    ui.checkbox(&mut s.xai.multichannel, "Each Separately");
                });
            }
        }
        SpeechModel::Google => {
            dialog::row(ui, "More Languages", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut s.codes)
                        .hint_text("fi-FI, sv-SE")
                        .desired_width(220.0),
                );
            });
        }
        _ => {}
    }
}

fn model_choice(ui: &mut egui::Ui, s: &mut Settings, d: &Ready, words_only: bool) {
    let c = theme::colors();
    let body = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    egui::ComboBox::from_id_salt("speech-model")
        .selected_text(s.model.title())
        .width(190.0)
        .show_ui(ui, |ui| {
            for (i, (model, note)) in MODELS.iter().enumerate() {
                let usable = !words_only || model.times_words();
                let state = match file_of(*model) {
                    _ if !usable => "doesn't time each word".into(),
                    Some(f) if d.have[i] => catalog::size(f.bytes),
                    Some(f) => format!("{} download", catalog::size(f.bytes)),
                    None if d.key[i] => format!("${:.2} an hour", model.dollars_per_hour()),
                    None => "no key".into(),
                };
                let mut job = egui::text::LayoutJob::default();
                job.append(
                    model.title(),
                    0.0,
                    egui::TextFormat::simple(body.clone(), c.text),
                );
                job.append(
                    &format!(
                        "\n{} {note} · {state}",
                        vidcut_project::catalog::speech(*model).languages.len()
                    ),
                    0.0,
                    egui::TextFormat::simple(small.clone(), c.text_dim),
                );
                ui.add_enabled_ui(usable, |ui| {
                    ui.selectable_value(&mut s.model, *model, job);
                });
            }
        });
    let i = index(s.model);
    match file_of(s.model) {
        Some(f) if !d.have[i] => {
            ui.label(dim(format!("{} download", catalog::size(f.bytes))));
        }
        None if !d.key[i] => {
            ui.label(dim("No key: Preferences > Services"));
        }
        _ => {}
    }
}

fn language_choice(ui: &mut egui::Ui, s: &mut Settings) {
    let shown = s.language.as_deref().map_or("Auto".into(), language_label);
    egui::ComboBox::from_id_salt("speech-language")
        .selected_text(shown)
        .width(190.0)
        .height(320.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut s.language, None, "Auto");
            let mut known = languages(s.model);
            known.sort_by_key(|c| language_label(c));
            for code in known {
                ui.selectable_value(
                    &mut s.language,
                    Some(code.to_string()),
                    language_label(code),
                );
            }
        });
}

fn speakers_row(ui: &mut egui::Ui, s: &mut Settings) {
    let up_to = |most: Option<u32>, each: &str| {
        most.map_or(String::new(), |n| format!(" · up to {n}{each}"))
    };
    let by = match s.model {
        m if m.paid() => format!("by {}{}", m.company(), up_to(m.max_speakers(), "")),
        _ => match speakers_of(s) {
            Some(f) if f == &MOSS_GGUF => "by MOSS · many per file".to_string(),
            Some(_) => format!(
                "by Nemotron 3{}",
                up_to(SpeakerModel::Nemotron.max_speakers(), " per file")
            ),
            None => String::new(),
        },
    };
    dialog::row(ui, "Speakers", |ui| {
        ui.checkbox(&mut s.speakers, "Tell Who Speaks");
        if s.speakers && !by.is_empty() {
            ui.label(dim(by));
        }
    });
}

fn track_choice(ui: &mut egui::Ui, s: &mut Settings, p: &Project, sheet_id: &SheetId) {
    let tracks = p.subtitles(sheet_id);
    let highest = tracks.len().checked_sub(1);
    let shown = match (&s.onto, highest) {
        (Onto::Highest, Some(at)) => tracks[at].display_name(at),
        (Onto::Track(id), _) => p
            .subtitle_index_of(sheet_id, *id)
            .map_or_else(|| id.to_string(), |at| tracks[at].display_name(at)),
        (Onto::New, _) | (Onto::Highest, None) => "New Track".into(),
    };
    egui::ComboBox::from_id_salt("speech-track")
        .selected_text(shown)
        .width(190.0)
        .show_ui(ui, |ui| {
            for (at, t) in tracks.iter().enumerate().rev() {
                let on = match &s.onto {
                    Onto::Highest => highest == Some(at),
                    Onto::Track(id) => *id == t.id,
                    Onto::New => false,
                };
                if ui.selectable_label(on, t.display_name(at)).clicked() {
                    s.onto = Onto::Track(t.id);
                }
            }
            let new = s.onto == Onto::New || (s.onto == Onto::Highest && highest.is_none());
            if ui.selectable_label(new, "New Track").clicked() {
                s.onto = Onto::New;
            }
        });
}

fn words_from(ui: &mut egui::Ui, s: &mut Settings, marks: bool) {
    let can = s.model.times_words() && !(s.in_out && marks);
    let media = s.each_file(marks);
    dialog::switch(ui, |ui| {
        ui.add_enabled_ui(can, |ui| {
            if ui.selectable_label(media, "Each File").clicked() {
                s.from_media = true;
            }
        });
        if ui.selectable_label(!media, "Timeline Mix").clicked() && can {
            s.from_media = false;
        }
    });
    if !s.model.times_words() {
        dialog::why(ui, "this model doesn't time each word");
    } else if !can {
        dialog::why(ui, "In–Out hears only its part");
    }
}

pub(crate) fn ask_download(
    ctx: &egui::Context,
    id: &str,
    needs: &[Need],
    go: &str,
) -> Option<bool> {
    let total: u64 = needs.iter().filter_map(|n| n.bytes).sum();
    let unknown = needs.iter().any(|n| n.bytes.is_none());
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique(id)).show(ctx, |ui| {
        ui.set_width(dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading(if unknown {
            "Download?".to_string()
        } else {
            format!("Download {}?", catalog::size(total))
        });
        ui.add(egui::Label::new(catalog::listed(needs)).wrap());
        if needs.iter().any(|n| !n.system) {
            dialog::note(
                ui,
                format!("Kept in {}", crate::bridge::ask().models_dir().display()),
            );
        }
        if needs.iter().any(|n| n.system) {
            dialog::note(ui, "macOS downloads and keeps its own model");
        }
        dialog::footer(ui, |ui| {
            if dialog::main_button(ui, go, true) {
                answer = Some(true);
            }
            if ui.button("Not Now").clicked() {
                answer = Some(false);
            }
        });
    });
    if escape_cancels(ctx, &modal) {
        answer = Some(false);
    }
    answer
}

struct Paying {
    model: SpeechModel,
    what: String,
    secs: f64,
    mb: f64,
}

fn ask_payment(ctx: &egui::Context, p: &Paying, again: &mut bool) -> Option<bool> {
    let company = p.model.company();
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("speech-payment")).show(ctx, |ui| {
        ui.set_width(dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading(format!("Send to {company}?"));
        ui.label(format!(
            "{}: {}, about {:.0} MB",
            p.what,
            length(p.secs),
            p.mb.ceil()
        ));
        let cost =
            vidcut_project::transcript::dollars(vidcut_project::transcript::cost(p.model, p.secs));
        ui.label(format!(
            "{}{}, at ${:.2} an hour",
            cost[..1].to_uppercase(),
            &cost[1..],
            p.model.dollars_per_hour()
        ));
        dialog::note(
            ui,
            "The audio leaves this computer. A reply kept from before is free.",
        );
        if p.model == SpeechModel::Google {
            dialog::note(
                ui,
                "A free-tier key lets Google use the audio for its models.",
            );
        }
        ui.checkbox(again, format!("Don't ask again for {company}"));
        dialog::footer(ui, |ui| {
            if dialog::main_button(ui, "Send", true) {
                answer = Some(true);
            }
            if ui.button("Cancel").clicked() {
                answer = Some(false);
            }
        });
    });
    if escape_cancels(ctx, &modal) {
        answer = Some(false);
    }
    answer
}

impl Settings {
    fn each_file(&self, marks: bool) -> bool {
        self.from_media && self.model.times_words() && !(self.in_out && marks)
    }

    fn plain(&self) -> bool {
        self.look.eq_ignore_ascii_case(PLAIN)
    }

    fn take_look(&mut self, look: &Look) {
        if let Styled::Subtitles(l) = &look.styled {
            self.chars = l.chars();
            self.lines = l.lines();
        }
        self.look = look.name.clone();
        if !self.plain() && self.onto == Onto::Highest {
            self.onto = Onto::New;
        }
    }
}

#[derive(Debug, Clone)]
struct Ready {
    have: [bool; 5],
    key: [bool; 5],
    ask: [bool; 5],
}

#[derive(Debug)]
struct Dialog {
    settings: Settings,
    ready: Ready,
    short: [Option<String>; 5],
    gpu: bool,
    device: Option<String>,
    asking: bool,
    paying: Option<(f64, f64, String)>,
    paid: bool,
    again: bool,
    hear: Hear,
    media: Vec<MediaId>,
    described: Option<(Vec<MediaId>, String)>,
}

#[derive(Debug, Default)]
pub(crate) struct Hear(HashMap<TrackId, bool>);

impl Hear {
    fn heard(&self, p: &Project, sheet_id: &SheetId) -> Vec<TrackId> {
        let solo = p.any_solo(sheet_id);
        p.tracks(sheet_id)
            .iter()
            .filter(|t| t.every_clip().any(|c| c.audio.is_some()))
            .filter(|t| self.0.get(&t.id).copied().unwrap_or(p.audible(*t, solo)))
            .map(|t| t.id)
            .collect()
    }

    pub(crate) fn ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
    ) -> Vec<TrackId> {
        let solo = p.any_solo(sheet_id);
        let mut heard = Vec::new();
        ui.horizontal_wrapped(|ui| {
            let sounding: Vec<_> = p
                .tracks(sheet_id)
                .iter()
                .filter(|t| t.every_clip().any(|c| c.audio.is_some()))
                .collect();
            if sounding.is_empty() {
                ui.label(dim("No track has sound"));
            }
            for t in sounding {
                let mut on = self.0.get(&t.id).copied().unwrap_or(p.audible(t, solo));
                let label = match &t.name {
                    Some(name) => format!("{} {name}", t.place()),
                    None => t.place(),
                };
                let r = ui.checkbox(&mut on, label);
                let r = match t.muted {
                    true => r,
                    false => r,
                };
                if r.changed() {
                    self.0.insert(t.id, on);
                }
                if on {
                    heard.push(t.id);
                }
            }
        });
        heard
    }
}

#[derive(Debug, Clone, Copy)]
struct WordTimes {
    track: SubtitleTrackId,
    cue: Option<CueId>,
}

impl WordTimes {
    fn command(&self, p: &Project, sheet_id: &SheetId, download: bool) -> Option<Request> {
        p.subtitle_index_of(sheet_id, self.track)?;
        Some(Request::Subtitles(SubtitlesCommand::SubtitlesTimeWords(
            SubtitlesTimeWords {
                track: Some(SubtitleTrackRef::Id(self.track)),
                cues: self.cue.map(|cue| OneOrMany::One(CueRef::Id(cue))),
                download,
                ..SubtitlesTimeWords::default()
            },
        )))
    }
}

#[derive(Debug, Default)]
pub(super) struct SpeechUi {
    dialog: Option<Dialog>,
    last: Option<Settings>,
    word_times: Option<WordTimes>,
    tiles: Tiles,
}

fn index(model: SpeechModel) -> usize {
    MODELS.iter().position(|(m, _)| *m == model).unwrap_or(0)
}

fn marked(p: &Project, sheet_id: &SheetId) -> Option<(i64, i64)> {
    match (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out) {
        (Some(a), Some(b)) if b > a => Some((a, b)),
        _ => None,
    }
}

fn heard_files(
    p: &Project,
    sheet_id: &SheetId,
    heard: &[TrackId],
    (a, b): (i64, i64),
    skip: &HashSet<MediaId>,
) -> Vec<MediaId> {
    let mut out: Vec<MediaId> = Vec::new();
    for t in p.tracks(sheet_id).iter().filter(|t| heard.contains(&t.id)) {
        for (layer, at, from, to) in vidcut_project::layers::showing(t) {
            let c = t.row(layer).expect("a layer of the track").at(at);
            let Some(sound) = &c.audio else {
                continue;
            };
            if let Some(media) = c.media()
                && c.enabled
                && !sound.muted
                && !c.is_block()
                && p.pooled(media).is_some()
                && to > a
                && from < b
                && !skip.contains(&media)
                && !out.contains(&media)
            {
                out.push(media);
            }
        }
    }
    out
}

fn asked_of(s: &Settings) -> vidcut_project::transcript::Asked {
    vidcut_project::transcript::Asked {
        model: s.model,
        model_file: None,
        vad_file: None,
        language: s.language.clone(),
        download: false,
        find: Some(s.find),
        sound_db: (s.find == FindSpeech::Sound
            && s.sound_db != vidcut_project::transcript::SOUND_DB)
            .then_some(s.sound_db),
        speakers: s.speakers,
        speaker_model: match s.model.paid() {
            true => SpeakerModel::Auto,
            false => s.speaker_model,
        },
        send: false,
        xai: None,
        google: None,
    }
}

fn kept_for(p: &Project, s: &Settings, media: &[MediaId]) -> Vec<MediaId> {
    let asked = asked_of(s);
    media
        .iter()
        .filter(|&&id| {
            p.media(id).is_some_and(|m| {
                let mut audio = m.info.audio.iter();
                audio.any(|a| bridge::ask().transcribed(m, a.index, &asked))
            })
        })
        .copied()
        .collect()
}

fn to_transcribe(
    p: &Project,
    sheet_id: &SheetId,
    s: &Settings,
    heard: &[TrackId],
    span: (i64, i64),
) -> Vec<MediaId> {
    let mut media = heard_files(p, sheet_id, heard, span, &HashSet::new());
    let kept = kept_for(p, s, &media);
    match kept.len() == media.len() {
        true => media.clear(),
        false if !(s.speakers && s.model.paid()) => media.retain(|m| !kept.contains(m)),
        false => {}
    }
    media
}

fn described(p: &Project, media: &[MediaId]) -> String {
    let mut models: Vec<String> = Vec::new();
    let mut spoken: Vec<String> = Vec::new();
    let mut speakers = true;
    for m in media.iter().filter_map(|&id| p.media(id)) {
        for a in &m.info.audio {
            let Some(t) = bridge::ask().transcript(m, a.index) else {
                continue;
            };
            if !models.contains(&t.model) {
                models.push(t.model.clone());
            }
            if let Some(l) = t.language.as_deref().map(language_label)
                && !spoken.contains(&l)
            {
                spoken.push(l);
            }
            speakers &= t.speakers.is_some();
        }
    }
    let mut out = models.join(", ");
    for l in spoken {
        out.push_str(&format!(", {l}"));
    }
    if speakers && !models.is_empty() {
        out.push_str(", with speakers");
    }
    out
}

fn duration(p: &Project, media: &[MediaId]) -> f64 {
    media
        .iter()
        .filter_map(|&id| p.media(id))
        .map(|m| m.info.duration)
        .sum()
}

fn length(secs: f64) -> String {
    let s = secs.round() as u64;
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, 0) => format!("{m} min"),
        (0, m, s) => format!("{m} min {s} s"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

fn files(n: usize) -> String {
    match n {
        1 => "1 file".into(),
        n => format!("{n} files"),
    }
}

pub(super) fn listed(ids: &[String]) -> String {
    match ids {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn language_name(code: &str) -> &'static str {
    match code {
        "af" => "Afrikaans",
        "am" => "Amharic",
        "ar" => "Arabic",
        "as" => "Assamese",
        "az" => "Azerbaijani",
        "ba" => "Bashkir",
        "be" => "Belarusian",
        "bg" => "Bulgarian",
        "bn" => "Bengali",
        "bo" => "Tibetan",
        "br" => "Breton",
        "bs" => "Bosnian",
        "ca" => "Catalan",
        "cs" => "Czech",
        "cy" => "Welsh",
        "da" => "Danish",
        "de" => "German",
        "el" => "Greek",
        "en" => "English",
        "es" => "Spanish",
        "et" => "Estonian",
        "eu" => "Basque",
        "fa" => "Persian",
        "fi" => "Finnish",
        "fil" => "Filipino",
        "fo" => "Faroese",
        "fr" => "French",
        "gl" => "Galician",
        "gu" => "Gujarati",
        "ha" => "Hausa",
        "haw" => "Hawaiian",
        "he" => "Hebrew",
        "hi" => "Hindi",
        "hr" => "Croatian",
        "ht" => "Haitian Creole",
        "hu" => "Hungarian",
        "hy" => "Armenian",
        "id" => "Indonesian",
        "is" => "Icelandic",
        "it" => "Italian",
        "ja" => "Japanese",
        "jw" => "Javanese",
        "ka" => "Georgian",
        "kk" => "Kazakh",
        "km" => "Khmer",
        "kn" => "Kannada",
        "ko" => "Korean",
        "la" => "Latin",
        "lb" => "Luxembourgish",
        "ln" => "Lingala",
        "lo" => "Lao",
        "lt" => "Lithuanian",
        "lv" => "Latvian",
        "mg" => "Malagasy",
        "mi" => "Maori",
        "mk" => "Macedonian",
        "ml" => "Malayalam",
        "mn" => "Mongolian",
        "mr" => "Marathi",
        "ms" => "Malay",
        "mt" => "Maltese",
        "my" => "Burmese",
        "ne" => "Nepali",
        "nl" => "Dutch",
        "nn" => "Norwegian Nynorsk",
        "no" => "Norwegian",
        "oc" => "Occitan",
        "pa" => "Punjabi",
        "pl" => "Polish",
        "ps" => "Pashto",
        "pt" => "Portuguese",
        "ro" => "Romanian",
        "ru" => "Russian",
        "sa" => "Sanskrit",
        "sd" => "Sindhi",
        "si" => "Sinhala",
        "sk" => "Slovak",
        "sl" => "Slovenian",
        "sn" => "Shona",
        "so" => "Somali",
        "sq" => "Albanian",
        "sr" => "Serbian",
        "su" => "Sundanese",
        "sv" => "Swedish",
        "sw" => "Swahili",
        "ta" => "Tamil",
        "te" => "Telugu",
        "tg" => "Tajik",
        "th" => "Thai",
        "tk" => "Turkmen",
        "tl" => "Tagalog",
        "tr" => "Turkish",
        "tt" => "Tatar",
        "uk" => "Ukrainian",
        "ur" => "Urdu",
        "uz" => "Uzbek",
        "vi" => "Vietnamese",
        "yi" => "Yiddish",
        "yo" => "Yoruba",
        "yue" => "Cantonese",
        "zh" => "Chinese",
        _ => "",
    }
}

pub(crate) fn language_label(code: &str) -> String {
    match language_name(code.split('-').next().unwrap_or(code)) {
        "" => code.to_string(),
        name => format!("{name} ({code})"),
    }
}

impl Workspace {
    pub(crate) fn open_speech(&mut self) {
        self.open_hearing(Vec::new());
    }

    pub(crate) fn time_words(&mut self, sheet_id: &SheetId, track: SubtitleTrackId) {
        self.request_word_times(sheet_id, WordTimes { track, cue: None });
    }

    pub(super) fn update_word_timings(
        &mut self,
        sheet_id: &SheetId,
        track: SubtitleTrackId,
        cue: CueId,
    ) {
        self.request_word_times(
            sheet_id,
            WordTimes {
                track,
                cue: Some(cue),
            },
        );
    }

    fn request_word_times(&mut self, sheet_id: &SheetId, target: WordTimes) {
        if bridge::ask()
            .missing_for_speech(&[&PARAKEET_ULTRA_GGUF])
            .is_empty()
        {
            if let Some(request) = self
                .project()
                .and_then(|p| target.command(p, sheet_id, false))
            {
                self.send_request(request);
                self.export.open_jobs();
            }
        } else {
            self.text.speech.word_times = Some(target);
        }
    }

    fn word_times_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(target) = self.text.speech.word_times else {
            return;
        };
        let needs = bridge::ask().missing_for_speech(&[&PARAKEET_ULTRA_GGUF]);
        let go = match target.cue {
            Some(_) => "Download and Update",
            None => "Download and Synchronize",
        };
        match ask_download(ctx, "word-times-download", &needs, go) {
            Some(true) => {
                if let Some(request) = self
                    .project()
                    .and_then(|p| target.command(p, sheet_id, true))
                {
                    self.send_request(request);
                    self.export.open_jobs();
                }
                self.text.speech.word_times = None;
            }
            Some(false) => self.text.speech.word_times = None,
            None => {}
        }
    }

    pub(crate) fn open_transcribe(&mut self, media: Vec<MediaId>) {
        if !media.is_empty() {
            self.open_hearing(media);
        }
    }

    fn open_hearing(&mut self, media: Vec<MediaId>) {
        if self.project().is_none() {
            return;
        }
        let prefs = bridge::ask().preferences().unwrap_or_default();
        let gpu = prefs.gpu.acceleration;
        self.inspector.reread_looks();
        let model = |i: usize| MODELS[i].0;
        let ready = Ready {
            have: std::array::from_fn(|i| file_of(model(i)).is_none_or(|f| bridge::ask().has(f))),
            key: std::array::from_fn(|i| {
                model(i)
                    .service()
                    .is_none_or(|s| bridge::ask().speech_key(s).is_some())
            }),
            ask: std::array::from_fn(|i| match model(i) {
                SpeechModel::Xai => prefs.services.ask_xai,
                SpeechModel::Google => prefs.services.ask_google,
                _ => false,
            }),
        };
        self.text.speech.dialog = Some(Dialog {
            settings: self.text.speech.last.clone().unwrap_or_default(),
            ready,
            short: std::array::from_fn(|i| {
                let f = file_of(model(i))?;
                gpu.then(|| bridge::ask().short_of_memory(f)).flatten()
            }),
            gpu,
            device: gpu.then(|| bridge::ask().speech_gpu()).flatten(),
            asking: false,
            paying: None,
            paid: false,
            again: false,
            hear: Hear::default(),
            media,
            described: None,
        });
    }

    fn transcribe_media(&mut self, s: &Settings, media: &[MediaId], again: bool, go: Go) {
        let mut speech = SpeechParams {
            download: go.download,
            ..SpeechParams::default()
        };
        hearing(s, &mut speech, go.send, true);
        self.send_request(Request::Media(MediaCommand::MediaTranscribe {
            media: OneOrMany::Many(media.to_vec()),
            stream: 0,
            speech: Box::new(speech),
            again,
        }));
        self.export.open_jobs();
        self.text.speech.last = Some(s.clone());
    }

    fn create_subtitles(
        &mut self,
        sheet_id: &SheetId,
        s: &Settings,
        heard: &[TrackId],
        go: Go,
        from_transcript: bool,
    ) {
        let Some(p) = self.project() else {
            return;
        };
        let range = match s.in_out && marked(p, sheet_id).is_some() {
            true => RangeSpec {
                start: TimeSpec::Keyword(Keyword::In),
                end: RangeEnd::At(TimeSpec::Keyword(Keyword::Out)),
            },
            false => RangeSpec {
                start: TimeSpec::Keyword(Keyword::Start),
                end: RangeEnd::At(TimeSpec::Keyword(Keyword::End)),
            },
        };
        let tracks: Vec<TrackRef> = heard
            .iter()
            .copied()
            .filter(|&id| p.tracks(sheet_id).by_id(id).is_some())
            .map(TrackRef::Id)
            .collect();
        let hear = match (from_transcript, s.each_file(marked(p, sheet_id).is_some())) {
            (true, _) => HearFrom::Transcript,
            (false, true) => HearFrom::Media,
            (false, false) => HearFrom::Mix,
        };
        let mut speech = SpeechParams {
            download: go.download,
            ..SpeechParams::default()
        };
        hearing(s, &mut speech, go.send, false);
        let track = match &s.onto {
            Onto::Highest => None,
            Onto::Track(id) => p
                .subtitle_index_of(sheet_id, *id)
                .map(|_| SubtitleTrackRef::Id(*id)),
            Onto::New => {
                SubtitleSlot::new(p.subtitles(sheet_id).len() + 1).map(SubtitleTrackRef::Slot)
            }
        };
        self.send_request(Request::Subtitles(SubtitlesCommand::SubtitlesTranscribe(
            SubtitlesTranscribe {
                range: Some(range),
                tracks: Some(tracks),
                track,
                look: (!s.plain()).then(|| s.look.clone()),
                chars: Some(s.chars),
                lines: Some(s.lines),
                gap: s.gap,
                hear: Some(hear),
                speech: Box::new(speech),
            },
        )));
        self.export.open_jobs();
        self.text.speech.last = Some(s.clone());
    }

    pub(crate) fn speech_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        self.word_times_window(sheet_id, ctx);
        let Some(mut d) = self.text.speech.dialog.take() else {
            return;
        };
        let Some(p) = self.project_shared() else {
            return;
        };
        let looks = self.inspector.looks(LookKind::Subtitles).to_vec();
        let mut tiles = std::mem::take(&mut self.text.speech.tiles);
        let range = marked(&p, sheet_id);
        let span = match range {
            Some(marks) if d.settings.in_out => marks,
            _ => (0, p.end(sheet_id)),
        };
        let hearing_now = d.hear.heard(&p, sheet_id);
        let heard_media = heard_files(&p, sheet_id, &hearing_now, span, &HashSet::new());
        let untold = heard_files(&p, sheet_id, &hearing_now, span, &self.snap.transcribed);
        let told = d.media.is_empty() && untold.len() < heard_media.len();
        let from_transcript = told && d.settings.transcript;
        let instant = from_transcript && untold.is_empty();
        if instant && d.described.as_ref().is_none_or(|(m, _)| *m != heard_media) {
            d.described = Some((heard_media.clone(), described(&p, &heard_media)));
        }
        let about = d
            .described
            .as_ref()
            .map_or_else(String::new, |(_, t)| t.clone());
        let s = &mut d.settings;
        if let Onto::Track(id) = &s.onto
            && p.subtitle_index_of(sheet_id, *id).is_none()
        {
            s.onto = Onto::Highest;
        }
        let mut heard: Vec<TrackId> = Vec::new();
        let mut open = true;
        let (mut create, mut cancel) = (false, false);
        let transcribing = !d.media.is_empty();
        if (transcribing || (from_transcript && !instant)) && !s.model.times_words() {
            s.model = SpeechModel::default();
        }
        if s.language
            .as_deref()
            .is_some_and(|l| !languages(s.model).contains(&l))
        {
            s.language = None;
        }
        let names: Vec<String> = d
            .media
            .iter()
            .map(|&id| {
                p.media(id)
                    .map_or_else(|| id.to_string(), |m| m.name.clone())
            })
            .collect();
        let kept = d
            .media
            .iter()
            .filter(|id| self.snap.transcribed.contains(*id))
            .count();
        let again = transcribing && kept == d.media.len();
        let title = match transcribing {
            true => "Transcribe Audio",
            false => "Create Subtitles from Audio",
        };
        let ready = d.ready.clone();
        dialog::window(ctx, title, &mut open, |ui| {
            ui.add_enabled_ui(!d.asking && d.paying.is_none(), |ui| {
                if transcribing {
                    let what = match names.as_slice() {
                        [one] => one.clone(),
                        many => files(many.len()),
                    };
                    ui.add(
                        egui::Label::new(dim(format!(
                            "{what} · {}",
                            length(duration(&p, &d.media))
                        )))
                        .truncate(),
                    );
                } else if let Some(Took::Click(l)) = tiles.show(ui, &looks, &s.look) {
                    s.take_look(l);
                }
                dialog::form(ui, "speech-form", |ui| {
                    if told {
                        dialog::row(ui, "Words", |ui| {
                            dialog::switch(ui, |ui| {
                                if ui
                                    .selectable_label(from_transcript, "From Transcript")
                                    .clicked()
                                {
                                    s.transcript = true;
                                }
                                if ui
                                    .selectable_label(!from_transcript, "Choose Model")
                                    .clicked()
                                {
                                    s.transcript = false;
                                }
                            });
                        });
                    }
                    if instant {
                        dialog::row(ui, "Transcript", |ui| {
                            ui.label(dim(about.as_str()));
                        });
                    } else {
                        dialog::row(ui, "Model", |ui| {
                            model_choice(ui, s, &ready, transcribing || from_transcript)
                        });
                        dialog::row(ui, "Language", |ui| language_choice(ui, s));
                        speakers_row(ui, s);
                    }
                    if transcribing {
                        return;
                    }
                    dialog::row(ui, "Range", |ui| {
                        let in_out = s.in_out && range.is_some();
                        dialog::switch(ui, |ui| {
                            if ui.selectable_label(!in_out, "Whole Timeline").clicked() {
                                s.in_out = false;
                            }
                            ui.add_enabled_ui(range.is_some(), |ui| {
                                if ui.selectable_label(in_out, "In–Out").clicked() {
                                    s.in_out = true;
                                }
                            });
                        });
                        let (a, b) = match range {
                            Some(marks) if in_out => marks,
                            _ => (0, p.end(sheet_id)),
                        };
                        ui.label(dim(self.src_tc(b - a)));
                        if range.is_none() {
                            dialog::why(ui, "no In and Out marked");
                        }
                    });
                    heard = dialog::row(ui, "Hear", |ui| d.hear.ui(ui, &p, sheet_id));
                    dialog::row(ui, "Track", |ui| track_choice(ui, s, &p, sheet_id));
                    dialog::row(ui, "Lines", |ui| {
                        dialog::switch(ui, |ui| {
                            ui.selectable_value(&mut s.lines, 1, "Single");
                            ui.selectable_value(&mut s.lines, 2, "Double");
                        });
                        ui.label(dim("up to"));
                        ui.add(Number::new(&mut s.chars).range(1..=60));
                        ui.label(dim("characters"));
                    });
                });
                if let Some(w) = &d.short[index(s.model)]
                    && !instant
                {
                    dialog::warn(ui, format!("{w}; it runs anyway"));
                }
                match &d.device {
                    _ if s.model.paid() || instant => {}
                    _ if !d.gpu => {
                        dialog::note(ui, "Runs on the CPU: GPU acceleration is off");
                    }
                    Some(device) => {
                        dialog::note(ui, format!("Runs on {device}"));
                    }
                    None => {}
                }
                let unusual = match instant {
                    true => s.gap != 0,
                    false => {
                        s.find != FindSpeech::default()
                            || (!transcribing && (s.gap != 0 || !s.from_media))
                            || (s.model == SpeechModel::Xai && s.xai != XaiOptions::default())
                            || !s.keyterms.is_empty()
                            || s.speaker_model != SpeakerModel::Auto
                            || !s.codes.is_empty()
                    }
                };
                dialog::advanced(ui, "speech-advanced", unusual, |ui| {
                    dialog::form(ui, "speech-advanced-form", |ui| {
                        if !transcribing && !from_transcript {
                            dialog::row(ui, "Words From", |ui| words_from(ui, s, range.is_some()));
                        }
                        if !transcribing {
                            dialog::row(ui, "Gap", |ui| {
                                ui.add(Number::new(&mut s.gap).range(0..=10).suffix(" frames"));
                            });
                        }
                        if !instant {
                            find_rows(ui, s);
                            service_rows(ui, s, transcribing);
                        }
                    });
                });
                let wide = match transcribing {
                    true => d.media.iter().filter_map(|&id| p.media(id)).find_map(|m| {
                        vidcut_project::transcript::channels_of(s.model, Some(&s.xai), m, 0).err()
                    }),
                    false => None,
                };
                if let Some(text) = &wide {
                    dialog::warn(ui, text.as_str());
                } else if transcribing {
                    match kept {
                        0 => {}
                        _ if again => {
                            dialog::note(ui, "Already transcribed");
                        }
                        k => {
                            dialog::note(
                                ui,
                                format!("{k} of {} already transcribed", d.media.len()),
                            );
                        }
                    }
                } else if heard.is_empty() {
                    dialog::warn(ui, "Tick a track to hear");
                } else if from_transcript {
                    if !untold.is_empty() {
                        let what = match untold.as_slice() {
                            [one] => p
                                .media(*one)
                                .map_or_else(|| one.to_string(), |m| m.name.clone()),
                            many => files(many.len()),
                        };
                        dialog::note(
                            ui,
                            format!(
                                "Transcribes {what} first ({})",
                                length(duration(&p, &untold))
                            ),
                        );
                    }
                } else if s.each_file(range.is_some()) {
                    let missing = to_transcribe(&p, sheet_id, s, &heard, (0, p.end(sheet_id)));
                    if !missing.is_empty() {
                        let total = heard_files(
                            &p,
                            sheet_id,
                            &heard,
                            (0, p.end(sheet_id)),
                            &HashSet::new(),
                        )
                        .len();
                        let what = match missing.len() {
                            n if n < total => format!("{n} of {total} files"),
                            n => files(n),
                        };
                        let mut text = format!(
                            "Transcribes {what} first ({})",
                            length(duration(&p, &missing))
                        );
                        match missing
                            .iter()
                            .filter(|m| self.snap.transcribed.contains(*m))
                            .count()
                        {
                            0 => {}
                            1 => text.push_str(", replacing a transcript"),
                            n => text.push_str(&format!(", replacing {n} transcripts")),
                        }
                        dialog::note(ui, text);
                    }
                }
                dialog::footer(ui, |ui| {
                    let label = match (transcribing, again) {
                        (true, true) => "Transcribe Again",
                        (true, false) => "Transcribe",
                        (false, _) => "Create",
                    };
                    let can = (transcribing || !heard.is_empty())
                        && (instant || ready.key[index(s.model)])
                        && wide.is_none();
                    create = dialog::main_button(ui, label, can);
                    cancel = ui.button("Cancel").clicked();
                });
            });
        });
        self.text.speech.tiles = tiles;
        let s = d.settings.clone();
        if let Some((secs, mb, what)) = d.paying.clone() {
            let paying = Paying {
                model: s.model,
                what,
                secs,
                mb,
            };
            match ask_payment(ctx, &paying, &mut d.again) {
                Some(true) => {
                    if d.again {
                        let services = match s.model {
                            SpeechModel::Google => ServicesPatch {
                                ask_google: Some(false),
                                ..ServicesPatch::default()
                            },
                            _ => ServicesPatch {
                                ask_xai: Some(false),
                                ..ServicesPatch::default()
                            },
                        };
                        self.send_request(Request::Project(ProjectCommand::PreferencesSet(
                            PreferencesPatch {
                                services: Some(services),
                                ..PreferencesPatch::default()
                            },
                        )));
                    }
                    d.paying = None;
                    d.paid = true;
                    create = true;
                }
                Some(false) => d.paying = None,
                None => {}
            }
        }
        if create && s.model.paid() && !d.paid && !instant {
            let (secs, what) = match from_transcript {
                true => (duration(&p, &untold), files(untold.len())),
                false => self.upload_size(&p, sheet_id, &s, &d, &heard),
            };
            let mb = match transcribing {
                true => d
                    .media
                    .iter()
                    .filter_map(|&id| p.media(id))
                    .map(|m| {
                        let sent =
                            vidcut_project::transcript::channels_of(s.model, Some(&s.xai), m, 0);
                        vidcut_project::transcript::upload_mb(m.info.duration, sent.unwrap_or(1))
                    })
                    .sum(),
                false => vidcut_project::transcript::upload_mb(secs, 1),
            };
            match (secs > 0.0, d.ready.ask[index(s.model)]) {
                (false, _) => {}
                (true, true) => {
                    d.paying = Some((secs, mb, what));
                    create = false;
                }
                (true, false) => d.paid = true,
            }
        }
        let files_wanted = match instant {
            true => Vec::new(),
            false => wanted(&s),
        };
        if create {
            let i = index(s.model);
            d.ready.have[i] = file_of(s.model).is_none_or(|f| bridge::ask().has(f));
            if bridge::ask().missing_for_speech(&files_wanted).is_empty() {
                let go = Go {
                    download: false,
                    send: d.paid,
                };
                match transcribing {
                    true => self.transcribe_media(&s, &d.media, again, go),
                    false => self.create_subtitles(sheet_id, &s, &heard, go, from_transcript),
                }
                return;
            }
            d.asking = true;
        }
        if d.asking {
            let needs = bridge::ask().missing_for_speech(&files_wanted);
            let go = match transcribing {
                true => "Download and Transcribe",
                false => "Download and Create",
            };
            match ask_download(ctx, "speech-download", &needs, go) {
                Some(true) => {
                    let go = Go {
                        download: true,
                        send: d.paid,
                    };
                    match transcribing {
                        true => self.transcribe_media(&s, &d.media, again, go),
                        false => self.create_subtitles(sheet_id, &s, &heard, go, from_transcript),
                    }
                    return;
                }
                Some(false) => {
                    d.asking = false;
                    d.paid = false;
                }
                None => {}
            }
        }
        if open && !cancel {
            self.text.speech.dialog = Some(d);
        } else {
            self.text.speech.last = Some(d.settings);
        }
    }

    fn upload_size(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        s: &Settings,
        d: &Dialog,
        heard: &[TrackId],
    ) -> (f64, String) {
        if !d.media.is_empty() {
            return (duration(p, &d.media), files(d.media.len()));
        }
        let (a, b) = match marked(p, sheet_id) {
            Some(marks) if s.in_out => marks,
            _ => (0, p.end(sheet_id)),
        };
        match s.each_file(marked(p, sheet_id).is_some()) {
            true => {
                let media = to_transcribe(p, sheet_id, s, heard, (a, b));
                (duration(p, &media), files(media.len()))
            }
            false => ((b - a) as f64 / p.fps().as_f64(), "The mix".into()),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Go {
    download: bool,
    send: bool,
}

#[cfg(test)]
mod tests {
    use super::{files, length, split_list};

    #[test]
    fn one_file_is_singular() {
        assert_eq!(files(1), "1 file");
    }

    #[test]
    fn several_files_are_plural() {
        assert_eq!(files(3), "3 files");
    }

    #[test]
    fn a_length_under_an_hour_reads_in_minutes_and_seconds() {
        assert_eq!(length(754.4), "12 min 34 s");
    }

    #[test]
    fn key_terms_part_at_commas() {
        assert_eq!(split_list("Grok, xAI ,,"), ["Grok", "xAI"]);
    }
}
