use eframe::egui::{self, RichText};
use vidcut_commands::{
    ClipRef, HolderRef, KeyframesAdd, KeyframesPick, KeyframesSet, OneOrMany, PictureChange,
    PictureCommand, Request, TitlesAdd, TitlesChange,
};
use vidcut_project::effect_keys::Keyed;
use vidcut_project::keyframes::{PictureValue, ease_of, eases};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    Clip, ClipId, Ease, EffectValue, KeyParam, Keyframe, LowerThirdLine, Timed, Title, TitleAlign,
    TitleAnchor, TitleCase, TitleKind, TitleLine, TitlePart,
};
use vidcut_project::time::TimeSpec;
use vidcut_settings::looks::{LookKind, Styled, TitleLook};

use super::looks::{Parts, Picker, ShapeFields, TextFields, Usual, kept_plain, plain};
use crate::bridge;
use crate::controls::ask::Ask;
use crate::controls::fonts::{
    cached_font_choices, filled, font_list, kept_number, percent, swatch,
};
use crate::controls::theme::dim;
use crate::panels::inspector::{Inspector, KeyClick, key_buttons, link_toggle, mark, next_key};

#[derive(Debug, Default)]
struct LineFields {
    anchor: Option<TitleAnchor>,
    across: String,
    down: String,
    zoom: [String; 2],
    link: bool,
    rotation: String,
}

#[derive(Debug, Clone, Copy)]
struct Axis {
    side: f64,
    up: bool,
}

impl Axis {
    fn pair(size: [f64; 2]) -> [Self; 2] {
        [
            Self {
                side: size[0],
                up: false,
            },
            Self {
                side: size[1],
                up: true,
            },
        ]
    }

    fn pixels(self, n: f64) -> f64 {
        let n = if self.up { 1.0 - n } else { n };
        n * self.side
    }

    fn fraction(self, px: f64) -> f64 {
        let n = px / self.side;
        if self.up { 1.0 - n } else { n }
    }

    fn shown(self, n: Option<f64>) -> String {
        plain(n.map(|n| self.pixels(n)))
    }

    fn kept(self, shown: &str, stored: Option<f64>) -> Result<Option<f64>, String> {
        let at = stored.map(|n| self.pixels(n));
        if shown.trim().is_empty() || shown.trim() == plain(at) {
            return Ok(stored);
        }
        Ok(kept_plain(shown, at, "position")?.map(|px| self.fraction(px)))
    }
}

impl LineFields {
    fn of(t: &Title, size: [f64; 2]) -> Self {
        let [x, y] = Axis::pair(size);
        Self {
            anchor: t.anchor,
            across: x.shown(t.position.map(|p| p[0])),
            down: y.shown(t.position.map(|p| p[1])),
            zoom: [0, 1].map(|i| percent(t.zoom.map(|z| z[i]))),
            link: t.zoom_link != Some(false),
            rotation: plain(t.rotation),
        }
    }

    fn zoom_row(&mut self, ui: &mut egui::Ui) -> bool {
        ui.label("Zoom");
        let linked = self.link;
        let mut changed = false;
        ui.horizontal(|ui| {
            let axis = |ui: &mut egui::Ui, f: &mut Self, i: usize| {
                let edit = egui::TextEdit::singleline(&mut f.zoom[i])
                    .hint_text("100%")
                    .desired_width(100.0);
                let typed = ui.add(edit).changed();
                if typed && linked {
                    f.zoom[1 - i] = f.zoom[i].clone();
                }
                typed
            };
            changed |= axis(ui, self, 0);
            if link_toggle(ui, linked) {
                self.link = !linked;
                changed = true;
            }
            changed |= axis(ui, self, 1);
        });
        changed
    }

    fn of_upper(t: &Title, size: [f64; 2]) -> Self {
        let f = Self::of(&t.upper_view(), size);
        match (&t.upper, t.position) {
            (None, None) => Self {
                across: String::new(),
                down: String::new(),
                ..f
            },
            _ => f,
        }
    }
}

#[derive(Debug)]
pub(crate) struct TitleDialog {
    clip: ClipId,
    size: [f64; 2],
    at: i64,
    kind: TitleKind,
    align: TitleAlign,
    text: String,
    fields: TextFields,
    shape: ShapeFields,
    line_spacing: String,
    tracking: String,
    case: TitleCase,
    line: LineFields,
    upper: LineFields,
    error: String,
    hover_font: Option<String>,
    shown: Option<Title>,
    loaded: bool,
    focus: bool,
    dirty: bool,
    typed: bool,
    from: Option<Title>,
    selection: (usize, usize),
    word_color: String,
    word_size: String,
    word_font: String,
    base: Option<Title>,
    picker: Option<Picker>,
    fade: Option<f64>,
}

const CASES: [(TitleCase, &str); 5] = [
    (TitleCase::Mixed, "Mixed"),
    (TitleCase::Upper, "All Caps"),
    (TitleCase::Lower, "All Lowercase"),
    (TitleCase::Small, "Small Caps"),
    (TitleCase::Title, "Title Caps"),
];

const ALIGNS: [(TitleAlign, &str); 3] = [
    (TitleAlign::Left, "Left"),
    (TitleAlign::Middle, "Middle"),
    (TitleAlign::Right, "Right"),
];

impl TitleDialog {
    fn new(clip: ClipId, t: Option<&Title>, size: [f64; 2]) -> Self {
        let mut d = Self {
            clip,
            size,
            at: 0,
            kind: TitleKind::Text,
            align: TitleAlign::Left,
            text: String::new(),
            fields: TextFields::default(),
            shape: ShapeFields::default(),
            line_spacing: String::new(),
            tracking: String::new(),
            case: TitleCase::Mixed,
            line: LineFields::default(),
            upper: LineFields::default(),
            error: String::new(),
            hover_font: None,
            shown: None,
            loaded: false,
            focus: true,
            dirty: false,
            typed: false,
            from: None,
            selection: (0, 0),
            word_color: "#ffd700".to_string(),
            word_size: String::new(),
            word_font: String::new(),
            base: None,
            picker: None,
            fade: None,
        };
        if let Some(t) = t {
            d.load(t);
        }
        d
    }

    fn load(&mut self, t: &Title) {
        self.kind = t.kind;
        self.align = t.align();
        self.text = t.text.clone();
        self.fields = TextFields::load(&Parts::of_title(&t.style));
        self.shape = ShapeFields::load(t.style.shape.as_ref(), self.size);
        self.line_spacing = plain(t.style.line_spacing);
        self.tracking = plain(t.style.tracking);
        self.case = t.style.case.unwrap_or_default();
        self.base = Some(t.clone());
        self.line = LineFields::of(t, self.size);
        self.upper = LineFields::of_upper(t, self.size);
        self.loaded = true;
    }
}

impl TitleDialog {
    pub(crate) fn clip(&self) -> ClipId {
        self.clip
    }

    pub(crate) fn previewing(&self) -> Option<(ClipId, Title)> {
        self.shown.clone().map(|t| (self.clip, t))
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn placed(&mut self, t: &Title) {
        self.line = LineFields::of(t, self.size);
        self.upper = LineFields::of_upper(t, self.size);
        self.shown = self.shown.is_some().then(|| t.clone());
    }
}

fn byte_at(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(i, _)| i)
}

fn styled(text: &str, (a, b): (usize, usize), open: &str, close: &str) -> String {
    let (a, b) = if a == b {
        (0, text.len())
    } else {
        (byte_at(text, a), byte_at(text, b))
    };
    format!("{}{open}{}{close}{}", &text[..a], &text[a..b], &text[b..])
}

fn unstyled(text: &str, (a, b): (usize, usize)) -> String {
    let (a, b) = if a == b {
        (0, text.len())
    } else {
        (byte_at(text, a), byte_at(text, b))
    };
    let middle = vidcut_project::rich::escape(&vidcut_project::rich::plain(&text[a..b]));
    format!("{}{middle}{}", &text[..a], &text[b..])
}

fn sampled_at(c: Timed<&Clip>, t: &Title, at: i64) -> Title {
    t.sampled(c.content_at(at) as f64)
}

fn key_times(c: Timed<&Clip>, keys: &[Keyframe]) -> Vec<i64> {
    keys.iter()
        .map(|k| c.key_time(k.frame).round() as i64)
        .collect()
}

fn key_at(c: Timed<&Clip>, keys: &[Keyframe], at: i64) -> Option<usize> {
    keys.iter()
        .position(|k| c.key_time(k.frame).round() as i64 == at)
}

fn key_eases(c: Timed<&Clip>, t: &Title, v: PictureValue, at: i64) -> (Vec<Ease>, Option<Ease>) {
    let keys = t.keys_of(v);
    let path = v == PictureValue::Position;
    match key_at(c, keys, at).filter(|_| !(path && t.moves())) {
        Some(i) if path => (eases(keys, i), Some(t.position_ease(keys[i].frame))),
        Some(i) => (eases(keys, i), ease_of(keys, i)),
        None => (Vec::new(), None),
    }
}

fn style_eases(c: Timed<&Clip>, keys: &[Keyframe], at: i64) -> (Vec<Ease>, Option<Ease>) {
    key_at(c, keys, at).map_or((Vec::new(), None), |i| (eases(keys, i), ease_of(keys, i)))
}

fn kept(shown: &str, value: Option<f64>, what: &str) -> Result<Option<f64>, String> {
    kept_number(&filled(shown, value), value, what)
}

fn line_of(d: &TitleDialog, f: &LineFields, stored: &Title) -> Result<TitleLine, String> {
    let [x, y] = Axis::pair(d.size);
    let across = x.kept(&f.across, stored.position.map(|p| p[0]))?;
    let down = y.kept(&f.down, stored.position.map(|p| p[1]))?;
    let scroll = d.kind == TitleKind::Scroll;
    let position = match (across, down) {
        (Some(x), _) if scroll => Some([x, stored.position.map_or(0.5, |p| p[1])]),
        (None, _) if scroll => None,
        (None, None) => None,
        (x, y) => {
            let usual = Title::usual_position(d.kind, d.align);
            Some([x.unwrap_or(usual[0]), y.unwrap_or(usual[1])])
        }
    };
    Ok(TitleLine {
        anchor: f.anchor,
        position,
        zoom: if scroll {
            None
        } else {
            let axis = |i: usize| kept(&f.zoom[i], stored.zoom.map(|z| z[i]), "zoom");
            match (axis(0)?, axis(1)?) {
                (None, None) => None,
                (x, y) => Some([x.unwrap_or(1.0), y.unwrap_or(1.0)]),
            }
        },
        zoom_link: (!scroll && !f.link).then_some(false),
        rotation: if scroll {
            None
        } else if f.rotation.trim().is_empty() {
            stored.rotation
        } else {
            kept_plain(&f.rotation, stored.rotation, "rotation")?
        },
        ..stored.line()
    })
}

fn title_of(d: &TitleDialog, stored: &Title) -> Result<Title, String> {
    let stored = d.base.as_ref().unwrap_or(stored);
    let was = Parts::of_title(&stored.style);
    let fields = d.fields.refilled(&was);
    let mut style = fields.parts(&was, None)?.title();
    if let Some(b) = style.background.as_mut() {
        b.opacity = fields.whole_opacity(was.background.as_ref().and_then(|b| b.opacity))?;
    }
    if let Some(h) = style.shadow.as_mut() {
        [h.opacity, h.blur] = fields.whole_shadow(was.shadow.as_ref())?;
    }
    style.line_spacing = kept_plain(&d.line_spacing, stored.style.line_spacing, "line spacing")?;
    style.tracking = kept_plain(&d.tracking, stored.style.tracking, "tracking")?;
    style.case = (d.case != TitleCase::Mixed).then_some(d.case);
    style.shape = d.shape.shape(stored.style.shape.as_ref(), d.size)?;
    style.size_in_points = d.kind == TitleKind::Scroll && stored.style.size_in_points;
    let lower = line_of(d, &d.line, stored)?;
    let high = stored.upper_view();
    let upper = line_of(d, &d.upper, &high)?;
    let apart = stored.upper.is_some() || upper != high.line() || lower != stored.line();
    let align = match d.kind {
        k if stored.kind == k && stored.align() == d.align => stored.align,
        _ => Some(d.align),
    };
    let lines = d.kind == TitleKind::LowerThird && stored.kind == TitleKind::LowerThird;
    let title = Title {
        kind: d.kind,
        align,
        anchor: lower.anchor,
        text: d.text.clone(),
        style,
        position: lower.position,
        position_keys: stored.position_keys.clone(),
        position_y: stored.position_y.clone(),
        position_handles: stored.position_handles.clone(),
        zoom: lower.zoom,
        zoom_keys: stored.zoom_keys.clone(),
        zoom_y: stored.zoom_y.clone(),
        zoom_link: lower.zoom_link,
        rotation: lower.rotation,
        rotation_keys: stored.rotation_keys.clone(),
        upper: (lines && apart).then_some(upper),
        keys: stored.keys.clone(),
        animation_in: stored.animation_in.filter(|_| d.kind != TitleKind::Scroll),
        animation_out: stored.animation_out.filter(|_| d.kind != TitleKind::Scroll),
    };
    bridge::ask().title_checked(&title).map_err(|e| e.message)
}

fn anchor_row(ui: &mut egui::Ui, f: &mut LineFields, usual: TitleAnchor) -> bool {
    ui.label("Anchor");
    let changed = ui
        .horizontal_wrapped(|ui| crate::controls::text::anchor_buttons(ui, &mut f.anchor, usual))
        .inner;
    ui.end_row();
    changed
}

fn line_changes(change: &mut TitlesChange, t: &Title, stored: &Title, part: TitlePart) -> bool {
    let mut touched = false;
    if t.anchor != stored.anchor {
        let usual = Title::usual_anchor(t.kind, t.align(), part);
        change.anchor = Some(t.anchor.unwrap_or(usual));
        touched = true;
    }
    if t.position != stored.position {
        change.position = Some(t.position.map_or_else(Vec::new, |p| p.to_vec()));
        touched = true;
    }
    if t.zoom != stored.zoom {
        change.zoom = Some(OneOrMany::Many(t.scale().to_vec()));
        touched = true;
    }
    if t.zoom_link != stored.zoom_link {
        change.zoom_link = Some(t.zoom_link != Some(false));
        touched = true;
    }
    if t.rotation != stored.rotation {
        change.rotation = Some(t.turn());
        touched = true;
    }
    touched
}

fn changes(clip: ClipId, t: &Title, stored: &Title, at: i64) -> Vec<Request> {
    let mut change = TitlesChange::default();
    let mut touched = false;
    if t.text != stored.text {
        change.text = Some(t.text.clone());
        touched = true;
    }
    if t.kind != stored.kind {
        change.kind = Some(t.kind);
        touched = true;
    }
    if t.kind != stored.kind || t.align() != stored.align() {
        change.align = Some(t.align());
        touched = true;
    }
    if t.style != stored.style {
        change.style = Some(t.style.clone());
        touched = true;
    }
    if t.animation_in != stored.animation_in {
        change.animation_in = Some(t.animation_in);
        touched = true;
    }
    if t.animation_out != stored.animation_out {
        change.animation_out = Some(t.animation_out);
        touched = true;
    }
    if line_changes(&mut change, t, stored, TitlePart::Lower) {
        touched = true;
        if t.upper.is_some() {
            change.line = Some(LowerThirdLine::Lower);
        }
    }
    let mut out = Vec::new();
    let titles_set = |c: TitlesChange| {
        Request::Picture(PictureCommand::TitlesSet {
            clip: ClipRef::Id(clip),
            at: Some(TimeSpec::Frames(at)),
            change: Box::new(c),
        })
    };
    if touched {
        out.push(titles_set(change));
    }
    let mut upper = TitlesChange {
        line: Some(LowerThirdLine::Upper),
        ..TitlesChange::default()
    };
    if t.upper.is_some()
        && line_changes(
            &mut upper,
            &t.upper_view(),
            &stored.upper_view(),
            TitlePart::Upper,
        )
    {
        out.push(titles_set(upper));
    }
    out
}

fn commands(d: &TitleDialog, sends: Vec<Request>) -> Vec<Request> {
    let fade = d.fade.map(|opacity| {
        Request::Picture(PictureCommand::PictureSet {
            clips: OneOrMany::One(ClipRef::Id(d.clip)),
            at: Some(TimeSpec::Frames(d.at)),
            change: Box::new(PictureChange {
                opacity: Some(opacity),
                ..PictureChange::default()
            }),
        })
    });
    fade.into_iter().chain(sends).collect()
}

#[derive(Default)]
pub(crate) struct TitleOut {
    pub(crate) batches: Vec<Vec<Request>>,
    pub(crate) seek: Option<i64>,
    pub(crate) say: Option<String>,
    pub(crate) title_landing: Option<(ClipId, Title)>,
    pub(crate) sync_preview: bool,
    pub(crate) open_title: Option<ClipId>,
}

impl TitleOut {
    fn push_one(&mut self, req: Request) {
        self.batches.push(vec![req]);
    }

    fn push_batch(&mut self, reqs: impl IntoIterator<Item = Request>) {
        let reqs: Vec<Request> = reqs.into_iter().collect();
        if !reqs.is_empty() {
            self.batches.push(reqs);
        }
    }
}

impl Inspector {
    fn title_changes(
        &self,
        p: Option<&vidcut_project::model::Project>,
        sheet_id: &SheetId,
        d: &TitleDialog,
    ) -> Option<(ClipId, Vec<Request>, Title)> {
        let c = p?.clip(sheet_id, d.clip)?;
        let stored = sampled_at(c, c.title()?, d.at);
        let t = title_of(d, &stored).ok()?;
        let sends = commands(d, changes(d.clip, &t, &stored, d.at));
        (!sends.is_empty()).then_some((d.clip, sends, t))
    }

    fn title_key(
        &self,
        c: Timed<&Clip>,
        t: &Title,
        (v, line): (PictureValue, Option<LowerThirdLine>),
        click: KeyClick,
        at: i64,
        out: &mut TitleOut,
    ) {
        let high = t.upper_view();
        let view = if line == Some(LowerThirdLine::Upper) {
            &high
        } else {
            t
        };
        let times = view
            .keys_of(v)
            .iter()
            .map(|k| c.key_time(k.frame).round() as i64);
        let Some(text) = KeyParam::of_text(v) else {
            return;
        };
        let param = line.map_or(text, |l| text.for_line(l));
        self.key_click(times, (c.id, param), click, at, out);
    }

    fn title_style_key(
        &self,
        c: Timed<&Clip>,
        t: &Title,
        v: EffectValue,
        click: KeyClick,
        at: i64,
        out: &mut TitleOut,
    ) {
        let Some(param) = KeyParam::of_style(v) else {
            return;
        };
        let times = Keyed::keys_of(t, v)
            .iter()
            .map(|k| c.key_time(k.frame).round() as i64);
        self.key_click(times, (c.id, param), click, at, out);
    }

    fn title_group_key(
        &self,
        c: Timed<&Clip>,
        t: &Title,
        (vs, line): (&[PictureValue], Option<LowerThirdLine>),
        click: KeyClick,
        at: i64,
        out: &mut TitleOut,
    ) {
        let high = t.upper_view();
        let view = if line == Some(LowerThirdLine::Upper) {
            &high
        } else {
            t
        };
        let items = vs
            .iter()
            .filter_map(|v| {
                let text = KeyParam::of_text(*v)?;
                let param = line.map_or(text, |l| text.for_line(l));
                Some((param, key_times(c, view.keys_of(*v))))
            })
            .collect();
        self.group_click(&c, items, click, at, out);
    }

    fn title_style_group(
        &self,
        c: Timed<&Clip>,
        t: &Title,
        vs: &[EffectValue],
        click: KeyClick,
        at: i64,
        out: &mut TitleOut,
    ) {
        let items = vs
            .iter()
            .filter_map(|v| Some((KeyParam::of_style(*v)?, key_times(c, Keyed::keys_of(t, *v)))))
            .collect();
        self.group_click(&c, items, click, at, out);
    }

    fn group_click(
        &self,
        c: &Clip,
        items: Vec<(KeyParam, Vec<i64>)>,
        click: KeyClick,
        at: i64,
        out: &mut TitleOut,
    ) {
        let pick = |p: KeyParam| KeyframesPick {
            clips: OneOrMany::One(HolderRef::Clip(ClipRef::Id(c.id))),
            param: p,
            frames: None,
            at: Some(OneOrMany::One(TimeSpec::Frames(at))),
        };
        let keyed: Vec<KeyParam> = items
            .iter()
            .filter(|(_, times)| times.contains(&at))
            .map(|(p, _)| *p)
            .collect();
        match click {
            KeyClick::Step(dir) => {
                let times = items.iter().flat_map(|(_, times)| times.iter().copied());
                if let Some(to) = next_key(times, at, dir) {
                    out.seek = Some(to);
                }
            }
            KeyClick::Toggle if keyed.is_empty() => {
                out.push_batch(items.into_iter().map(|(p, _)| {
                    let mut cmd =
                        KeyframesAdd::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(c.id))));
                    cmd.param = p;
                    cmd.at = Some(TimeSpec::Frames(at));
                    Request::Picture(PictureCommand::KeyframesAdd(cmd))
                }));
            }
            KeyClick::Toggle => {
                out.push_batch(keyed.into_iter().map(|p| {
                    Request::Picture(PictureCommand::KeyframesRemove { target: pick(p) })
                }));
            }
            KeyClick::Ease(e) => {
                out.push_batch(keyed.into_iter().map(|p| {
                    let mut cmd = KeyframesSet::new(pick(p));
                    cmd.ease = Some(e);
                    Request::Picture(PictureCommand::KeyframesSet(cmd))
                }));
            }
        }
    }

    fn key_click(
        &self,
        times: impl Iterator<Item = i64>,
        (clip, param): (ClipId, KeyParam),
        click: KeyClick,
        at: i64,
        out: &mut TitleOut,
    ) {
        let holder = OneOrMany::One(HolderRef::Clip(ClipRef::Id(clip)));
        let target = KeyframesPick {
            clips: holder.clone(),
            param,
            frames: None,
            at: Some(OneOrMany::One(TimeSpec::Frames(at))),
        };
        match click {
            KeyClick::Step(dir) => {
                if let Some(to) = next_key(times, at, dir) {
                    out.seek = Some(to);
                }
            }
            KeyClick::Toggle => {
                let req = if times.into_iter().any(|k| k == at) {
                    Request::Picture(PictureCommand::KeyframesRemove { target })
                } else {
                    let mut cmd = KeyframesAdd::new(holder);
                    cmd.param = param;
                    cmd.at = Some(TimeSpec::Frames(at));
                    Request::Picture(PictureCommand::KeyframesAdd(cmd))
                };
                out.push_one(req);
            }
            KeyClick::Ease(e) => {
                let mut cmd = KeyframesSet::new(target);
                cmd.ease = Some(e);
                out.push_one(Request::Picture(PictureCommand::KeyframesSet(cmd)));
            }
        }
    }

    pub(crate) fn add_title(
        &mut self,
        live: &bridge::Bridge,
        ctx: &egui::Context,
        timeline_pos: i64,
        edit_page: bool,
    ) {
        let mut cmd = TitlesAdd::new("Basic Title");
        cmd.at = Some(TimeSpec::Frames(timeline_pos));
        cmd.gap = edit_page;
        self.adding_title = Some(Ask::send_request(
            live,
            ctx,
            Request::Picture(PictureCommand::TitlesAdd(cmd)),
        ));
    }

    pub(crate) fn retype_title(
        &mut self,
        p: Option<&vidcut_project::model::Project>,
        sheet_id: &SheetId,
        text: String,
    ) {
        let Some(mut d) = self.title_dialog.take() else {
            return;
        };
        d.text = text;
        d.dirty = true;
        d.typed = true;
        let stored = p
            .and_then(|p| p.clip(sheet_id, d.clip))
            .and_then(|c| Some(sampled_at(c, c.title()?, d.at)));
        if let Some(s) = stored {
            d.shown = title_of(&d, &s).ok().filter(|t| *t != s);
        }
        self.title_dialog = Some(d);
    }

    pub(crate) fn open_title_dialog(
        &mut self,
        id: ClipId,
        found: Option<&Title>,
        size: [f64; 2],
        focus: bool,
    ) {
        if let Some(d) = &mut self.title_dialog
            && d.clip == id
        {
            d.focus |= focus;
            return;
        }
        self.looks.reread();
        let mut d = TitleDialog::new(id, found, size);
        d.focus = focus;
        self.title_dialog = Some(d);
    }

    pub(crate) fn close_title_form(
        &mut self,
        p: Option<&vidcut_project::model::Project>,
        sheet_id: &SheetId,
    ) -> TitleOut {
        let mut out = TitleOut::default();
        if let Some((clip, sends, t)) = self
            .title_dialog
            .take()
            .filter(|d| d.dirty)
            .and_then(|d| self.title_changes(p, sheet_id, &d))
        {
            out.push_batch(sends);
            out.title_landing = Some((clip, t));
        }
        out
    }

    pub(crate) fn commit_title_form(
        &mut self,
        p: Option<&vidcut_project::model::Project>,
        sheet_id: &SheetId,
        passed: Vec<String>,
    ) -> TitleOut {
        let mut out = TitleOut::default();
        let Some(mut d) = self.title_dialog.take() else {
            return out;
        };
        let stored = p
            .and_then(|p| p.clip(sheet_id, d.clip))
            .and_then(|c| Some(sampled_at(c, c.title()?, d.at)));
        if d.dirty
            && let Some(mut s) = stored
            && let Ok(t) = title_of(&d, &s)
        {
            let mut sent = false;
            for text in passed {
                if text != s.text {
                    out.push_one(Request::Picture(PictureCommand::TitlesSet {
                        clip: ClipRef::Id(d.clip),
                        at: Some(TimeSpec::Frames(d.at)),
                        change: Box::new(TitlesChange {
                            text: Some(text.clone()),
                            ..TitlesChange::default()
                        }),
                    }));
                    s.text = text;
                    sent = true;
                }
            }
            let sends = commands(&d, changes(d.clip, &t, &s, d.at));
            d.fade = None;
            if !sends.is_empty() {
                out.push_batch(sends);
                sent = true;
            }
            if sent {
                out.title_landing = Some((d.clip, t));
            } else {
                d.loaded = false;
            }
            d.dirty = false;
            d.error.clear();
        }
        self.title_dialog = Some(d);
        out
    }

    pub(crate) fn title_tick(&mut self) -> TitleOut {
        let mut out = TitleOut {
            sync_preview: true,
            ..Default::default()
        };
        if let Some(result) = self.adding_title.as_ref().and_then(Ask::take) {
            self.adding_title = None;
            match result {
                Ok(r) => {
                    if let vidcut_commands::Answer::Picture(
                        vidcut_commands::PictureAnswer::TitlesAdd(a),
                    ) = r.result
                    {
                        out.open_title = Some(a.clip);
                    }
                }
                Err(e) => out.say = Some(format!("Add Title: {}", e.message)),
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn title_form(
        &mut self,
        p: Option<&vidcut_project::model::Project>,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        live: &bridge::Bridge,
        position: i64,
        tc: &dyn Fn(i64) -> String,
        src_tc: &dyn Fn(i64) -> String,
    ) -> (bool, TitleOut) {
        let mut title_out = TitleOut::default();
        let Some(mut d) = self.title_dialog.take() else {
            return (false, title_out);
        };
        let fonts = cached_font_choices(ui.ctx());
        let Some(p) = p else {
            return (false, title_out);
        };
        let found = p.find_clip(sheet_id, d.clip).and_then(|(t, c)| {
            let clip = p.tracks(sheet_id).at(t).clips.at(c);
            Some((p.tracks(sheet_id).at(t), clip, clip.clip.title()?))
        });
        if !d.dirty {
            d.at = position;
        }
        let frame = d.at;
        let stored = found.map(|(_, clip, t)| sampled_at(clip, t, d.at));
        match stored.as_ref() {
            Some(t) if !d.loaded || (!d.dirty && d.from.as_ref() != Some(t)) => {
                d.load(t);
                d.from = Some(t.clone());
                d.shown = None;
            }
            None if d.loaded => return (false, title_out),
            _ => {}
        }
        let mut changed = false;
        ui.label(RichText::new("Title").strong());
        match found {
            Some((track, clip, _)) => ui.label(dim(format!(
                "{}   {} – {}   ({})",
                track.place(),
                tc(clip.start),
                tc(clip.end()),
                src_tc(clip.duration)
            ))),
            None => ui.label(dim("Adding…")),
        };
        if let Some(s) = stored.as_ref() {
            let opacity = found.and_then(|(_, c, _)| c.picture.as_ref().map(|p| p.opaque()));
            let current = title_of(&d, s).map(|t| Styled::Titles(TitleLook::of(&t, opacity)));
            let mut picker = d.picker.take().unwrap_or_else(|| {
                Picker::new(
                    LookKind::Titles,
                    self.looks.of(LookKind::Titles),
                    &Styled::Titles(TitleLook::of(s, opacity)),
                )
            });
            let (picked_look, said) = self.looks.look_picker(ui, live, &mut picker, current);
            if said.is_some() {
                title_out.say = said;
            }
            if let Some(Styled::Titles(l)) = picked_look {
                d.load(&l.on(&d.text));
                if l.opacity.unwrap_or(1.0) != opacity.unwrap_or(1.0) {
                    d.fade = Some(l.opacity.unwrap_or(1.0));
                }
                changed = true;
            }
            d.picker = Some(picker);
        }
        let before = d.kind;
        ui.horizontal(|ui| {
            ui.label("Kind");
            changed |= ui
                .radio_value(&mut d.kind, TitleKind::Text, "Text")
                .changed();
            changed |= ui
                .radio_value(&mut d.kind, TitleKind::LowerThird, "Lower Third")
                .changed();
            changed |= ui
                .radio_value(&mut d.kind, TitleKind::Scroll, "Scroll")
                .changed();
        });
        if d.kind != before {
            d.align = Title {
                kind: d.kind,
                ..Title::new("")
            }
            .align();
            d.line.anchor = None;
            d.upper.anchor = None;
        }
        ui.horizontal(|ui| {
            ui.label("Align");
            for (align, label) in ALIGNS {
                changed |= ui.radio_value(&mut d.align, align, label).changed();
            }
        });
        if d.kind != TitleKind::Scroll {
            ui.horizontal_wrapped(|ui| {
                ui.label("Case");
                for (case, label) in CASES {
                    changed |= ui.radio_value(&mut d.case, case, label).changed();
                }
            });
        }
        let out = egui::TextEdit::multiline(&mut d.text)
            .desired_rows(3)
            .desired_width(f32::INFINITY)
            .lock_focus(true)
            .hint_text("Its text; Enter starts a new line")
            .show(ui);
        if let Some(range) = out.cursor_range {
            let r = range.as_sorted_char_range();
            d.selection = (r.start.0, r.end.0);
        }
        let r = out.response.response;
        changed |= r.changed();
        ui.horizontal_wrapped(|ui| {
            let wrap = |d: &mut TitleDialog, open: String, close: &str| {
                d.text = styled(&d.text, d.selection, &open, close);
                d.selection = (0, 0);
                true
            };
            if ui.button(RichText::new("B").strong()).clicked() {
                changed |= wrap(&mut d, "<b>".into(), "</b>");
            }
            if ui.button(RichText::new("I").italics()).clicked() {
                changed |= wrap(&mut d, "<i>".into(), "</i>");
            }
            if ui.button(RichText::new("U").underline()).clicked() {
                changed |= wrap(&mut d, "<u>".into(), "</u>");
            }
            for (label, open, close) in [
                ("Overline", "<o>", "</o>"),
                ("Strike", "<s>", "</s>"),
                ("Super", "<sup>", "</sup>"),
                ("Sub", "<sub>", "</sub>"),
            ] {
                if ui.button(label).clicked() {
                    changed |= wrap(&mut d, open.into(), close);
                }
            }
            swatch(ui, &mut d.word_color, [255, 215, 0]);
            if ui.button("Color").clicked()
                && let Some(c) = vidcut_project::subtitles::color(&d.word_color)
            {
                changed |= wrap(&mut d, format!("<font color=\"{c}\">"), "</font>");
            }
            ui.add(
                egui::TextEdit::singleline(&mut d.word_size)
                    .hint_text("size %")
                    .desired_width(56.0),
            );
            if ui.button("Size").clicked()
                && let Ok(Some(s)) = kept_number(&d.word_size, None, "size")
            {
                changed |= wrap(&mut d, format!("<font size=\"{s}\">"), "</font>");
            }
            let mut face = d.word_font.clone();
            font_list(ui, "title-word-font", &mut face, &fonts);
            d.word_font = face;
            if ui.button("Font").clicked() && !d.word_font.trim().is_empty() {
                let f = vidcut_project::rich::escape(d.word_font.trim()).replace('"', "");
                changed |= wrap(&mut d, format!("<font face=\"{f}\">"), "</font>");
            }
            if ui.button("Plain").clicked() {
                d.text = unstyled(&d.text, d.selection);
                d.selection = (0, 0);
                changed = true;
            }
        });
        if d.focus {
            r.request_focus();
            d.focus = false;
        }
        let scroll = d.kind == TitleKind::Scroll;
        let (kind, align) = (d.kind, d.align);
        let usual = Title::usual_position(d.kind, d.align);
        let size_hint = format!(
            "{}% of the picture",
            percent(Some(Title::usual_size(d.kind, p.height())))
        );
        let [x, y] = Axis::pair(d.size);
        let across_hint = x.shown(Some(usual[0]));
        let down_hint = y.shown(Some(usual[1]));
        let upper_hint = y.shown(Some(usual[1] + Title::UPPER_DROP));
        let mut clicks = Vec::new();
        let mut style_clicks = Vec::new();
        let mut hovered_font = None;
        egui::Grid::new("title-style-fields").show(ui, |ui| {
            let mut style_keys = |ui: &mut egui::Ui, vs: &[EffectValue]| {
                let Some((_, clip, t)) = found else {
                    return;
                };
                let vs: Vec<EffectValue> = vs.iter().copied().filter(|v| t.takes(*v)).collect();
                let all: Vec<Keyframe> = vs
                    .iter()
                    .flat_map(|v| Keyed::keys_of(t, *v).iter().cloned())
                    .collect();
                let (eases, now) = match vs.as_slice() {
                    [] => return,
                    [v] => style_eases(clip, Keyed::keys_of(t, *v), frame),
                    _ => (Ease::ALL.to_vec(), None),
                };
                let marks = mark(clip, &all, frame);
                ui.horizontal(|ui| {
                    if let Some(click) = key_buttons(ui, &marks, &eases, now) {
                        style_clicks.push((vs.clone(), click));
                    }
                });
            };
            let (c, _, h) = d.fields.rows(
                ui,
                "title",
                &fonts,
                &Usual::title(&size_hint),
                (!scroll).then_some((&mut d.tracking, &mut d.line_spacing)),
                Some((&mut d.shape, &mut style_keys)),
            );
            changed |= c;
            hovered_font = h;
            let row = |ui: &mut egui::Ui, label: &str, text: &mut String, hint: &str| {
                ui.label(label);
                ui.add(
                    egui::TextEdit::singleline(text)
                        .hint_text(hint)
                        .min_size(egui::vec2(240.0, 0.0)),
                )
                .changed()
            };
            let mut keys =
                |ui: &mut egui::Ui, vs: &[PictureValue], line: Option<LowerThirdLine>| {
                    let Some((_, clip, t)) = found else {
                        return;
                    };
                    let high = t.upper_view();
                    let view = if line == Some(LowerThirdLine::Upper) {
                        &high
                    } else {
                        t
                    };
                    let all: Vec<Keyframe> = vs
                        .iter()
                        .flat_map(|v| view.keys_of(*v).iter().cloned())
                        .collect();
                    let (eases, now) = match vs {
                        [v] => key_eases(clip, view, *v, frame),
                        _ => (Ease::ALL.to_vec(), None),
                    };
                    let marks = mark(clip, &all, frame);
                    ui.horizontal(|ui| {
                        if let Some(click) = key_buttons(ui, &marks, &eases, now) {
                            clicks.push(((vs.to_vec(), line), click));
                        }
                    });
                };
            let placed: &[PictureValue] = if scroll {
                &[PictureValue::Position]
            } else {
                &[
                    PictureValue::Position,
                    PictureValue::Zoom,
                    PictureValue::Rotation,
                ]
            };
            let mut line_rows = |ui: &mut egui::Ui,
                                 f: &mut LineFields,
                                 line: Option<LowerThirdLine>,
                                 name: &str| {
                ui.label(RichText::new(name).strong());
                ui.label("");
                keys(ui, placed, line);
                ui.end_row();
                let part = if line == Some(LowerThirdLine::Upper) {
                    TitlePart::Upper
                } else {
                    TitlePart::Lower
                };
                let mut moved = anchor_row(ui, f, Title::usual_anchor(kind, align, part));
                moved |= row(ui, "X", &mut f.across, &across_hint);
                keys(ui, &[PictureValue::Position], line);
                ui.end_row();
                if !scroll {
                    let hint = if line == Some(LowerThirdLine::Upper) {
                        &upper_hint
                    } else {
                        &down_hint
                    };
                    moved |= row(ui, "Y", &mut f.down, hint);
                    ui.end_row();
                    moved |= f.zoom_row(ui);
                    keys(ui, &[PictureValue::Zoom], line);
                    ui.end_row();
                    moved |= row(ui, "Rotation", &mut f.rotation, "0°");
                    keys(ui, &[PictureValue::Rotation], line);
                    ui.end_row();
                }
                moved
            };
            if d.kind == TitleKind::LowerThird {
                changed |= line_rows(ui, &mut d.upper, Some(LowerThirdLine::Upper), "Upper Line");
                changed |= line_rows(ui, &mut d.line, Some(LowerThirdLine::Lower), "Lower Line");
            } else {
                changed |= line_rows(ui, &mut d.line, None, "Text");
            }
        });
        ui.label(dim(match d.kind {
            TitleKind::LowerThird => "X and Y: each line's anchor, in pixels from the bottom left.",
            TitleKind::Scroll => "X: the anchor's column, in pixels from the left.",
            TitleKind::Text => "X and Y: the anchor's place, in pixels from the bottom left.",
        }));
        if !d.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &d.error);
        }
        changed |= std::mem::take(&mut d.typed);
        d.dirty |= changed;
        if d.dirty
            && self.inspector_commits()
            && let Some(s) = stored.as_ref()
        {
            match title_of(&d, s) {
                Ok(t) => {
                    let sends = commands(&d, changes(d.clip, &t, s, d.at));
                    d.fade = None;
                    if sends.is_empty() {
                        d.loaded = false;
                    } else {
                        title_out.push_batch(sends);
                        title_out.title_landing = Some((d.clip, t));
                    }
                    d.dirty = false;
                    d.error.clear();
                }
                Err(e) => d.error = e,
            }
        }
        ui.separator();
        if changed && let Some(s) = &stored {
            d.hover_font = None;
            d.shown = title_of(&d, s).ok().filter(|t| t != s);
        } else if hovered_font != d.hover_font
            && let Some(s) = &stored
        {
            if let Some(name) = &hovered_font {
                let kept = std::mem::replace(&mut d.fields.font, name.clone());
                d.shown = title_of(&d, s).ok().filter(|t| t != s);
                d.fields.font = kept;
            } else {
                d.shown = title_of(&d, s).ok().filter(|t| t != s);
            }
            d.hover_font = hovered_font;
        }
        if let Some((_, clip, t)) = found {
            for ((vs, line), click) in clicks {
                match vs.as_slice() {
                    [v] => self.title_key(clip, t, (*v, line), click, frame, &mut title_out),
                    _ => self.title_group_key(clip, t, (&vs, line), click, frame, &mut title_out),
                }
            }
            for (vs, click) in style_clicks {
                match vs.as_slice() {
                    [v] => self.title_style_key(clip, t, *v, click, frame, &mut title_out),
                    _ => self.title_style_group(clip, t, &vs, click, frame, &mut title_out),
                }
            }
        }
        self.title_dialog = Some(d);
        title_out.sync_preview = true;
        (true, title_out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_of_preserves_size_in_points_on_scroll_and_clears_on_text() {
        let mut stored = Title::new("Line 1\nLine 2");
        stored.kind = TitleKind::Scroll;
        stored.style.size = Some(100.0 / 1080.0);
        stored.style.size_in_points = true;

        let mut dialog = TitleDialog::new(
            vidcut_project::model::NextIds::first().alloc_clip(),
            Some(&stored),
            [1920.0, 1080.0],
        );
        dialog.text = "Edited".to_string();
        let edited = title_of(&dialog, &stored).unwrap();
        assert!(edited.style.size_in_points);
        assert_eq!(edited.text, "Edited");

        dialog.kind = TitleKind::Text;
        let as_text = title_of(&dialog, &stored).unwrap();
        assert!(!as_text.style.size_in_points);
    }
}
