use std::path::PathBuf;
use vidcut_project::model::SheetId;

use crate::bridge::{self, FontNames, Fonts};
use eframe::egui::{self, Key, RichText};
use vidcut_commands::{
    AnyTrackRef, CueRef, MediaAdd, MediaCommand, OneOrMany, ProjectCommand, Request, SelectionSet,
    SoundCommand, SubtitleTrackRef, SubtitlesAdd, SubtitlesCommand, SubtitlesExport, SubtitlesSet,
    TimelineCommand, TrackSet,
};
use vidcut_project::model::{
    Cue, CueId, LetterCase, MediaId, Place, Project, Settings, SpeakerPaint, Speakers,
    SubtitleAlign, SubtitleStyle, SubtitleTrack, SubtitleTrackId, SubtitleWords, Title,
    TitleAnchor, WordsShow,
};
use vidcut_project::time::{Rational, TimeSpec};
use vidcut_settings::looks::{LookKind, Styled, SubtitleLook};

use crate::bridge::{Answer, PlayerId};
use crate::export::{Ask, Picked};
use crate::folders::Kind;
use crate::inspector::looks::{Parts, Picker, TextFields, Usual, kept_plain, plain};
use crate::workspace::{Workspace, dim};
use crate::{dialog, theme};
use vidcut_project::lookup;

#[derive(Debug)]
pub(super) struct CueDialog {
    pub(super) cue: CueId,
    pub(super) text: String,
    pub(super) place: Place,
    speaker: Option<String>,
    color: String,
    person_name: String,
    align: Option<SubtitleAlign>,
    anchor: Option<TitleAnchor>,
    across: String,
    down: String,
    fields: TextFields,
    margin: String,
    bold: bool,
    case: Option<LetterCase>,
    word: Option<usize>,
    kept: Option<SubtitleStyle>,
    base: SubtitleStyle,
    track: SubtitleStyle,
    frame: [f64; 2],
    error: String,
    loaded: bool,
    focus: bool,
    select: bool,
    dirty: bool,
    pending: Pending,
    times: Times,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    In,
    Out,
}

#[derive(Debug, Default)]
struct Times {
    typing: Option<(Edge, String)>,
    select: bool,
    held: Option<(i64, i64)>,
}

#[derive(Debug, Default)]
struct Pending {
    sent: Vec<Answer>,
    landed: u64,
}

impl Pending {
    fn waiting(&mut self, rev: u64) -> bool {
        let landed = &mut self.landed;
        self.sent.retain(|a| match a.take() {
            Some(Ok(r)) => {
                *landed = (*landed).max(r.rev);
                false
            }
            Some(Err(_)) => false,
            None => true,
        });
        !self.sent.is_empty() || rev < self.landed
    }
}

#[derive(Debug)]
pub(super) struct Landing {
    typing: Typing,
    person_name: String,
    pending: Pending,
}

impl Landing {
    pub(super) fn cue_text(&self) -> (CueId, &str) {
        (self.typing.cue, &self.typing.text)
    }
}

impl CueDialog {
    fn new(cue: CueId, frame: [f64; 2], focus: bool) -> Self {
        Self {
            cue,
            text: String::new(),
            place: Place::default(),
            speaker: None,
            color: String::new(),
            person_name: String::new(),
            align: None,
            anchor: None,
            across: String::new(),
            down: String::new(),
            fields: TextFields::default(),
            margin: String::new(),
            bold: false,
            case: None,
            word: None,
            kept: None,
            base: SubtitleStyle::default(),
            track: SubtitleStyle::default(),
            frame,
            error: String::new(),
            loaded: false,
            focus,
            select: false,
            dirty: false,
            pending: Pending::default(),
            times: Times::default(),
        }
    }

    fn load(&mut self, speakers: &Speakers, c: &Cue) {
        self.text = c.text.clone();
        self.place = c.place;
        self.color = c.color.clone().unwrap_or_default();
        self.take_person(speakers, c.speaker.clone());
        self.word = None;
        self.kept = c.style.clone();
        self.apply_style(c.style.as_ref());
        self.loaded = true;
    }

    fn resume(&mut self, l: Landing) {
        self.text = l.typing.text;
        self.place = l.typing.place;
        self.speaker = l.typing.speaker;
        self.color = l.typing.color.unwrap_or_default();
        self.person_name = l.person_name;
        self.word = l.typing.word;
        self.kept = l.typing.style.clone();
        let shown = match l.typing.word {
            Some(_) => l.typing.word_style.as_ref(),
            None => l.typing.style.as_ref(),
        };
        self.apply_style(shown);
        self.pending = l.pending;
    }

    fn apply_style(&mut self, style: Option<&SubtitleStyle>) {
        let own = style.cloned().unwrap_or_default();
        self.align = own.align;
        self.anchor = own.anchor;
        [self.across, self.down] = position_text(own.position, self.frame);
        self.fields = TextFields::load(&Parts::of_subtitles(&own, self.frame));
        self.margin = percent(own.margin);
        self.bold = own.bold == Some(true);
        self.case = own.case;
        self.base = own;
        self.error.clear();
    }

    fn take_person(&mut self, speakers: &Speakers, person: Option<String>) {
        self.person_name = person_name(speakers, person.as_deref());
        self.speaker = person;
    }

    fn state(&self) -> (Typing, String, LookRaw) {
        (self.typing(), self.person_name.clone(), self.raw())
    }

    fn raw(&self) -> LookRaw {
        LookRaw {
            align: self.align,
            anchor: self.anchor,
            across: self.across.clone(),
            down: self.down.clone(),
            fields: self.fields.clone(),
            margin: self.margin.clone(),
            bold: self.bold,
            case: self.case,
        }
    }

    fn own_style(&self) -> Result<Option<SubtitleStyle>, String> {
        let style = self.cue_style()?;
        let checked = lookup::subtitles::checked_style(&style).map_err(|e| e.message)?;
        Ok((!checked.is_empty()).then_some(checked))
    }

    fn cue_style(&self) -> Result<SubtitleStyle, String> {
        let parts = self
            .fields
            .parts(&Parts::of_subtitles(&self.base, self.frame), None)?;
        let mut style = SubtitleStyle {
            font: parts.font,
            size: parts.size,
            color: parts.color,
            outline: parts.outline,
            background: parts.background,
            margin: kept_number(&self.margin, self.base.margin, "margin")?,
            bold: self.bold.then_some(true),
            case: self.case,
            shadow: parts.shadow,
            words: self.base.words.clone(),
            speaker_color: self.base.speaker_color,
            align: self.align,
            anchor: self.anchor,
            position: None,
        };
        let look = self.track.for_cue(Some(&style));
        let usual = look
            .position
            .unwrap_or_else(|| look.usual_position(self.place));
        style.position = position_of(
            [&self.across, &self.down],
            self.base.position,
            usual,
            self.frame,
        )?;
        Ok(style)
    }

    fn typing(&self) -> Typing {
        let edited = self.own_style().unwrap_or_else(|_| {
            let style = self.base.clone();
            (!style.is_empty()).then_some(style)
        });
        let (style, word_style) = match self.word {
            None => (edited, None),
            Some(_) => (self.kept.clone(), edited),
        };
        Typing {
            cue: self.cue,
            text: self.text.clone(),
            place: self.place,
            speaker: self.speaker.clone(),
            color: field(&self.color),
            style,
            word: self.word,
            word_style,
        }
    }
}

fn position_text(position: Option<[f64; 2]>, [w, h]: [f64; 2]) -> [String; 2] {
    [
        plain(position.map(|p| p[0] * w)),
        plain(position.map(|p| (1.0 - p[1]) * h)),
    ]
}

fn position_of(
    [across, down]: [&str; 2],
    stored: Option<[f64; 2]>,
    usual: [f64; 2],
    [w, h]: [f64; 2],
) -> Result<Option<[f64; 2]>, String> {
    let [was_x, was_y] = position_text(stored, [w, h]);
    let x = if across.trim() == was_x {
        stored.map(|p| p[0])
    } else {
        kept_plain(across, None, "Position X")?
            .map(|v| (v / w).clamp(Title::ACROSS.0, Title::ACROSS.1))
    };
    let y = if down.trim() == was_y {
        stored.map(|p| p[1])
    } else {
        kept_plain(down, None, "Position Y")?
            .map(|v| (1.0 - v / h).clamp(Title::DOWN.0, Title::DOWN.1))
    };
    Ok(match (x, y) {
        (None, None) => None,
        (x, y) => Some([x.unwrap_or(usual[0]), y.unwrap_or(usual[1])]),
    })
}

fn raw_of(style: Option<&SubtitleStyle>, frame: [f64; 2]) -> LookRaw {
    let own = style.cloned().unwrap_or_default();
    let [across, down] = position_text(own.position, frame);
    LookRaw {
        align: own.align,
        anchor: own.anchor,
        across,
        down,
        fields: TextFields::load(&Parts::of_subtitles(&own, frame)),
        margin: percent(own.margin),
        bold: own.bold == Some(true),
        case: own.case,
    }
}

#[derive(Debug, Clone, PartialEq)]
struct LookRaw {
    align: Option<SubtitleAlign>,
    anchor: Option<TitleAnchor>,
    across: String,
    down: String,
    fields: TextFields,
    margin: String,
    bold: bool,
    case: Option<LetterCase>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Typing {
    cue: CueId,
    text: String,
    place: Place,
    speaker: Option<String>,
    color: Option<String>,
    style: Option<SubtitleStyle>,
    word: Option<usize>,
    word_style: Option<SubtitleStyle>,
}

fn person_name(speakers: &Speakers, person: Option<&str>) -> String {
    person
        .and_then(|k| speakers.names.get(k).cloned())
        .unwrap_or_default()
}

fn settled(
    id: CueId,
    speakers: &Speakers,
    c: &Cue,
    word: Option<usize>,
    frame: [f64; 2],
) -> (Typing, String, LookRaw) {
    let color = c.color.clone().unwrap_or_default();
    let word_style = word.and_then(|i| c.words.get(i).and_then(|w| w.style.clone()));
    let fields = match word {
        None => c.style.clone(),
        Some(_) => word_style.clone(),
    };
    (
        Typing {
            cue: id,
            text: c.text.clone(),
            place: c.place,
            speaker: c.speaker.clone(),
            color: field(&color),
            style: c.style.clone(),
            word,
            word_style,
        },
        person_name(speakers, c.speaker.as_deref()),
        raw_of(fields.as_ref(), frame),
    )
}

fn cue_copies(dirty: bool, loaded: bool, current: bool) -> bool {
    !loaded || (!dirty && !current)
}

fn cue_saves(dirty: bool, commit: bool) -> bool {
    dirty && commit
}

fn frame_of(s: &Settings) -> [f64; 2] {
    [f64::from(s.width), f64::from(s.height)]
}

fn people(p: &Project, sheet_id: &SheetId) -> Vec<(String, String)> {
    let mut keys: Vec<&String> = p
        .subtitles(sheet_id)
        .iter()
        .flat_map(|t| t.cues.iter().filter_map(|c| c.speaker.as_ref()))
        .chain(p.speakers.names.keys())
        .chain(p.speakers.colors.keys())
        .collect();
    keys.sort();
    keys.dedup();
    let mut out: Vec<(String, String)> = keys
        .into_iter()
        .map(|k| (k.clone(), p.speakers.name(k)))
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

fn beside(p: &Project, sheet_id: &SheetId, cue: CueId, by: isize) -> Option<(CueId, i64)> {
    let (t, c) = p.find_cue(sheet_id, cue)?;
    let near = p.subtitles(sheet_id)[t]
        .cues
        .get(c.checked_add_signed(by)?)?;
    Some((near.id, near.start))
}

fn edge_field(
    ui: &mut egui::Ui,
    t: &mut Times,
    (edge, salt): (Edge, (&str, CueId)),
    shown: String,
    width: f32,
) -> Option<String> {
    let mine = matches!(&t.typing, Some((e, _)) if *e == edge);
    let mut text = match &t.typing {
        Some((e, typed)) if *e == edge => typed.clone(),
        _ => shown,
    };
    let out = egui::TextEdit::singleline(&mut text)
        .id_salt(salt)
        .desired_width(width)
        .clip_text(false)
        .show(ui);
    let r = &out.response;
    if r.has_focus() {
        t.select |= !mine;
        if t.select && !ui.input(|i| i.pointer.any_down()) {
            dialog::select_all(ui.ctx(), out.state, r.id, &text);
            t.select = false;
        }
        t.typing = Some((edge, text));
        return None;
    }
    if !mine {
        return None;
    }
    let (_, typed) = t.typing.take()?;
    if !r.lost_focus() {
        return None;
    }
    let esc = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
    (!esc).then_some(typed)
}

fn typed_frame(
    p: &Project,
    sheet_id: &SheetId,
    text: &str,
    base: i64,
    (playhead, dropped): (i64, i64),
) -> Option<i64> {
    let shown = p.timecode(base);
    let digits = p.fps().frame_digits();
    let spec = crate::viewer::timecode_input(text, &shown, dropped, digits)?;
    let sign = match text.trim().chars().next() {
        Some(c @ ('+' | '-')) => c.to_string(),
        _ => String::new(),
    };
    let spec = TimeSpec::parse(&format!("{sign}{spec}")).ok()?;
    p.time_context(sheet_id, Some(playhead))
        .resolve_from(&spec, base)
        .ok()
}

fn enters_neighbor(cues: &[Cue], id: CueId, was: (i64, i64), at: i64) -> bool {
    cues.iter().any(|c| {
        c.id != id && c.start < at && at < c.end() && (c.end() <= was.0 || c.start >= was.1)
    })
}

fn overwrite_requests(
    cues: &[Cue],
    id: Option<CueId>,
    was: (i64, i64),
    now: (i64, i64),
) -> Vec<Request> {
    let (from, to) = if now.0 < was.0 {
        (now.0, was.0)
    } else if now.1 > was.1 {
        (was.1, now.1)
    } else {
        return Vec::new();
    };
    let mut commands = Vec::new();
    let mut gone = Vec::new();
    for c in cues.iter().filter(|c| Some(c.id) != id) {
        let (start, end) = (c.start, c.end());
        if end <= from || start >= to {
            continue;
        }
        match (start < from, end > to) {
            (false, false) => gone.push(c.id),
            (true, false) => {
                let mut set = SubtitlesSet::new(CueRef::Id(c.id));
                set.end = Some(TimeSpec::Frames(from));
                commands.push(Request::Subtitles(SubtitlesCommand::SubtitlesSet(set)));
            }
            (false, true) => {
                let mut set = SubtitlesSet::new(CueRef::Id(c.id));
                set.start = Some(TimeSpec::Frames(to));
                commands.push(Request::Subtitles(SubtitlesCommand::SubtitlesSet(set)));
            }
            (true, true) => {}
        }
    }
    if !gone.is_empty() {
        commands.push(Request::Subtitles(SubtitlesCommand::SubtitlesRemove {
            cues: OneOrMany::Many(gone.into_iter().map(CueRef::Id).collect()),
        }));
    }
    commands
}

pub(crate) fn new_cue(
    p: &Project,
    sheet_id: &SheetId,
    track: Option<SubtitleTrackId>,
    at: i64,
) -> Request {
    let on = match track {
        Some(t) => p.subtitle_index_of(sheet_id, t),
        None => lookup::subtitles::usual_track(p, sheet_id),
    };
    let mut add = SubtitlesAdd::new(NEW_TEXT);
    add.at = Some(TimeSpec::Frames(at));
    if let (Some(id), Some(_)) = (track, on) {
        add.track = Some(SubtitleTrackRef::Id(id));
    }
    let first = Request::Subtitles(SubtitlesCommand::SubtitlesAdd(add));
    let mut commands = vec![first];
    if let Some(ti) = on {
        let end = at + lookup::subtitles::default_length(p);
        let cues = &p.subtitles(sheet_id)[ti].cues;
        commands.extend(overwrite_requests(cues, None, (at, at), (at, end)));
        for c in cues.iter().filter(|c| c.start < at && c.end() > end) {
            commands.push(Request::Subtitles(SubtitlesCommand::SubtitlesSplit {
                cue: CueRef::Id(c.id),
                at: Some(TimeSpec::Frames(end)),
            }));
            let mut set = SubtitlesSet::new(CueRef::Id(c.id));
            set.end = Some(TimeSpec::Frames(at));
            commands.push(Request::Subtitles(SubtitlesCommand::SubtitlesSet(set)));
        }
    }
    if commands.len() == 1 {
        return commands.pop().unwrap();
    }
    let label = bridge::ask().label(&commands[0], p, sheet_id);
    Request::Project(ProjectCommand::Apply {
        commands,
        label: Some(label),
    })
}

const NEW_TEXT: &str = "Subtitle";
const LIST_ROWS: f32 = 5.0;
const PAD: f32 = 6.0;
const GAP: f32 = 10.0;

fn shown_text(text: &str) -> String {
    vidcut_project::subtitles::plain(&vidcut_project::subtitles::normalize(text))
}

fn per_second(characters: usize, frames: i64, fps: Rational) -> u64 {
    let read = characters as u64 * fps.num().unsigned_abs();
    let shown = frames.max(1).unsigned_abs() * fps.den().unsigned_abs();
    read.div_ceil(shown)
}

struct Columns {
    number: f32,
    times: f32,
    cps: f32,
}

impl Columns {
    fn text_span(&self, left: f32, right: f32) -> (f32, f32) {
        let x = left + PAD + self.number + GAP + self.times + GAP;
        (x, right - PAD - self.cps - GAP - x)
    }
}

struct ListRow<'a> {
    number: usize,
    times: [String; 2],
    text: &'a str,
    cps: u64,
    on: bool,
}

fn two_lines(
    ui: &egui::Ui,
    text: &str,
    width: f32,
    font: egui::FontId,
    color: egui::Color32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), font, color, width.max(8.0));
    job.wrap.max_rows = 2;
    job.wrap.overflow_character = Some('…');
    ui.painter().layout_job(job)
}

fn list_heading(ui: &mut egui::Ui, width: f32, cols: &Columns, font: &egui::FontId) {
    let height = ui.text_style_height(&egui::TextStyle::Body);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let faint = theme::colors().text_dim;
    let painter = ui.painter();
    let at = |text: &str, x: f32, right: bool| {
        let g = painter.layout_no_wrap(text.to_string(), font.clone(), faint);
        let x = if right { x - g.size().x } else { x };
        painter.galley(egui::pos2(x, rect.top()), g, faint);
    };
    let left = rect.left() + PAD;
    at("#", left + cols.number, true);
    at("Time In/Out", left + cols.number + GAP, false);
    at(
        "Caption",
        cols.text_span(rect.left(), rect.right()).0,
        false,
    );
    at("CPS", rect.right() - PAD, true);
}

fn cue_row(
    ui: &mut egui::Ui,
    height: f32,
    cols: &Columns,
    row: &ListRow,
    font: &egui::FontId,
) -> bool {
    let (rect, r) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::click(),
    );
    let [start, end] = &row.times;
    r.widget_info(|| {
        let what = format!(
            "{} {start} {end} {}",
            row.number,
            row.text.replace('\n', " / ")
        );
        egui::WidgetInfo::selected(egui::Role::Button, true, row.on, what)
    });
    let c = theme::colors();
    let (ink, faint) = if row.on {
        ui.painter().rect_filled(rect, 3.0, c.selection);
        (c.selected_text, c.selected_text)
    } else {
        if r.hovered() {
            ui.painter()
                .rect_filled(rect, 3.0, c.text.gamma_multiply(0.07));
        }
        (c.text, c.text_dim)
    };
    let (x, width) = cols.text_span(rect.left(), rect.right());
    let shown = two_lines(ui, row.text, width, font.clone(), ink);
    let painter = ui.painter();
    let mid = rect.center().y;
    painter.galley(egui::pos2(x, mid - shown.size().y / 2.0), shown, ink);
    let at_right = |text: String, x: f32| {
        let g = painter.layout_no_wrap(text, font.clone(), faint);
        painter.galley(egui::pos2(x - g.size().x, mid - g.size().y / 2.0), g, faint);
    };
    at_right(row.number.to_string(), rect.left() + PAD + cols.number);
    at_right(row.cps.to_string(), rect.right() - PAD);
    let line = (height - PAD) / 2.0;
    let x = rect.left() + PAD + cols.number + GAP;
    for (i, tc) in row.times.iter().enumerate() {
        let g = painter.layout_no_wrap(tc.clone(), font.clone(), faint);
        let y = rect.top() + PAD / 2.0 + i as f32 * line;
        painter.galley(egui::pos2(x, y), g, faint);
    }
    r.clicked()
}

#[derive(Debug)]
pub(super) struct TrackDialog {
    track: SubtitleTrackId,
    name: String,
    language: String,
    hint: String,
    fields: TextFields,
    margin: String,
    bold: bool,
    case: Option<LetterCase>,
    show: Option<WordsShow>,
    spoken: String,
    pop: String,
    paint: Option<SpeakerPaint>,
    align: Option<SubtitleAlign>,
    anchor: Option<TitleAnchor>,
    across: String,
    down: String,
    base: SubtitleStyle,
    frame: [f64; 2],
    dirty: bool,
    from: Option<(Option<String>, Option<String>, SubtitleStyle)>,
    error: String,
    hover_font: Option<String>,
    preview: Option<SubtitleStyle>,
    picker: Picker,
}

impl TrackDialog {
    fn load(&mut self, s: &SubtitleStyle) {
        self.fields = TextFields::load(&Parts::of_subtitles(s, self.frame));
        self.margin = percent(s.margin);
        self.bold = s.bold == Some(true);
        self.case = s.case;
        self.show = s.words.as_ref().map(|w| w.show.unwrap_or_default());
        self.spoken = s
            .words
            .as_ref()
            .and_then(|w| w.color.clone())
            .unwrap_or_default();
        self.pop = percent(s.words.as_ref().and_then(|w| w.pop));
        self.paint = s.speaker_color;
        self.align = s.align;
        self.anchor = s.anchor;
        [self.across, self.down] = position_text(s.position, self.frame);
        self.base = s.clone();
    }
}

const CASES: [(Option<LetterCase>, &str); 3] = [
    (None, "As typed"),
    (Some(LetterCase::Upper), "Capitals"),
    (Some(LetterCase::Lower), "Small letters"),
];

const SHOWS: [(Option<WordsShow>, &str); 4] = [
    (None, "All at once"),
    (Some(WordsShow::Highlight), "Highlight the spoken word"),
    (Some(WordsShow::Reveal), "Reveal words as spoken"),
    (Some(WordsShow::Word), "Only the spoken word"),
];

const PAINTS: [(Option<SpeakerPaint>, &str); 4] = [
    (None, "Usual"),
    (Some(SpeakerPaint::Text), "Color the text"),
    (Some(SpeakerPaint::Spoken), "Color the spoken word"),
    (Some(SpeakerPaint::None), "No colors"),
];

pub(super) type SubtitlesKey = (
    u64,
    Option<SubtitleTrackId>,
    Vec<Typing>,
    Option<SubtitleStyle>,
);

pub(crate) fn format_name(f: vidcut_project::model::SubtitleFileFormat) -> &'static str {
    match f {
        vidcut_project::model::SubtitleFileFormat::Srt => "SRT",
        vidcut_project::model::SubtitleFileFormat::Srtx => "SRTX",
        vidcut_project::model::SubtitleFileFormat::Vtt => "WebVTT",
        vidcut_project::model::SubtitleFileFormat::Ttml => "TTML",
    }
}

pub(super) enum Files {
    PickImport(Picked),
    Importing(Ask, PathBuf),
    Added(MediaId, String),
    PickExport(Picked, SubtitleTrackId),
    Exporting(Ask),
}

impl std::fmt::Debug for Files {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::PickImport(_) => "PickImport",
            Self::Importing(..) => "Importing",
            Self::Added(..) => "Added",
            Self::PickExport(..) => "PickExport",
            Self::Exporting(_) => "Exporting",
        })
    }
}

const PLACES: [(Place, &str); 3] = [
    (Place::Bottom, "Bottom"),
    (Place::Middle, "Middle"),
    (Place::Top, "Top"),
];

const CUE_ALIGNS: [(Option<SubtitleAlign>, &str); 4] = [
    (None, "Track"),
    (Some(SubtitleAlign::Left), "Left"),
    (Some(SubtitleAlign::Center), "Center"),
    (Some(SubtitleAlign::Right), "Right"),
];

const TRACK_ALIGNS: [(Option<SubtitleAlign>, &str); 3] = [
    (None, "Center"),
    (Some(SubtitleAlign::Left), "Left"),
    (Some(SubtitleAlign::Right), "Right"),
];

pub(crate) fn percent(v: Option<f64>) -> String {
    let Some(n) = v else {
        return String::new();
    };
    let p = n * 100.0;
    let s = format!("{p:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn number(raw: &str, what: &str) -> Result<Option<f64>, String> {
    let t = raw.trim().trim_end_matches('%').trim();
    if t.is_empty() {
        return Ok(None);
    }
    t.parse::<f64>()
        .map(|n| Some(n / 100.0))
        .map_err(|_| format!("{what} is a percent, such as 5.5"))
}

pub(crate) fn field(raw: &str) -> Option<String> {
    let t = raw.trim();
    (!t.is_empty()).then(|| t.to_string())
}

pub(crate) fn kept_number(
    shown: &str,
    stored: Option<f64>,
    what: &str,
) -> Result<Option<f64>, String> {
    if shown.trim() == percent(stored) {
        Ok(stored)
    } else {
        number(shown, what)
    }
}

pub(crate) fn filled(shown: &str, stored: Option<f64>) -> String {
    if shown.trim().is_empty() {
        percent(stored)
    } else {
        shown.to_string()
    }
}

fn style_of(d: &TrackDialog) -> Result<SubtitleStyle, String> {
    let stored = &d.base;
    let was = Parts::of_subtitles(stored, d.frame);
    let parts = d
        .fields
        .colors_kept(&was)
        .refilled(&was)
        .parts(&was, Some("#000000"))?;
    let words = match d.show {
        Some(show) => {
            let pop = stored.words.as_ref().and_then(|w| w.pop);
            Some(SubtitleWords {
                show: Some(show),
                color: field(&d.spoken),
                pop: kept_number(&filled(&d.pop, pop), pop, "pop")?,
            })
        }
        None => None,
    };
    let [was_x, was_y] = position_text(stored.position, d.frame);
    let or_was = |shown: &str, was: String| {
        if shown.trim().is_empty() {
            was
        } else {
            shown.to_string()
        }
    };
    let across = or_was(&d.across, was_x);
    let down = or_was(&d.down, was_y);
    let mut style = SubtitleStyle {
        font: parts.font,
        size: parts.size,
        color: parts.color,
        outline: parts.outline,
        background: parts.background,
        margin: kept_number(&filled(&d.margin, stored.margin), stored.margin, "margin")?,
        bold: d.bold.then_some(true),
        case: d.case,
        shadow: parts.shadow,
        words,
        speaker_color: d.paint,
        align: d.align,
        anchor: d.anchor,
        position: None,
    };
    let usual = style.usual_position(Place::Bottom);
    style.position = position_of([&across, &down], stored.position, usual, d.frame)?;
    lookup::subtitles::checked_style(&style).map_err(|e| e.message)
}

pub(crate) fn swatch(ui: &mut egui::Ui, text: &mut String, usual: [u8; 3]) -> bool {
    let mut rgb = vidcut_project::subtitles::color(text)
        .and_then(|c| vidcut_project::subtitles::rgb(&c))
        .unwrap_or(usual);
    let changed = ui.color_edit_button_srgb(&mut rgb).changed();
    if changed {
        let [r, g, b] = rgb;
        *text = format!("#{r:02x}{g:02x}{b:02x}");
    }
    changed
}

#[derive(Debug)]
pub(crate) struct FontChoices {
    fonts: Fonts,
    names: FontNames,
}

impl std::ops::Deref for FontChoices {
    type Target = FontNames;

    fn deref(&self) -> &FontNames {
        &self.names
    }
}

impl FontChoices {
    fn of(fonts: Fonts) -> Self {
        Self {
            names: bridge::ask().font_names(&fonts),
            fonts,
        }
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.known.contains(&name.trim().to_lowercase())
    }
}

pub(crate) fn show_fonts(ctx: &egui::Context, fonts: Fonts) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("gui-fonts"), fonts));
}

pub(crate) fn shown_fonts(ctx: &egui::Context) -> Fonts {
    ctx.data(|d| d.get_temp(egui::Id::unique("gui-fonts")))
        .unwrap_or_default()
}

pub(crate) fn cached_font_choices(ctx: &egui::Context) -> std::sync::Arc<FontChoices> {
    let key = egui::Id::unique("gui-font-choices");
    let fonts = shown_fonts(ctx);
    if let Some(cached) = ctx.data(|d| d.get_temp::<std::sync::Arc<FontChoices>>(key))
        && !cached.all.is_empty()
        && cached.fonts == fonts
    {
        return cached;
    }
    let next = std::sync::Arc::new(FontChoices::of(fonts));
    ctx.data_mut(|d| d.insert_temp(key, next.clone()));
    next
}

pub(crate) fn font_list_hover(
    ui: &mut egui::Ui,
    salt: &str,
    font: &mut String,
    choices: &FontChoices,
) -> (bool, Option<String>) {
    let mut changed = false;
    let mut hovered = None;
    if choices.all.is_empty() && choices.project.is_empty() {
        return (changed, hovered);
    }
    let mut pick_from = |ui: &mut egui::Ui, names: &[String]| {
        let needle = font.trim().to_lowercase();
        for name in names {
            let r = ui.selectable_label(name.trim().to_lowercase() == needle, name);
            if r.hovered() {
                hovered = Some(name.clone());
            }
            if r.clicked() {
                *font = name.clone();
                changed = true;
            }
        }
    };
    egui::ComboBox::from_id_salt(salt)
        .selected_text("")
        .width(0.0)
        .show_ui(ui, |ui| {
            if !choices.project.is_empty() {
                ui.label("Project Fonts");
                pick_from(ui, &choices.project);
                ui.separator();
            }
            pick_from(ui, &choices.all);
        });
    (changed, hovered)
}

pub(crate) fn font_list(
    ui: &mut egui::Ui,
    salt: &str,
    font: &mut String,
    choices: &FontChoices,
) -> bool {
    font_list_hover(ui, salt, font, choices).0
}

impl Workspace {
    fn typed(&self, sheet_id: &SheetId, d: &CueDialog) -> Result<Option<SubtitlesSet>, String> {
        let cue = self
            .project()
            .and_then(|p| p.cue(sheet_id, d.cue).cloned())
            .ok_or_else(String::new)?;
        let mut set = SubtitlesSet::new(CueRef::Id(d.cue));
        let mut changed = false;
        if vidcut_project::subtitles::normalize(&d.text) != cue.text {
            set.text = Some(d.text.clone());
            changed = true;
        }
        if d.place != cue.place {
            set.place = Some(d.place);
            changed = true;
        }
        if d.speaker != cue.speaker {
            set.speaker = Some(d.speaker.clone().unwrap_or_default());
            changed = true;
        }
        let own = field(&d.color);
        if own != cue.color {
            set.color = Some(own.unwrap_or_default());
            changed = true;
        }
        if d.word.is_none() {
            let style = d.own_style()?;
            if style != cue.style {
                set.style = Some(style.unwrap_or_default());
                changed = true;
            }
        }
        Ok(changed.then_some(set))
    }

    fn save_cue(&mut self, sheet_id: &SheetId, d: &mut CueDialog) -> Vec<Answer> {
        let mut sent = Vec::new();
        match self.typed(sheet_id, d) {
            Ok(Some(set)) => {
                d.error.clear();
                sent.push(self.send_request_answered(Request::Subtitles(
                    SubtitlesCommand::SubtitlesSet(set),
                )));
            }
            Ok(None) => d.error.clear(),
            Err(e) if e.is_empty() => {}
            Err(e) => d.error = e,
        }
        if d.error.is_empty()
            && let Some(index) = d.word
            && let Ok(style) = d.own_style()
        {
            let stored = self
                .project()
                .and_then(|p| p.cue(sheet_id, d.cue))
                .and_then(|c| c.words.get(index).and_then(|w| w.style.clone()));
            if style != stored {
                sent.push(self.send_request_answered(Request::Subtitles(
                    SubtitlesCommand::SubtitlesSetWord {
                        cue: CueRef::Id(d.cue),
                        word: index,
                        style: style.unwrap_or_default(),
                    },
                )));
            }
        }
        let Some(person) = d.speaker.clone() else {
            return sent;
        };
        let stored = self
            .project()
            .map(|p| person_name(&p.speakers, Some(&person)));
        let name = d.person_name.trim();
        if stored.is_some_and(|s| s != name) {
            sent.push(
                self.send_request_answered(Request::Sound(SoundCommand::SpeakersSet {
                    person,
                    name: Some(name.to_string()),
                    color: None,
                })),
            );
        }
        sent
    }

    pub(crate) fn open_cue(&mut self, sheet_id: &SheetId, id: CueId) {
        self.open_inspector();
        self.inspect_cue(sheet_id, id, true);
    }

    pub(crate) fn close_cue_form(&mut self, sheet_id: &SheetId) {
        let Some(mut d) = self.text.cue_dialog.take() else {
            return;
        };
        if d.dirty {
            let sent = self.save_cue(sheet_id, &mut d);
            d.pending.sent.extend(sent);
        }
        let rev = self.project().map_or(0, |p| p.rev);
        if d.pending.waiting(rev) {
            self.text.cue_landings.push(Landing {
                typing: d.typing(),
                person_name: d.person_name,
                pending: d.pending,
            });
        }
    }

    pub(crate) fn close_track_form(&mut self) {
        if let Some(d) = self.text.track_dialog.take().filter(|d| d.dirty)
            && let Ok(Some(set)) = self.track_set(&d)
        {
            self.send_request(Request::Timeline(TimelineCommand::TrackSet(set)));
        }
    }

    fn track_set(&self, d: &TrackDialog) -> Result<Option<TrackSet>, String> {
        let p = self.project().ok_or_else(String::new)?;
        let sheet = p.open_sheet();
        let at = p
            .subtitle_index_of(&sheet, d.track)
            .ok_or_else(String::new)?;
        let t = &p.subtitles(&sheet)[at];
        let mut set = TrackSet::new(AnyTrackRef::from(d.track));
        let mut changed = false;
        if d.name.trim() != t.name.as_deref().unwrap_or_default() {
            set.name = Some(d.name.trim().to_string());
            changed = true;
        }
        if d.language.trim() != t.language.as_deref().unwrap_or_default() {
            set.language = Some(d.language.trim().to_string());
            changed = true;
        }
        let style = style_of(d)?;
        if style != t.style {
            set.style = Some(style);
            changed = true;
        }
        Ok(changed.then_some(set))
    }

    pub(crate) fn inspect_cue(&mut self, sheet_id: &SheetId, id: CueId, focus: bool) {
        if self.inspector.is_pinned() {
            return;
        }
        self.close_title_form(sheet_id);
        self.close_track_form();
        self.inspector_saw_selection(sheet_id);
        if let Some(d) = &mut self.text.cue_dialog
            && d.cue == id
        {
            d.focus |= focus;
            return;
        }
        self.close_cue_form(sheet_id);
        let landing = self
            .text
            .cue_landings
            .iter()
            .position(|l| l.typing.cue == id)
            .map(|i| self.text.cue_landings.remove(i));
        let mut d = CueDialog::new(id, frame_of(&Settings::default()), focus);
        if let Some(p) = self.project()
            && let Some((t, c)) = p.find_cue(sheet_id, id)
        {
            d.track = p.subtitles(sheet_id)[t].style.clone();
            d.frame = frame_of(&p.settings);
            d.load(&p.speakers, &p.subtitles(sheet_id)[t].cues[c]);
        }
        if let Some(l) = landing {
            d.resume(l);
        }
        self.text.cue_dialog = Some(d);
    }

    pub(crate) fn open_track_dialog(&mut self, sheet_id: &SheetId, at: usize, t: &SubtitleTrack) {
        if self.inspector.is_pinned() {
            return;
        }
        self.open_inspector();
        self.close_forms(sheet_id);
        self.inspector_saw_selection(sheet_id);
        self.inspector.reread_looks();
        let styled = Styled::Subtitles(SubtitleLook {
            style: t.style.clone(),
            ..SubtitleLook::default()
        });
        let picker = Picker::new(
            LookKind::Subtitles,
            self.inspector.looks(LookKind::Subtitles),
            &styled,
        );
        let mut d = TrackDialog {
            track: t.id,
            name: t.name.clone().unwrap_or_default(),
            language: t.language.clone().unwrap_or_default(),
            hint: t.display_name(at),
            fields: TextFields::default(),
            margin: String::new(),
            bold: false,
            case: None,
            show: None,
            spoken: String::new(),
            pop: String::new(),
            paint: None,
            align: None,
            anchor: None,
            across: String::new(),
            down: String::new(),
            base: SubtitleStyle::default(),
            frame: frame_of(self.project().map_or(&Settings::default(), |p| &p.settings)),
            dirty: false,
            from: None,
            error: String::new(),
            hover_font: None,
            preview: None,
            picker,
        };
        d.load(&t.style);
        self.text.track_dialog = Some(d);
    }

    pub(crate) fn sync_subtitles(&mut self, sheet_id: &SheetId) {
        let Some(p) = self.project() else {
            return;
        };
        let shown = p.subtitles(sheet_id).iter().position(|t| t.shown);
        let track = shown.map(|at| &p.subtitles(sheet_id)[at]);
        let shown_id = track.map(|t| t.id);
        let typing: Vec<Typing> = self
            .text
            .cue_landings
            .iter()
            .map(|l| l.typing.clone())
            .chain(self.text.cue_dialog.as_ref().map(CueDialog::typing))
            .collect();
        let styling = self
            .text
            .track_dialog
            .as_ref()
            .filter(|d| shown_id == Some(d.track))
            .and_then(|d| d.preview.clone());
        let key = (p.rev, shown_id, typing.clone(), styling.clone());
        if self.text.subtitles_sent.as_ref() == Some(&key) {
            return;
        }
        let nested = lookup::nested::nested_subtitles(p, sheet_id);
        let view = match track {
            Some(t) => {
                let mut cues = t.cues.to_vec();
                for ty in &typing {
                    let Some(c) = cues.iter_mut().find(|c| c.id == ty.cue) else {
                        continue;
                    };
                    let text = vidcut_project::subtitles::normalize(&ty.text);
                    if c.has_times()
                        && vidcut_project::subtitles::words(&text).len() != c.times().len()
                    {
                        c.words = vidcut_project::model::CueWord::from_times(
                            &vidcut_project::subtitles::spread_words(&text, c.duration),
                        );
                    }
                    c.text = text;
                    c.place = ty.place;
                    c.speaker = ty.speaker.clone();
                    c.color = ty.color.clone();
                    c.style = ty.style.clone();
                    if let Some(i) = ty.word
                        && let Some(slot) = c.words.get_mut(i)
                    {
                        slot.style = ty.word_style.clone();
                    } else if let Some(i) = ty.word
                        && !c.has_times()
                    {
                        c.words
                            .resize(i + 1, vidcut_project::model::CueWord::default());
                        if let Some(slot) = c.words.get_mut(i) {
                            slot.style = ty.word_style.clone();
                        }
                    }
                }
                let base = styling.unwrap_or_else(|| t.style.clone());
                let (style, cues) = lookup::nested::merge_subtitles(p, &base, &cues, nested);
                Some(vidcut_project::playback::SubtitleView { style, cues })
            }
            None if !nested.is_empty() => Some(vidcut_project::playback::SubtitleView {
                style: SubtitleStyle::default(),
                cues: nested,
            }),
            None => None,
        };
        self.text.subtitles_sent = Some(key);
        self.live.preview(crate::bridge::Preview::Subtitles(view));
    }

    pub(crate) fn subtitle_windows(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let rev = self.project().map_or(0, |p| p.rev);
        self.text
            .cue_landings
            .retain_mut(|l| l.pending.waiting(rev));
        if !self.text.cue_landings.is_empty() {
            ctx.request_repaint();
        }
        if let Some(result) = self.text.adding.as_ref().and_then(Ask::take) {
            self.text.adding = None;
            match result {
                Ok(r) => {
                    let cue = match &r.result {
                        vidcut_commands::Answer::Subtitles(
                            vidcut_commands::SubtitlesAnswer::Add(a),
                        ) => Some(a.cue),
                        vidcut_commands::Answer::Project(
                            vidcut_commands::ProjectAnswer::Apply(a),
                        ) => a.results.first().and_then(|entry| match &entry.result {
                            vidcut_commands::Answer::Subtitles(
                                vidcut_commands::SubtitlesAnswer::Add(add),
                            ) => Some(add.cue),
                            _ => None,
                        }),
                        vidcut_commands::Answer::Json(v) => {
                            v["results"][0]["cue"].as_str().and_then(|text| {
                                self.live.snapshot().project().and_then(|p| {
                                    p.subtitles(sheet_id)
                                        .iter()
                                        .flat_map(|t| t.cues.iter())
                                        .find(|c| c.id.to_string() == text)
                                        .map(|c| c.id)
                                })
                            })
                        }
                        _ => None,
                    };
                    if let Some(id) = cue {
                        self.open_cue(sheet_id, id);
                        if let Some(d) = &mut self.text.cue_dialog {
                            d.select = true;
                        }
                    }
                }
                Err(e) => self.say(format!("Add Subtitle: {}", e.message)),
            }
        }
        self.subtitle_files(ctx);
        self.retime_window(sheet_id, ctx);
    }

    pub(crate) fn cue_form(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) -> bool {
        let Some(mut d) = self.text.cue_dialog.take() else {
            self.text.cue_listed = None;
            return false;
        };
        let Some(p) = self.project_shared() else {
            return false;
        };
        let waiting = d.pending.waiting(p.rev);
        if waiting {
            ui.ctx().request_repaint();
        }
        let at = p.find_cue(sheet_id, d.cue);
        let found = at.map(|(t, c)| (&p.subtitles(sheet_id)[t], &p.subtitles(sheet_id)[t].cues[c]));
        if let Some((track, _)) = found
            && d.track != track.style
        {
            d.track = track.style.clone();
        }
        let frame = frame_of(&p.settings);
        let shown = found
            .is_some_and(|(_, cue)| settled(d.cue, &p.speakers, cue, d.word, frame) == d.state());
        match found {
            Some((_, cue)) if cue_copies(d.dirty, d.loaded, waiting || shown) => {
                d.frame = frame;
                d.load(&p.speakers, cue);
                d.dirty = false;
            }
            None if d.loaded => return false,
            _ => {}
        }
        let everyone = people(&p, sheet_id);
        let mut done = false;
        let mut step = None;
        ui.label(RichText::new("Subtitle").strong());
        match found {
            Some((_, cue)) => self.cue_times(ui, &mut d, &p, sheet_id, cue, waiting),
            None => {
                ui.label(dim("Adding…"));
            }
        }
        let mut before = d.state();
        let out = egui::TextEdit::multiline(&mut d.text)
            .desired_rows(3)
            .desired_width(f32::INFINITY)
            .hint_text("Its text; Enter starts a new line")
            .show(ui);
        let r = &out.response;
        if d.focus {
            r.request_focus();
            d.focus = false;
        }
        if d.select && d.loaded {
            dialog::select_all(ui.ctx(), out.state, r.id, &d.text);
            d.select = false;
        }
        dialog::note(
            ui,
            "<i>, <b>, <u> and <font color=\"#ffcc00\"> around words style them",
        );
        let words = vidcut_project::subtitles::words(&d.text);
        let locked = found.is_some_and(|(t, _)| t.locked);
        let can_time = found.is_some() && !locked && !words.is_empty();
        if ui
            .add_enabled(
                can_time,
                egui::Button::new("Update Word Timings")
                    .min_size(egui::vec2(ui.available_width(), 0.0)),
            )
            .clicked()
        {
            let sent = self.save_cue(sheet_id, &mut d);
            if d.error.is_empty() {
                d.pending.sent.extend(sent);
                d.dirty = false;
                before = d.state();
                if let Some((t, _)) = found {
                    self.update_word_timings(sheet_id, t.id, d.cue);
                }
            }
        }
        if locked {
            dialog::why(ui, "track is locked");
        }
        let style = found.map(|(t, _)| t.style.clone()).unwrap_or_default();
        dialog::form(ui, "cue-form", |ui| {
            dialog::row(ui, "Speaker", |ui| {
                let name = d
                    .speaker
                    .as_deref()
                    .map_or("None".into(), |k| p.speakers.name(k));
                egui::ComboBox::from_id_salt("cue-speaker")
                    .selected_text(name)
                    .width(200.0)
                    .show_ui(ui, |ui| {
                        let mut picked = None;
                        ui.label(dim("This Subtitle"));
                        if ui.selectable_label(d.speaker.is_none(), "None").clicked() {
                            picked = Some(None);
                        }
                        for (key, name) in &everyone {
                            let on = d.speaker.as_deref() == Some(key.as_str());
                            if ui.selectable_label(on, name).clicked() {
                                picked = Some(Some(key.clone()));
                            }
                        }
                        let stored = found.and_then(|(_, c)| c.speaker.clone());
                        let others: Vec<_> = everyone
                            .iter()
                            .filter(|(k, _)| Some(k) != stored.as_ref())
                            .collect();
                        if let Some(from) = stored.as_ref().filter(|_| !others.is_empty()) {
                            ui.separator();
                            ui.label(dim(format!("All of {}'s", p.speakers.name(from))));
                            for (key, name) in others {
                                if ui.selectable_label(false, name).clicked() {
                                    self.send_request(Request::Sound(SoundCommand::SpeakersJoin {
                                        person: from.clone(),
                                        into: key.clone(),
                                    }));
                                    picked = Some(Some(key.clone()));
                                }
                            }
                        }
                        if let Some(k) = picked {
                            d.take_person(&p.speakers, k);
                        }
                    });
                if ui.button("Voices…").clicked() {
                    self.text.voices.open_list(&self.live, ui.ctx());
                }
            });
            if let Some(k) = &d.speaker {
                dialog::row(ui, "Name", |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut d.person_name)
                            .hint_text(vidcut_project::speakers::Speakers::default().name(k))
                            .desired_width(200.0),
                    );
                });
            }
            dialog::row(ui, "Color", |ui| {
                ui.add_enabled_ui(style.paints() != SpeakerPaint::None, |ui| {
                    let track = match (style.paints(), &style.words) {
                        (SpeakerPaint::Spoken, Some(w)) => w
                            .color
                            .as_deref()
                            .and_then(vidcut_project::subtitles::rgb)
                            .unwrap_or([255, 212, 0]),
                        _ => style.ink(),
                    };
                    let usual = d
                        .speaker
                        .as_ref()
                        .and_then(|k| p.speakers.colors.get(k))
                        .and_then(|c| vidcut_project::subtitles::rgb(c))
                        .unwrap_or(track);
                    swatch(ui, &mut d.color, usual);
                    if ui
                        .add_enabled(!d.color.is_empty(), egui::Button::new("Clear"))
                        .clicked()
                    {
                        d.color.clear();
                    }
                });
                if style.paints() == SpeakerPaint::None {
                    dialog::why(ui, "off in the track's Speakers setting");
                }
            });
            dialog::row(ui, "Position", |ui| {
                dialog::switch(ui, |ui| {
                    for (place, label) in PLACES {
                        ui.selectable_value(&mut d.place, place, label);
                    }
                });
            });
            if d.word.is_some_and(|i| i >= words.len()) {
                d.word = None;
                let kept = d.kept.clone();
                d.apply_style(kept.as_ref());
            }
            if !words.is_empty() {
                dialog::row(ui, "Style Of", |ui| {
                    let label = d
                        .word
                        .and_then(|i| words.get(i))
                        .map(String::as_str)
                        .unwrap_or("Cue");
                    let mut pick = None;
                    egui::ComboBox::from_id_salt("cue-word-style")
                        .selected_text(label)
                        .width(200.0)
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(d.word.is_none(), "Cue").clicked() {
                                pick = Some(None);
                            }
                            for (i, word) in words.iter().enumerate() {
                                if ui.selectable_label(d.word == Some(i), word).clicked() {
                                    pick = Some(Some(i));
                                }
                            }
                        });
                    if let Some(next) = pick {
                        match next {
                            None => {
                                d.word = None;
                                let kept = d.kept.clone();
                                d.apply_style(kept.as_ref());
                            }
                            Some(i) => {
                                if d.word.is_none() {
                                    d.kept = d.own_style().ok().flatten();
                                }
                                d.word = Some(i);
                                let style = found.and_then(|(_, c)| {
                                    c.words.get(i).and_then(|w| w.style.clone())
                                });
                                d.apply_style(style.as_ref());
                            }
                        }
                    }
                });
            }
            dialog::row(ui, "Alignment", |ui| {
                dialog::switch(ui, |ui| {
                    for (align, label) in CUE_ALIGNS {
                        ui.selectable_value(&mut d.align, align, label);
                    }
                });
            });
            let usual = d.track.for_cue(Some(&d.base)).anchor_in(d.place);
            dialog::row(ui, "Anchor", |ui| {
                if ui.radio(d.anchor.is_none(), "Track").clicked() {
                    d.anchor = None;
                }
                ui.separator();
                crate::inspector::titles::anchor_buttons(ui, &mut d.anchor, usual);
            });
            dialog::row(ui, "Position X", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut d.across)
                        .hint_text("the track")
                        .desired_width(80.0),
                );
            });
            dialog::row(ui, "Position Y", |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut d.down)
                        .hint_text("the track")
                        .desired_width(80.0),
                );
            });
        });
        let fonts = cached_font_choices(ui.ctx());
        egui::Grid::new("cue-style-fields").show(ui, |ui| {
            let _ = d
                .fields
                .rows(ui, "cue-style", &fonts, &Usual::cue(), None, None);
            ui.label("Margin");
            ui.add(
                egui::TextEdit::singleline(&mut d.margin)
                    .hint_text("the track")
                    .min_size(egui::vec2(240.0, 0.0)),
            );
            ui.end_row();
            ui.label("Letters");
            ui.horizontal(|ui| {
                ui.checkbox(&mut d.bold, "Bold");
                for (case, label) in CASES {
                    ui.radio_value(&mut d.case, case, label);
                }
            });
            ui.end_row();
        });
        dialog::note(
            ui,
            if d.word.is_some() {
                "An empty field keeps the cue style."
            } else {
                "An empty field keeps the track style."
            },
        );
        if !d.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &d.error);
        }
        dialog::footer(ui, |ui| {
            if ui
                .add_enabled(found.is_some(), egui::Button::new("Delete"))
                .clicked()
            {
                self.send_request(Request::Subtitles(SubtitlesCommand::SubtitlesRemove {
                    cues: OneOrMany::One(CueRef::Id(d.cue)),
                }));
                done = true;
            }
            if let Some(k) = d.speaker.clone().filter(|_| found.is_some()) {
                let label = format!("Apply to All of {}'s", p.speakers.name(&k));
                if ui.button(label).clicked() {
                    let sent = self.save_cue(sheet_id, &mut d);
                    if d.error.is_empty() {
                        d.pending.sent.extend(sent);
                        d.pending
                            .sent
                            .push(self.send_request_answered(Request::Subtitles(
                                SubtitlesCommand::SubtitlesMatchSpeaker {
                                    cue: CueRef::Id(d.cue),
                                },
                            )));
                        d.color.clear();
                    }
                }
            }
        });
        if d.state() != before {
            d.dirty = true;
        }
        if !done && cue_saves(d.dirty, self.inspector.inspector_commits()) {
            let sent = self.save_cue(sheet_id, &mut d);
            d.pending.sent.extend(sent);
            if d.error.is_empty() {
                d.dirty = false;
            }
        }
        if let Some(at) = at {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let track = &p.subtitles(sheet_id)[at.0];
                let free = self.text.adding.is_none();
                if ui.add_enabled(free, egui::Button::new("Add New")).clicked() {
                    self.add_subtitle(sheet_id, ui.ctx(), Some(track.id));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for (label, by) in [("Next", 1), ("Prev", -1)] {
                        let to = beside(&p, sheet_id, d.cue, by);
                        if ui
                            .add_enabled(to.is_some(), egui::Button::new(label))
                            .clicked()
                        {
                            step = to;
                        }
                    }
                    ui.label(dim(track.display_name(at.0)));
                });
            });
            let follow = self.text.cue_listed != Some(d.cue);
            if let Some(to) = self.cue_list(ui, &p, sheet_id, at, &d.text, follow) {
                step = Some(to);
            }
            self.text.cue_listed = Some(d.cue);
        }
        ui.separator();
        if !done {
            self.text.cue_dialog = Some(d);
        }
        if let Some((id, start)) = step {
            self.step_cue(sheet_id, id, start);
        }
        true
    }

    fn step_cue(&mut self, sheet_id: &SheetId, id: CueId, start: i64) {
        self.inspect_cue(sheet_id, id, false);
        self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
            SelectionSet {
                cues: Some(OneOrMany::One(CueRef::Id(id))),
                clips: Some(OneOrMany::Many(Vec::new())),
                ..SelectionSet::default()
            },
        )));
        self.seek(PlayerId::Timeline, start, false);
    }

    fn cue_times(
        &self,
        ui: &mut egui::Ui,
        d: &mut CueDialog,
        p: &Project,
        sheet_id: &SheetId,
        cue: &Cue,
        waiting: bool,
    ) {
        if !waiting {
            d.times.held = None;
        }
        let (start, end) = d.times.held.unwrap_or((cue.start, cue.end()));
        let font = egui::TextStyle::Body.resolve(ui.style());
        let faint = theme::colors().text_dim;
        let wide = |text: String| {
            ui.painter()
                .layout_no_wrap(text, font.clone(), faint)
                .size()
                .x
        };
        let width = wide(self.tc(end)) + 16.0;
        let count = shown_text(&d.text).chars().count();
        let counted = match count {
            1 => "1 Character".to_string(),
            n => format!("{n} Characters"),
        };
        let mut put = None;
        ui.horizontal_wrapped(|ui| {
            for (edge, label, at) in [(Edge::In, "In", start), (Edge::Out, "Out", end)] {
                ui.label(dim(label));
                if let Some(text) =
                    edge_field(ui, &mut d.times, (edge, (label, d.cue)), self.tc(at), width)
                {
                    put = Some((edge, text));
                }
            }
            let length = format!("Duration {}", self.src_tc(end - start));
            ui.add(egui::Label::new(dim(length)).extend());
            ui.add(egui::Label::new(dim(counted)).extend());
        });
        if let Some((edge, text)) = put {
            self.put_edge(d, p, sheet_id, (edge, &text), (start, end));
        }
    }

    fn put_edge(
        &self,
        d: &mut CueDialog,
        p: &Project,
        sheet_id: &SheetId,
        (edge, text): (Edge, &str),
        was: (i64, i64),
    ) {
        let Some((t, _)) = p.find_cue(sheet_id, d.cue) else {
            return;
        };
        let base = match edge {
            Edge::In => was.0,
            Edge::Out => was.1,
        };
        let context = (self.snap.timeline.position, self.dropped());
        let Some(at) = typed_frame(p, sheet_id, text, base, context) else {
            return;
        };
        let now = match edge {
            Edge::In => (at, was.1),
            Edge::Out => (was.0, at),
        };
        let cues = &p.subtitles(sheet_id)[t].cues;
        if now == was || now.0 < 0 || now.1 <= now.0 || enters_neighbor(cues, d.cue, was, at) {
            return;
        }
        let mut set = SubtitlesSet::new(CueRef::Id(d.cue));
        match edge {
            Edge::In => set.start = Some(TimeSpec::Frames(at)),
            Edge::Out => set.end = Some(TimeSpec::Frames(at)),
        }
        let first = Request::Subtitles(SubtitlesCommand::SubtitlesSet(set));
        let label = bridge::ask().label(&first, p, sheet_id);
        let mut commands = vec![first];
        commands.extend(overwrite_requests(cues, Some(d.cue), was, now));
        d.pending.sent.push(
            self.send_request_answered(Request::Project(ProjectCommand::Apply {
                commands,
                label: Some(label),
            })),
        );
        d.times.held = Some(now);
    }

    fn cue_list(
        &self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        (track, open): (usize, usize),
        typed: &str,
        follow: bool,
    ) -> Option<(CueId, i64)> {
        let cues = &p.subtitles(sheet_id)[track].cues;
        let landed: Vec<(CueId, &str)> = self
            .text
            .cue_landings
            .iter()
            .map(Landing::cue_text)
            .collect();
        let font = egui::TextStyle::Body.resolve(ui.style());
        let row = 2.0 * ui.text_style_height(&egui::TextStyle::Body) + PAD;
        let gap = ui.spacing().item_spacing.y;
        let stride = row + gap;
        let height = LIST_ROWS * stride - gap;
        let wide = |text: String| {
            ui.painter()
                .layout_no_wrap(text, font.clone(), egui::Color32::WHITE)
                .size()
                .x
        };
        let cols = Columns {
            number: wide(cues.len().to_string()).max(wide("#".into())),
            times: cues
                .last()
                .map_or(0.0, |c| wide(self.tc(c.end())))
                .max(wide("Time In/Out".into())),
            cps: wide("000".into()).max(wide("CPS".into())),
        };
        let fps = p.fps();
        let mut picked = None;
        let room = dialog::scroll_room(ui);
        list_heading(ui, ui.available_width() - room, &cols, &font);
        egui::ScrollArea::vertical()
            .id_salt("cue-list")
            .auto_shrink([false, false])
            .max_height(height)
            .show_rows(ui, row, cues.len(), |ui, range| {
                ui.set_max_width(ui.available_width() - room);
                let top = ui.max_rect().top() - range.start as f32 * stride;
                for k in range {
                    let c = &cues[k];
                    let text = if k == open {
                        typed
                    } else {
                        landed
                            .iter()
                            .find(|(id, _)| *id == c.id)
                            .map_or(c.text.as_str(), |(_, t)| *t)
                    };
                    let shown = shown_text(text);
                    let line = ListRow {
                        number: k + 1,
                        times: [self.tc(c.start), self.tc(c.end())],
                        text: &shown,
                        cps: per_second(shown.chars().count(), c.duration, fps),
                        on: k == open,
                    };
                    if cue_row(ui, row, &cols, &line, &font) {
                        picked = Some((c.id, c.start));
                    }
                }
                let y = top + open as f32 * stride;
                let clip = ui.clip_rect();
                if follow && (y < clip.top() || y + row > clip.bottom()) {
                    let rect = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), y..=y + row);
                    ui.scroll_to_rect(rect, Some(egui::Align::Center));
                }
            });
        picked
    }

    pub(crate) fn track_form(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) -> bool {
        let Some(mut d) = self.text.track_dialog.take() else {
            return false;
        };
        let Some((t, frame)) = self.project().and_then(|p| {
            Some((
                p.subtitle_by_id(sheet_id, d.track)?.clone(),
                frame_of(&p.settings),
            ))
        }) else {
            return false;
        };
        let now = (t.name.clone(), t.language.clone(), t.style);
        if !d.dirty && (d.from.as_ref() != Some(&now) || d.frame != frame) {
            d.frame = frame;
            d.name = now.0.clone().unwrap_or_default();
            d.language = now.1.clone().unwrap_or_default();
            d.load(&now.2);
            d.preview = None;
            d.from = Some(now);
        }
        ui.label(RichText::new("Subtitle Track").strong());
        let mut enter = false;
        egui::Grid::new("subtitle-track-fields").show(ui, |ui| {
            ui.label("Name");
            let r = ui.add(
                egui::TextEdit::singleline(&mut d.name)
                    .hint_text(&d.hint)
                    .min_size(egui::vec2(240.0, 0.0)),
            );
            d.dirty |= r.changed();
            enter |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.end_row();
            ui.label("Language");
            let r = ui.add(
                egui::TextEdit::singleline(&mut d.language)
                    .hint_text("en, pt-BR, …")
                    .min_size(egui::vec2(240.0, 0.0)),
            );
            d.dirty |= r.changed();
            enter |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.end_row();
        });
        ui.label(dim("Exported subtitle files are named with these"));
        ui.add_space(8.0);
        let mut changed = false;
        let current = style_of(&d).map(|style| {
            Styled::Subtitles(SubtitleLook {
                style,
                ..SubtitleLook::default()
            })
        });
        if let Some(Styled::Subtitles(l)) = self.look_picker(ui, &mut d.picker, current) {
            d.load(&l.style);
            changed = true;
        }
        let size_hint = format!("{}% of the picture", percent(Some(SubtitleStyle::SIZE)));
        let outline_hint = format!(
            "{} pixel",
            crate::inspector::looks::plain(Some(SubtitleStyle::STROKE))
        );
        let fonts = cached_font_choices(ui.ctx());
        let mut hovered_font = None;
        egui::Grid::new("subtitle-style-fields").show(ui, |ui| {
            let usual = Usual::subtitles(&size_hint, &outline_hint);
            let (c, e, h) = d.fields.rows(ui, "subtitle", &fonts, &usual, None, None);
            changed |= c;
            enter |= e;
            hovered_font = h;
            let mut row = |ui: &mut egui::Ui, label: &str, text: &mut String, hint: &str| {
                ui.label(label);
                let r = ui.add(
                    egui::TextEdit::singleline(text)
                        .hint_text(hint)
                        .min_size(egui::vec2(240.0, 0.0)),
                );
                enter |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                r.changed()
            };
            changed |= row(ui, "Margin", &mut d.margin, "none: centered at 80% or 20%");
            ui.end_row();
            ui.label("Alignment");
            ui.horizontal(|ui| {
                for (align, label) in TRACK_ALIGNS {
                    changed |= ui.selectable_value(&mut d.align, align, label).changed();
                }
            });
            ui.end_row();
            ui.label("Anchor");
            let usual = d.base.anchor_in(Place::Bottom);
            ui.horizontal(|ui| {
                changed |= crate::inspector::titles::anchor_buttons(ui, &mut d.anchor, usual);
            });
            ui.end_row();
            changed |= row(ui, "Position X", &mut d.across, "the place");
            ui.end_row();
            changed |= row(ui, "Position Y", &mut d.down, "the place");
            ui.end_row();
            ui.label("Letters");
            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut d.bold, "Bold").changed();
                for (case, label) in CASES {
                    changed |= ui.radio_value(&mut d.case, case, label).changed();
                }
            });
            ui.end_row();
            ui.label("Words");
            egui::ComboBox::from_id_salt("subtitle-words")
                .selected_text(
                    SHOWS
                        .iter()
                        .find(|(s, _)| *s == d.show)
                        .map_or("", |(_, l)| *l),
                )
                .width(240.0)
                .show_ui(ui, |ui| {
                    for (show, label) in SHOWS {
                        changed |= ui.selectable_value(&mut d.show, show, label).changed();
                    }
                });
            ui.end_row();
            if d.show.is_some() {
                let usual = match d.show {
                    Some(WordsShow::Highlight) => "#ffd400",
                    _ => "the text's color",
                };
                changed |= row(ui, "Spoken word", &mut d.spoken, usual);
                changed |= swatch(ui, &mut d.spoken, [255, 212, 0]);
                ui.end_row();
                changed |= row(ui, "Pop", &mut d.pop, "100%: none, up to 200%");
                ui.end_row();
            }
            ui.label("Speakers");
            let usual = SubtitleStyle {
                words: d.show.map(|show| SubtitleWords {
                    show: Some(show),
                    ..Default::default()
                }),
                speaker_color: None,
                ..Default::default()
            }
            .paints();
            let paint_label = |paint: Option<SpeakerPaint>| {
                let named = |p: Option<SpeakerPaint>| {
                    PAINTS.iter().find(|(s, _)| *s == p).map_or("", |(_, l)| *l)
                };
                match paint {
                    None => format!("{} ({})", named(None), named(Some(usual))),
                    p => named(p).to_string(),
                }
            };
            egui::ComboBox::from_id_salt("subtitle-speakers")
                .selected_text(paint_label(d.paint))
                .width(240.0)
                .show_ui(ui, |ui| {
                    for (paint, _) in PAINTS {
                        changed |= ui
                            .selectable_value(&mut d.paint, paint, paint_label(paint))
                            .changed();
                    }
                });
            ui.end_row();
        });
        if changed {
            d.hover_font = None;
            d.preview = style_of(&d).ok();
        } else if hovered_font != d.hover_font {
            if let Some(name) = &hovered_font {
                let kept = std::mem::replace(&mut d.fields.font, name.clone());
                d.preview = style_of(&d).ok();
                d.fields.font = kept;
            } else {
                d.preview = d.dirty.then(|| style_of(&d).ok()).flatten();
            }
            d.hover_font = hovered_font;
        }
        ui.label(dim("An empty number box keeps its value."));
        if !d.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &d.error);
        }
        d.dirty |= changed;
        if d.dirty && (enter || self.inspector.inspector_commits()) {
            match self.track_set(&d) {
                Ok(set) => {
                    match set {
                        Some(set) => {
                            self.send_request(Request::Timeline(TimelineCommand::TrackSet(set)));
                        }
                        None => d.from = None,
                    }
                    d.dirty = false;
                    d.error.clear();
                }
                Err(e) => d.error = e,
            }
        }
        ui.separator();
        self.text.track_dialog = Some(d);
        true
    }

    pub(crate) fn import_subtitle(&mut self, ctx: &egui::Context) {
        let dialogs = self.desk.pickers.clone();
        let folder = self
            .desk
            .folders
            .get(Kind::Media)
            .or_else(|| self.project_folder())
            .unwrap_or_else(|| PathBuf::from("."));
        self.text.files = Some(Files::PickImport(Picked::ask(ctx, move || {
            dialogs.pick_file(
                "Import Subtitle",
                &folder,
                vidcut_project::folder::SUBTITLE_TYPES,
            )
        })));
    }

    pub(crate) fn export_subtitle(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        track: Option<SubtitleTrackId>,
    ) {
        let Some(p) = self.project() else {
            return;
        };
        let ti = match track {
            Some(t) => p.subtitle_index_of(sheet_id, t),
            None => lookup::subtitles::shown(p, sheet_id).ok(),
        };
        let Some(ti) = ti else {
            self.say("Show a subtitle track first, or export from its header's menu");
            return;
        };
        let t = &p.subtitles(sheet_id)[ti];
        let stem = self
            .snap
            .project
            .as_ref()
            .and_then(|s| s.path.file_stem())
            .map_or("subtitles".into(), |s| s.to_string_lossy().into_owned());
        let file = format!("{stem}_{}.srt", t.display_name(ti));
        let id = t.id;
        let dialogs = self.desk.pickers.clone();
        let folder = self
            .desk
            .folders
            .get(Kind::Exports)
            .or_else(|| self.project_folder())
            .unwrap_or_else(|| PathBuf::from("."));
        self.text.files = Some(Files::PickExport(
            Picked::ask(ctx, move || {
                dialogs.save_file("Export Subtitle", &folder, &file, &["srt", "vtt"])
            }),
            id,
        ));
    }

    fn subtitle_files(&mut self, ctx: &egui::Context) {
        let Some(step) = self.text.files.take() else {
            return;
        };
        self.text.files = match step {
            Files::PickImport(picked) => match picked.take() {
                None => Some(Files::PickImport(picked)),
                Some(None) => None,
                Some(Some(path)) => {
                    self.desk.folders.remember(Kind::Media, &path);
                    let (bin, _) = self.import_from();
                    let request = Request::Media(MediaCommand::MediaAdd(MediaAdd {
                        bin,
                        ..MediaAdd::new(vec![path.clone()])
                    }));
                    Some(Files::Importing(
                        Ask::send_request(&self.live, ctx, request),
                        path,
                    ))
                }
            },
            Files::Importing(ask, path) => match ask.take() {
                None => Some(Files::Importing(ask, path)),
                Some(Ok(r)) => {
                    let name = path
                        .file_name()
                        .map_or(String::new(), |n| n.to_string_lossy().into_owned());
                    match r.result {
                        vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::MediaAdd(
                            a,
                        )) => a.media.first().copied().map(|id| Files::Added(id, name)),
                        _ => None,
                    }
                }
                Some(Err(e)) => {
                    self.say(format!("Import Subtitle: {}", e.message));
                    None
                }
            },
            Files::Added(id, name) => {
                let Some(s) = self
                    .project()
                    .and_then(|p| p.media(id))
                    .and_then(|m| m.subtitles.clone())
                else {
                    self.text.files = Some(Files::Added(id, name));
                    return;
                };
                self.say(format!(
                    "Imported {name}, {} subtitle(s). Drag it onto a subtitle track.",
                    s.cues
                ));
                if !s.warnings.is_empty() {
                    self.export.show_import_warnings(name, s.warnings);
                }
                None
            }
            Files::PickExport(picked, track) => match picked.take() {
                None => Some(Files::PickExport(picked, track)),
                Some(None) => None,
                Some(Some(mut path)) => {
                    if path.extension().is_none() {
                        path.set_extension("srt");
                    }
                    self.desk.folders.remember(Kind::Exports, &path);
                    Some(Files::Exporting(Ask::send_request(
                        &self.live,
                        ctx,
                        Request::Subtitles(SubtitlesCommand::SubtitlesExport(SubtitlesExport {
                            track: Some(SubtitleTrackRef::Id(track)),
                            overwrite: true,
                            ..SubtitlesExport::new(path)
                        })),
                    )))
                }
            },
            Files::Exporting(ask) => match ask.take() {
                None => Some(Files::Exporting(ask)),
                Some(Ok(r)) => {
                    if let vidcut_commands::Answer::Subtitles(
                        vidcut_commands::SubtitlesAnswer::Export(a),
                    ) = &r.result
                    {
                        let mut said = format!("Wrote {} ({} subtitles)", a.path.display(), a.cues);
                        for w in &a.warnings {
                            said.push_str(&format!("; {w}"));
                        }
                        self.say(said);
                    }
                    None
                }
                Some(Err(e)) => {
                    self.say(format!("Export Subtitle: {}", e.message));
                    None
                }
            },
        };
    }
}

#[cfg(test)]
mod tests {
    use super::{cue_copies, cue_saves};

    #[test]
    fn a_saved_subtitle_stays_while_the_project_is_still_the_old_text() {
        assert!(!cue_copies(false, true, true));
    }

    #[test]
    fn a_clean_subtitle_copies_the_project_when_it_changes() {
        assert!(cue_copies(false, true, false));
    }

    #[test]
    fn an_edit_in_progress_is_not_replaced_by_the_project() {
        assert!(!cue_copies(true, true, false));
    }

    #[test]
    fn an_edit_is_saved_only_when_the_form_commits() {
        assert!(cue_saves(true, true));
        assert!(!cue_saves(true, false));
        assert!(!cue_saves(false, true));
    }
}
