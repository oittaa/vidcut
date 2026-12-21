use std::collections::VecDeque;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, CursorIcon, Event, EventFilter, ImeEvent, Key, Modifiers, Pos2, Rect, Sense,
    Stroke, Vec2, pos2, vec2,
};
use egui::text_selection::text_cursor_state::is_word_char;
use vidcut_project::letters::Letters;
use vidcut_project::model::{ClipId, TitlePart};
use vidcut_project::rich;

const UNDO_KEPT: usize = 100;
const MERGE: Duration = Duration::from_secs(1);
const CARET: f32 = 2.0;
const SHADE: f32 = 0.45;
const EMPTY_SHARE: f32 = 0.3;
const TICK: f32 = 0.15;
const BRACKET: Color32 = Color32::from_rgb(80, 200, 80);

#[derive(Debug, Clone, Copy)]
struct Spot {
    at: usize,
    x: [f32; 2],
    y: [f32; 2],
    rtl: bool,
}

impl Spot {
    fn lead(&self) -> f32 {
        if self.rtl { self.x[1] } else { self.x[0] }
    }

    fn trail(&self) -> f32 {
        if self.rtl { self.x[0] } else { self.x[1] }
    }
}

#[derive(Debug, Clone, Copy)]
struct Turn {
    pivot: Pos2,
    stretch: f32,
    sin: f32,
    cos: f32,
}

impl Turn {
    fn on(self, x: f32, y: f32) -> Pos2 {
        let d = pos2(x, y) - self.pivot;
        let across = d.x * self.stretch;
        self.pivot
            + vec2(
                across * self.cos + d.y * self.sin,
                -across * self.sin + d.y * self.cos,
            )
    }

    fn back(self, p: Pos2) -> Pos2 {
        let d = p - self.pivot;
        self.pivot
            + vec2(
                (d.x * self.cos - d.y * self.sin) / self.stretch,
                d.x * self.sin + d.y * self.cos,
            )
    }
}

#[derive(Debug)]
struct Line {
    turn: Turn,
    y: [f32; 2],
    spots: Vec<Spot>,
}

impl Line {
    fn first(&self) -> usize {
        self.spots.iter().map(|s| s.at).min().unwrap_or(0)
    }

    fn empty(&self) -> bool {
        matches!(&self.spots[..], [only] if only.x[0] == only.x[1])
    }

    fn stops(&self) -> Vec<(usize, f32)> {
        if self.empty() {
            return self.spots.iter().map(|s| (s.at, s.x[0])).collect();
        }
        self.spots
            .iter()
            .flat_map(|s| [(s.at, s.lead()), (s.at + 1, s.trail())])
            .collect()
    }

    fn nearest(&self, x: f32) -> usize {
        self.stops()
            .into_iter()
            .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
            .map_or(0, |s| s.0)
    }

    fn ends(&self) -> (usize, usize) {
        let stops = self.stops();
        let lo = stops.iter().map(|s| s.0).min().unwrap_or(0);
        let hi = stops.iter().map(|s| s.0).max().unwrap_or(0);
        (lo, hi)
    }

    fn span(&self, s: &Spot) -> [f32; 2] {
        if s.x[0] == s.x[1] {
            [s.x[0], s.x[0] + (self.y[1] - self.y[0]) * EMPTY_SHARE]
        } else {
            s.x
        }
    }

    fn gap(&self, p: Pos2) -> f32 {
        let q = self.turn.back(p);
        (self.y[0] - q.y).max(q.y - self.y[1]).max(0.0)
    }
}

#[derive(Debug)]
pub(crate) struct Laid {
    lines: Vec<Line>,
    home: [Pos2; 2],
}

impl Laid {
    pub(crate) fn new(
        all: &[Letters],
        picture: Rect,
        size: (f32, f32),
        drop: impl Fn(&Letters) -> f32,
        home: [Pos2; 2],
    ) -> Self {
        let scale = vec2(picture.width() / size.0, picture.height() / size.1);
        let mut lines: Vec<Line> = Vec::new();
        for b in all {
            let dy = drop(b);
            let (sin, cos) = (b.turn.to_radians() as f32).sin_cos();
            let turn = Turn {
                pivot: picture.min + vec2(b.pivot[0] * scale.x, b.pivot[1] * scale.y),
                stretch: b.stretch,
                sin,
                cos,
            };
            let mut open: Option<Line> = None;
            for l in &b.letters {
                let spot = Spot {
                    at: l.at,
                    x: l.x.map(|v| picture.min.x + v * scale.x),
                    y: l.y.map(|v| picture.min.y + (v + dy) * scale.y),
                    rtl: l.rtl,
                };
                match &mut open {
                    Some(line) if line.y == spot.y => line.spots.push(spot),
                    _ => {
                        lines.extend(open.take());
                        open = Some(Line {
                            turn,
                            y: spot.y,
                            spots: vec![spot],
                        });
                    }
                }
            }
            lines.extend(open);
        }
        lines.sort_by_key(Line::first);
        Self { lines, home }
    }

    fn caret(&self, c: usize) -> Option<(usize, f32)> {
        let mut before: Option<(usize, f32, usize)> = None;
        for (i, l) in self.lines.iter().enumerate() {
            for s in &l.spots {
                if s.at == c {
                    return Some((i, s.lead()));
                }
                if s.at < c && before.is_none_or(|b| s.at >= b.2) {
                    before = Some((i, s.trail(), s.at));
                }
            }
        }
        before
            .map(|(i, x, _)| (i, x))
            .or_else(|| Some((0, self.lines.first()?.spots.first()?.lead())))
    }

    fn caret_ends(&self, c: usize) -> [Pos2; 2] {
        match self.caret(c) {
            Some((i, x)) => {
                let l = &self.lines[i];
                [l.turn.on(x, l.y[0]), l.turn.on(x, l.y[1])]
            }
            None => self.home,
        }
    }

    fn hit(&self, p: Pos2) -> Option<usize> {
        let line = self
            .lines
            .iter()
            .min_by(|a, b| a.gap(p).total_cmp(&b.gap(p)))?;
        Some(line.nearest(line.turn.back(p).x))
    }

    fn column(&self, c: usize) -> Option<f32> {
        self.caret(c).map(|(_, x)| x)
    }

    fn vertical(&self, c: usize, down: bool, column: f32) -> Option<usize> {
        let (i, _) = self.caret(c)?;
        let to = if down { i + 1 } else { i.checked_sub(1)? };
        self.lines.get(to).map(|l| l.nearest(column))
    }

    fn line_ends(&self, c: usize) -> Option<(usize, usize)> {
        let (i, _) = self.caret(c)?;
        Some(self.lines[i].ends())
    }

    fn paint(&self, painter: &egui::Painter, (a, b): (usize, usize), fill: egui::Color32) {
        for l in &self.lines {
            for s in l.spots.iter().filter(|s| a <= s.at && s.at < b) {
                let x = l.span(s);
                let points = vec![
                    l.turn.on(x[0], l.y[0]),
                    l.turn.on(x[1], l.y[0]),
                    l.turn.on(x[1], l.y[1]),
                    l.turn.on(x[0], l.y[1]),
                ];
                painter.add(egui::Shape::convex_polygon(points, fill, Stroke::NONE));
            }
        }
    }

    fn brackets(&self, painter: &egui::Painter, (a, b): (usize, usize), stroke: Stroke) {
        for l in &self.lines {
            let xs = (l.spots.iter())
                .filter(|s| a <= s.at && s.at < b)
                .flat_map(|s| l.span(s));
            let Some((x0, x1)) = xs.fold(None, |r: Option<(f32, f32)>, v| {
                Some(r.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))))
            }) else {
                continue;
            };
            let tick = (l.y[1] - l.y[0]) * TICK;
            for (y, t) in [(l.y[0], tick), (l.y[1], -tick)] {
                let line = [(x0, y + t), (x0, y), (x1, y), (x1, y + t)];
                let line = line.map(|(x, y)| l.turn.on(x, y)).to_vec();
                painter.add(egui::Shape::line(line, stroke));
            }
        }
    }
}

#[derive(Debug, Clone)]
struct Step {
    text: String,
    caret: usize,
    anchor: usize,
}

#[derive(Debug, Clone, PartialEq, Hash)]
enum Kind {
    Title,
    Node(String),
}

#[derive(Debug)]
pub(crate) struct Typing {
    pub(crate) clip: ClipId,
    kind: Kind,
    part: Option<TitlePart>,
    caret: usize,
    anchor: usize,
    press: Option<Pos2>,
    column: Option<f32>,
    preedit: Option<(usize, usize)>,
    undo: VecDeque<Step>,
    redo: Vec<Step>,
    typed_at: Option<Instant>,
    fresh: bool,
    held: bool,
    since: Instant,
}

fn next_word(chars: &[char], mut c: usize) -> usize {
    while c < chars.len() && !is_word_char(chars[c]) {
        c += 1;
    }
    while c < chars.len() && is_word_char(chars[c]) {
        c += 1;
    }
    c
}

fn previous_word(chars: &[char], mut c: usize) -> usize {
    while c > 0 && !is_word_char(chars[c - 1]) {
        c -= 1;
    }
    while c > 0 && is_word_char(chars[c - 1]) {
        c -= 1;
    }
    c
}

fn word_at(chars: &[char], c: usize) -> (usize, usize) {
    let c = c.min(chars.len());
    let word = |i: usize| chars.get(i).is_some_and(|ch| is_word_char(*ch));
    if !word(c) && !(c > 0 && word(c - 1)) {
        return (c, (c + 1).min(chars.len()));
    }
    let mut a = c;
    while a > 0 && word(a - 1) {
        a -= 1;
    }
    let mut b = c;
    while word(b) {
        b += 1;
    }
    (a, b)
}

fn printable(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(char::is_control)
}

fn part_bounds(text: &str, part: Option<TitlePart>) -> (usize, usize) {
    let plain = rich::plain(text);
    let n = plain.chars().count();
    match part {
        Some(TitlePart::Upper) => {
            let end = plain.find('\n').map_or(0, |i| plain[..i].chars().count());
            (0, end)
        }
        Some(TitlePart::Lower) => {
            let start = plain.rfind('\n').map_or(0, |i| plain[..=i].chars().count());
            (start, n)
        }
        _ => (0, n),
    }
}

impl Typing {
    pub(crate) fn new(clip: ClipId, press: Option<Pos2>) -> Self {
        Self::of(Kind::Title, None, clip, press)
    }

    pub(crate) fn line(clip: ClipId, part: TitlePart, press: Option<Pos2>) -> Self {
        Self::of(Kind::Title, Some(part), clip, press)
    }

    pub(super) fn node(clip: ClipId, node: &str, press: Option<Pos2>) -> Self {
        Self::of(Kind::Node(node.to_string()), None, clip, press)
    }

    fn of(kind: Kind, part: Option<TitlePart>, clip: ClipId, press: Option<Pos2>) -> Self {
        Self {
            clip,
            kind,
            part,
            caret: usize::MAX,
            anchor: usize::MAX,
            press,
            column: None,
            preedit: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
            typed_at: None,
            fresh: true,
            held: false,
            since: Instant::now(),
        }
    }

    pub(crate) fn part(&self) -> Option<TitlePart> {
        self.part
    }

    pub(crate) fn passed(&self) -> Vec<String> {
        self.undo.iter().map(|s| s.text.clone()).collect()
    }

    pub(super) fn selection(&self) -> Option<(usize, usize)> {
        let (a, b) = self.range();
        (a < b && b != usize::MAX).then_some((a, b))
    }

    fn range(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    fn to(&mut self, c: usize, extend: bool) {
        self.caret = c;
        if !extend {
            self.anchor = c;
        }
        self.since = Instant::now();
    }

    fn remember(&mut self, text: &str, merge: bool) {
        let now = Instant::now();
        let joined = merge && self.typed_at.is_some_and(|t| now - t < MERGE);
        self.typed_at = merge.then_some(now);
        if joined {
            return;
        }
        self.undo.push_back(Step {
            text: text.to_string(),
            caret: self.caret,
            anchor: self.anchor,
        });
        while self.undo.len() > UNDO_KEPT {
            self.undo.pop_front();
        }
        self.redo.clear();
    }

    fn put(&mut self, text: &mut String, (a, b): (usize, usize), with: &str, merge: bool) {
        if a == b && with.is_empty() {
            return;
        }
        self.remember(text, merge && a == b && !with.contains(char::is_whitespace));
        *text = rich::edited(text, (a, b), with);
        self.to(a + with.chars().count(), false);
    }

    fn typed(&mut self, text: &mut String, with: &str) {
        self.put(text, self.range(), with, self.kind == Kind::Title);
    }

    fn back_to(&mut self, text: &mut String, step: Step, redo: bool) {
        let now = Step {
            text: std::mem::replace(text, step.text),
            caret: self.caret,
            anchor: self.anchor,
        };
        if redo {
            self.undo.push_back(now);
        } else {
            self.redo.push(now);
        }
        self.caret = step.caret;
        self.anchor = step.anchor;
        self.typed_at = None;
        self.since = Instant::now();
    }

    fn key(&mut self, text: &mut String, laid: &Laid, key: Key, m: Modifiers) -> bool {
        let chars: Vec<char> = rich::plain(text).chars().collect();
        let (lo, hi) = part_bounds(text, self.part);
        let (a, b) = self.range();
        let word = m.alt || m.ctrl;
        match key {
            Key::ArrowLeft | Key::ArrowRight => {
                let right = key == Key::ArrowRight;
                let to = if m.mac_cmd {
                    let (line_lo, line_hi) = laid
                        .line_ends(self.caret)
                        .map_or((lo, hi), |(x, y)| (x.max(lo), y.min(hi)));
                    if right { line_hi } else { line_lo }
                } else if word {
                    if right {
                        next_word(&chars, self.caret).min(hi)
                    } else {
                        previous_word(&chars, self.caret).max(lo)
                    }
                } else if a != b && !m.shift {
                    if right { b } else { a }
                } else if right {
                    (self.caret + 1).min(hi)
                } else {
                    self.caret.saturating_sub(1).max(lo)
                };
                self.to(to, m.shift);
                self.column = None;
            }
            Key::ArrowUp | Key::ArrowDown => {
                let down = key == Key::ArrowDown;
                let column = self.column.or_else(|| laid.column(self.caret));
                let to = match column.filter(|_| !m.command) {
                    Some(x) => laid.vertical(self.caret, down, x).map(|c| c.clamp(lo, hi)),
                    None => Some(if down { hi } else { lo }),
                };
                if let Some(to) = to {
                    self.to(to, m.shift);
                }
                self.column = column;
            }
            Key::Home | Key::End => {
                let end = key == Key::End;
                let (line_lo, line_hi) = match laid.line_ends(self.caret) {
                    Some((x, y)) if !m.command => (x.max(lo), y.min(hi)),
                    _ => (lo, hi),
                };
                self.to(if end { line_hi } else { line_lo }, m.shift);
                self.column = None;
            }
            Key::Backspace | Key::Delete => {
                let range = if a != b {
                    (a, b)
                } else if key == Key::Backspace {
                    let from = if word {
                        previous_word(&chars, a)
                    } else {
                        a.saturating_sub(1)
                    };
                    (from.max(lo), a)
                } else {
                    let to = if word { next_word(&chars, a) } else { a + 1 };
                    (a, to.min(hi))
                };
                self.put(text, range, "", false);
            }
            Key::Enter if self.part.is_none() => self.put(text, (a, b), "\n", false),
            Key::Tab if m.is_none() => {
                self.put(text, (a, b), "\t", false);
            }
            Key::A if m.command => {
                self.anchor = lo;
                self.to(hi, true);
            }
            Key::Z if m.command && !m.shift => {
                if let Some(step) = self.undo.pop_back() {
                    self.back_to(text, step, false);
                }
            }
            Key::Z | Key::Y if m.command => {
                if let Some(step) = self.redo.pop() {
                    self.back_to(text, step, true);
                }
            }
            Key::Escape => return self.kind == Kind::Title,
            _ => {}
        }
        false
    }

    fn ime(&mut self, text: &mut String, e: &ImeEvent) {
        let range = self.preedit.unwrap_or_else(|| self.range());
        let (lo, hi) = part_bounds(text, self.part);
        let clean = |s: &str| {
            if self.part.is_some() {
                s.replace("\r\n", " ").replace(['\n', '\r'], " ")
            } else {
                s.to_string()
            }
        };
        match e {
            ImeEvent::Preedit { text: s, .. } => {
                let s = clean(s);
                if s.is_empty() && self.preedit.is_none() {
                    return;
                }
                if self.preedit.is_none() {
                    self.remember(text, false);
                }
                *text = rich::edited(text, range, &s);
                let end = range.0 + s.chars().count();
                self.preedit = (!s.is_empty()).then_some((range.0, end));
                self.to(end, false);
            }
            ImeEvent::Commit(s) => {
                let s = clean(s);
                if s.is_empty() && self.preedit.is_none() {
                    return;
                }
                if self.preedit.is_none() {
                    self.remember(text, false);
                }
                *text = rich::edited(text, range, &s);
                self.preedit = None;
                self.to(range.0 + s.chars().count(), false);
            }
            ImeEvent::DeleteSurrounding {
                before_chars,
                after_chars,
            } if self.caret == self.anchor => {
                let from = self.caret.saturating_sub(*before_chars).max(lo);
                let to = (self.caret + after_chars).min(hi);
                self.put(text, (from, to), "", false);
            }
            _ => {}
        }
    }

    fn events(&mut self, ui: &egui::Ui, text: &mut String, laid: &Laid) -> bool {
        let events = ui.input_mut(|i| {
            let (mine, rest): (Vec<Event>, Vec<Event>) =
                std::mem::take(&mut i.events).into_iter().partition(|e| {
                    matches!(
                        e,
                        Event::Text(_)
                            | Event::Key { .. }
                            | Event::Copy
                            | Event::Cut
                            | Event::Paste(_)
                            | Event::Ime(_)
                    )
                });
            i.events = rest;
            mine
        });
        let mut done = false;
        for e in events {
            let (a, b) = self.range();
            match e {
                Event::Text(s) if printable(&s) => self.typed(text, &s),
                Event::Paste(s) => {
                    let mut s = s.replace("\r\n", "\n").replace('\r', "\n");
                    if self.part.is_some() {
                        s = s.replace('\n', " ");
                    }
                    self.put(text, (a, b), &s, false);
                }
                Event::Copy | Event::Cut if a != b => {
                    let chosen: String = rich::plain(text).chars().skip(a).take(b - a).collect();
                    ui.ctx().copy_text(chosen);
                    if matches!(e, Event::Cut) {
                        self.put(text, (a, b), "", false);
                    }
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => done |= self.key(text, laid, key, modifiers),
                Event::Ime(ime) => self.ime(text, &ime),
                _ => {}
            }
        }
        done
    }

    fn mouse(&mut self, ui: &egui::Ui, resp: &egui::Response, text: &str, laid: &Laid) {
        let (lo, hi) = part_bounds(text, self.part);
        if let Some(p) = self.press.take()
            && let Some(c) = laid.hit(p)
        {
            self.to(c.clamp(lo, hi), false);
        }
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let shift = ui.input(|i| i.modifiers.shift);
        if ui.input(|i| i.pointer.primary_pressed())
            && (resp.is_pointer_button_down_on() || resp.clicked())
            && let Some(c) = pointer.and_then(|p| laid.hit(p))
        {
            self.to(c.clamp(lo, hi), shift);
            self.held = true;
            self.column = None;
        }
        if self.held
            && resp.dragged()
            && let Some(c) = pointer.and_then(|p| laid.hit(p))
        {
            self.to(c.clamp(lo, hi), true);
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            self.held = false;
        }
        let chars: Vec<char> = rich::plain(text).chars().collect();
        if resp.triple_clicked() {
            self.anchor = lo;
            self.to(hi, true);
        } else if resp.double_clicked() {
            let (a, b) = word_at(&chars, self.caret);
            self.anchor = a.clamp(lo, hi);
            self.to(b.clamp(lo, hi), true);
        }
    }

    pub(crate) fn frame(
        &mut self,
        ui: &egui::Ui,
        text: &str,
        laid: &Laid,
        outline: [Pos2; 4],
        area: Option<Rect>,
    ) -> (Option<String>, bool) {
        let id = ui.scope_id().with(("title-text", &self.kind, self.clip));
        let over = Rect::from_points(&outline).expand(CARET * 2.0);
        let resp = ui.interact(area.unwrap_or(over), id, Sense::click_and_drag());
        if resp.hover_pos().is_some_and(|p| over.contains(p)) {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }
        let (lo, hi) = part_bounds(text, self.part);
        self.caret = self.caret.clamp(lo, hi);
        self.anchor = self.anchor.clamp(lo, hi);
        if self.fresh {
            resp.request_focus();
        }
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            )
        });
        let outside = ui.input(|i| i.pointer.any_pressed()) && !resp.hovered();
        if !self.fresh && (!resp.has_focus() || outside) {
            ui.memory_mut(|m| m.surrender_focus(id));
            return (None, true);
        }
        self.fresh = false;
        self.mouse(ui, &resp, text, laid);
        let mut edited = text.to_string();
        let done = self.events(ui, &mut edited, laid);
        let changed = (edited != text).then_some(edited);
        if done {
            ui.memory_mut(|m| m.surrender_focus(id));
            return (changed, true);
        }
        (changed, false)
    }

    pub(crate) fn paint(&self, ui: &egui::Ui, laid: &Laid, outline: [Pos2; 4], clip: Rect) {
        let painter = ui.painter_at(clip);
        let ends = laid.caret_ends(self.caret);
        match self.kind {
            Kind::Title => self.paint_title(ui, &painter, laid, ends),
            Kind::Node(_) => {
                laid.brackets(&painter, self.range(), Stroke::new(CARET / 2.0, BRACKET));
                painter.line_segment(ends, Stroke::new(CARET, Color32::WHITE));
                let top = Rect::from_center_size(ends[0], Vec2::splat(CARET * 2.5));
                painter.rect_filled(top, 0.0, Color32::WHITE);
            }
        }
        let rect = Rect::from_points(&outline);
        let cursor_rect = Rect::from_points(&ends).expand(CARET / 2.0);
        ui.ctx().output_mut(|o| {
            o.ime = Some(egui::output::IMEOutput {
                purpose: egui::IMEPurpose::Normal,
                rect,
                cursor_rect,
                should_interrupt_composition: false,
            });
        });
    }

    fn paint_title(&self, ui: &egui::Ui, painter: &egui::Painter, laid: &Laid, ends: [Pos2; 2]) {
        let visuals = ui.visuals();
        let fill = visuals.selection.bg_fill.gamma_multiply(SHADE);
        laid.paint(painter, self.range(), fill);
        let style = &visuals.text_cursor;
        let on = if style.blink {
            let period = style.on_duration + style.off_duration;
            let t = self.since.elapsed().as_secs_f32() % period;
            let wait = if t < style.on_duration {
                style.on_duration - t
            } else {
                period - t
            };
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f32(wait.max(0.01)));
            t < style.on_duration
        } else {
            true
        };
        if on {
            painter.line_segment(ends, Stroke::new(CARET, style.stroke.color));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Laid, Typing, part_bounds};
    use eframe::egui::{Key, Modifiers, Pos2, Rect, pos2};
    use vidcut_project::model::{NextIds, TitlePart};

    fn empty_laid() -> Laid {
        Laid::new(
            &[],
            Rect::from_min_max(Pos2::ZERO, pos2(100.0, 100.0)),
            (100.0, 100.0),
            |_| 0.0,
            [Pos2::ZERO, pos2(0.0, 10.0)],
        )
    }

    #[test]
    fn tab_key_inserts_tab_in_title_edit() {
        let mut typing = Typing::new(NextIds::first().alloc_clip(), None);
        typing.to(1, false);
        let mut text = "AB".to_string();
        let done = typing.key(&mut text, &empty_laid(), Key::Tab, Modifiers::NONE);
        assert!(!done);
        assert_eq!(text, "A\tB");
        assert_eq!(typing.caret, 2);
    }

    #[test]
    fn lower_third_upper_line_edit_stays_inside_upper_line() {
        let mut text = "TITLE\nSample".to_string();
        assert_eq!(part_bounds(&text, Some(TitlePart::Upper)), (0, 5));
        let mut typing = Typing::line(NextIds::first().alloc_clip(), TitlePart::Upper, None);
        typing.to(5, false);
        let laid = empty_laid();
        typing.key(&mut text, &laid, Key::Delete, Modifiers::NONE);
        assert_eq!(text, "TITLE\nSample");
        typing.key(&mut text, &laid, Key::Enter, Modifiers::NONE);
        assert_eq!(text, "TITLE\nSample");
        typing.key(&mut text, &laid, Key::A, Modifiers::COMMAND);
        assert_eq!(typing.range(), (0, 5));
        typing.key(&mut text, &laid, Key::Backspace, Modifiers::NONE);
        assert_eq!(text, "\nSample");
        assert_eq!(part_bounds(&text, Some(TitlePart::Upper)), (0, 0));
    }

    #[test]
    fn lower_third_lower_line_edit_stays_inside_lower_line() {
        let mut text = "TITLE\nSample".to_string();
        assert_eq!(part_bounds(&text, Some(TitlePart::Lower)), (6, 12));
        let mut typing = Typing::line(NextIds::first().alloc_clip(), TitlePart::Lower, None);
        typing.to(6, false);
        let laid = empty_laid();
        typing.key(&mut text, &laid, Key::Backspace, Modifiers::NONE);
        assert_eq!(text, "TITLE\nSample");
        typing.key(&mut text, &laid, Key::ArrowLeft, Modifiers::NONE);
        assert_eq!(typing.caret, 6);
        typing.key(&mut text, &laid, Key::Tab, Modifiers::NONE);
        assert_eq!(text, "TITLE\n\tSample");
        typing.key(&mut text, &laid, Key::A, Modifiers::COMMAND);
        assert_eq!(typing.range(), (6, 13));
    }
}
