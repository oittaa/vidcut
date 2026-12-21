use egui::{Color32, Painter, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;
use vidcut_commands::{
    ColorCommand, GradeKeysAdd, GradeKeysMove, GradeKeysRemove, GradeKeysSet, GradeKeysTarget,
    GradeNodeChange, GradeSet, OneOrMany, Page, Request,
};
use vidcut_project::grade::GradeLevel;
use vidcut_project::grade_keys::{Dissolve, LAST_PROFILE};
use vidcut_project::model::SheetId;
use vidcut_project::model::{Grade, GradeKeyKind, GradeNode, InputSizing, Project, Timed};
use vidcut_project::time::TimeSpec;
use vidcut_settings::shortcuts::Action;

use crate::pages::color_page::{grade_keys_target, grade_targets};

use crate::bridge::PlayerId;
use crate::controls::number::slider;
use crate::controls::theme;
use crate::frame::workspace::Workspace;
use crate::panels::keyframe_editor::{KeyCmd, diamond, dot};
use vidcut_project::lookup::grade::GradeOf;

const LABEL: f32 = 112.0;

const BUTTON: f32 = 15.0;

const ROW: f32 = 18.0;

const RULER: f32 = 18.0;

const NEAR: f32 = 6.0;

const INSET: f32 = 6.0;

const CURVE: egui::Vec2 = egui::Vec2::new(240.0, 140.0);

const ALL_BAR: Color32 = Color32::from_rgb(255, 140, 0);

const COLOR_BAR: Color32 = Color32::from_rgb(70, 190, 110);

const SIZING_BAR: Color32 = Color32::from_rgb(70, 130, 230);

const SIZING: u32 = u32::MAX;

const PICKED: Color32 = Color32::from_rgb(230, 50, 50);

const BAND: Color32 = Color32::from_rgba_premultiplied(60, 60, 70, 60);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum KeyMode {
    #[default]
    All,
    Color,
    Sizing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Picked {
    node: Option<u32>,
    frame: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Aim {
    Track(Option<u32>),
    Key(Picked),
}

#[derive(Debug, Clone)]
enum KeyAct {
    Add(Option<u32>, GradeKeyKind),
    Kind(Option<u32>, Vec<i64>, GradeKeyKind),
    Attributes(Picked),
    Delete(Option<u32>, Vec<i64>),
    Marks(Option<u32>, bool),
    Node(u32, Flag, bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flag {
    On,
    Locked,
    AutoKey,
}

impl Flag {
    fn tip(self) -> &'static str {
        match self {
            Self::On => "Enable/Disable",
            Self::Locked => "Lock",
            Self::AutoKey => "Auto-Keyframe",
        }
    }
}

struct Dynamics {
    of: GradeOf,
    key: Picked,
    start: u8,
    end: u8,
}

#[derive(Default)]
pub(crate) struct GradeKeys {
    mode: KeyMode,
    picked: Vec<Picked>,
    dragging: Option<(Picked, f32)>,
    band: Option<(Option<u32>, f32)>,
    aim: Option<Aim>,
    dynamics: Option<Dynamics>,
}

impl GradeKeys {
    pub(crate) fn forget(&mut self) {
        self.picked.clear();
        self.dragging = None;
        self.band = None;
        self.aim = None;
    }

    fn frames_in(&self, track: Option<u32>) -> Vec<i64> {
        (self.picked.iter())
            .filter(|k| k.node == track)
            .map(|k| k.frame)
            .collect()
    }

    fn shows(&self, track: Option<u32>, frame: i64) -> bool {
        let has = |node| self.picked.contains(&Picked { node, frame });
        has(track) || (track.is_some() && has(None))
    }
}

#[derive(Default)]
struct Span {
    lo: f64,
    hi: f64,
    clip: Option<Timed>,
    sizing: Option<InputSizing>,
}

impl Span {
    fn of(p: &Project, sheet_id: &SheetId, of: &GradeOf) -> Option<Self> {
        match of.clip() {
            Some(id) => {
                let c = p.clip(sheet_id, id)?;
                let sizing = (c.picture.as_ref())
                    .and_then(|x| x.input_sizing.clone())
                    .filter(|_| matches!(of, GradeOf::Clip(..)));
                Some(Self {
                    lo: c.start as f64,
                    hi: c.end() as f64,
                    clip: Some(c.cloned()),
                    sizing,
                })
            }
            None => Some(Self {
                hi: p.end(sheet_id).max(1) as f64,
                ..Self::default()
            }),
        }
    }

    fn time(&self, frame: i64) -> f64 {
        self.clip
            .as_ref()
            .map_or(frame as f64, |c| c.key_time(frame))
    }

    fn sizing(&self) -> Option<&InputSizing> {
        self.sizing.as_ref()
    }
}

#[derive(Clone, Copy)]
struct Map {
    lo: f64,
    hi: f64,
    left: f32,
    width: f32,
}

impl Map {
    fn x(&self, t: f64) -> f32 {
        self.left + ((t - self.lo) / (self.hi - self.lo).max(1.0)) as f32 * self.width
    }

    fn t(&self, x: f32) -> f64 {
        self.lo + f64::from((x - self.left) / self.width.max(1.0)) * (self.hi - self.lo)
    }
}

enum KeyOp {
    Add {
        kind: GradeKeyKind,
        at: i64,
    },
    Set {
        kind: Option<GradeKeyKind>,
        start: Option<u8>,
        end: Option<u8>,
    },
    Move {
        by: i64,
    },
    Remove,
}

fn with_node(mut target: GradeKeysTarget, node: Option<u32>) -> (GradeKeysTarget, Option<u32>) {
    match node {
        Some(SIZING) => {
            target.sizing = true;
            target.layer = None;
            (target, None)
        }
        other => (target, other),
    }
}

fn sizing_frames(s: Option<&InputSizing>) -> Vec<i64> {
    s.map_or_else(Vec::new, |s| s.keys.iter().map(|k| k.frame).collect())
}

fn key_commands(
    (of, g, s): (&GradeOf, &Grade, Option<&InputSizing>),
    op: KeyOp,
    track: Option<u32>,
    frames: Option<&[i64]>,
) -> Vec<Request> {
    let Some(base) = grade_keys_target(of) else {
        return Vec::new();
    };
    let keep =
        |has: &[i64]| frames.map(|f| f.iter().copied().filter(|x| has.contains(x)).collect());
    let parts: Vec<(Option<u32>, Option<Vec<i64>>)> = match track {
        Some(t) => vec![(Some(t), frames.map(<[i64]>::to_vec))],
        None => {
            let nodes: Option<Vec<i64>> = keep(&g.key_frames());
            let sized: Option<Vec<i64>> = keep(&sizing_frames(s));
            let wanted = |f: &Option<Vec<i64>>| f.as_ref().is_none_or(|f| !f.is_empty());
            let clip = matches!(of, GradeOf::Clip(..));
            let mut out = Vec::new();
            if !keyed_nodes(g).is_empty() && wanted(&nodes) {
                out.push((None, nodes));
            }
            if clip && wanted(&sized) {
                out.push((Some(SIZING), sized));
            }
            out
        }
    };
    (parts.into_iter())
        .map(|(t, f)| {
            let (target, node) = with_node(base.clone(), t);
            let frames = f.map(OneOrMany::Many);
            let cmd = match op {
                KeyOp::Add { kind, at } => ColorCommand::GradeKeysAdd(GradeKeysAdd {
                    target,
                    node,
                    at: Some(TimeSpec::Frames(at)),
                    kind,
                    edl: false,
                }),
                KeyOp::Set { kind, start, end } => ColorCommand::GradeKeysSet(GradeKeysSet {
                    target,
                    node,
                    frames,
                    at: None,
                    kind,
                    start,
                    end,
                }),
                KeyOp::Move { by } => ColorCommand::GradeKeysMove(GradeKeysMove {
                    target,
                    node,
                    frames,
                    at: None,
                    by: Some(by),
                    to: None,
                }),
                KeyOp::Remove => ColorCommand::GradeKeysRemove(GradeKeysRemove {
                    target,
                    node,
                    frames,
                    at: None,
                    edl: false,
                }),
            };
            Request::Color(cmd)
        })
        .collect()
}

fn keyed_nodes(g: &Grade) -> Vec<u32> {
    (g.nodes.iter().zip(1u32..))
        .filter(|(d, _)| d.takes_keyframes())
        .map(|(_, n)| n)
        .collect()
}

fn keys_of(g: &Grade, s: Option<&InputSizing>, track: Option<u32>) -> Vec<(i64, bool)> {
    match track {
        Some(SIZING) => s.map_or_else(Vec::new, InputSizing::marks),
        Some(n) => g.node(n).map_or(Vec::new(), GradeNode::marks),
        None => {
            let mut marks: Vec<(i64, bool)> = (g.nodes.iter().flat_map(GradeNode::marks))
                .chain(s.map_or_else(Vec::new, InputSizing::marks))
                .collect();
            marks.sort_unstable_by_key(|m| (m.0, !m.1));
            marks.dedup_by_key(|m| m.0);
            marks
        }
    }
}

fn has_marks(g: &Grade, track: Option<u32>) -> bool {
    (g.nodes.iter().zip(1u32..))
        .filter(|(_, n)| track.is_none_or(|t| t == *n))
        .any(|(d, _)| d.has_edl_keys())
}

fn paint_glyph(painter: &Painter, at: Pos2, glyph: &str, tint: Color32) {
    let font = egui::FontId::proportional(11.0);
    painter.text(at, egui::Align2::CENTER_CENTER, glyph, font, tint);
}

fn track_name(track: Option<u32>) -> String {
    match track {
        Some(SIZING) => "Sizing".into(),
        Some(n) => format!("Node {n:02}"),
        None => "Master".into(),
    }
}

fn tick_frames(fps: f64, ppf: f32) -> i64 {
    let fps = fps.max(1.0);
    [
        1.0,
        5.0,
        10.0,
        fps,
        5.0 * fps,
        10.0 * fps,
        60.0 * fps,
        600.0 * fps,
    ]
    .into_iter()
    .find(|s| *s as f32 * ppf >= 8.0)
    .unwrap_or(3600.0 * fps)
    .round()
    .max(1.0) as i64
}

fn curve(ui: &mut Ui, start: u8, end: u8) {
    let (rect, _) = ui.allocate_exact_size(CURVE, Sense::hover());
    let painter = ui.painter_at(rect);
    let c = theme::colors();
    painter.rect_stroke(
        rect,
        2.0,
        Stroke::new(1.0, c.line),
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink(8.0);
    let d = Dissolve::of(start, end);
    let points: Vec<Pos2> = (0..=100)
        .map(|i| {
            let u = f64::from(i) / 100.0;
            let w = d.at(u) as f32;
            pos2(
                inner.left() + inner.width() * u as f32,
                inner.bottom() - inner.height() * w,
            )
        })
        .collect();
    painter.add(egui::Shape::line(points, Stroke::new(1.5, c.accent)));
}

impl Workspace {
    fn no_grade(&self, sheet_id: &SheetId) -> &'static str {
        match self.shown_level(sheet_id) {
            GradeLevel::Timeline => "Open a timeline",
            _ => "Move the playhead over a clip",
        }
    }

    pub(crate) fn grade_key_cmd_why(
        &self,
        sheet_id: &SheetId,
        cmd: KeyCmd,
    ) -> Option<&'static str> {
        let Some((of, _, g)) = self.grade_shown(sheet_id) else {
            return Some(self.no_grade(sheet_id));
        };
        if matches!(of, GradeOf::Group(..)) {
            return Some("A group grade has no keyframes");
        }
        let Some(span) = self.project().and_then(|p| Span::of(p, sheet_id, &of)) else {
            return Some(self.no_grade(sheet_id));
        };
        let play = self.snap.timeline.position as f64;
        let mut frames = g.key_frames();
        frames.extend(sizing_frames(span.sizing()));
        match cmd {
            KeyCmd::Add => self.color.grade_key_node(&of, &g).err(),
            KeyCmd::Delete if !frames.iter().any(|f| span.time(*f).round() == play) => {
                Some("No keyframe at the playhead")
            }
            KeyCmd::DeleteAll if frames.is_empty() => Some("The grade has no keyframes"),
            _ => None,
        }
    }

    pub(crate) fn grade_key_times(&self, sheet_id: &SheetId) -> Option<Vec<i64>> {
        if self.desk.page != Page::Color {
            return None;
        }
        let (of, _, g) = self.grade_shown(sheet_id)?;
        let span = Span::of(self.project()?, sheet_id, &of)?;
        let mut times: Vec<i64> = (g.key_frames().into_iter())
            .chain(sizing_frames(span.sizing()))
            .map(|f| span.time(f).round())
            .filter(|t| (span.lo..span.hi).contains(t))
            .map(|t| t as i64)
            .collect();
        times.sort_unstable();
        times.dedup();
        Some(times)
    }

    pub(crate) fn grade_key_cmd(&mut self, sheet_id: &SheetId, cmd: KeyCmd) {
        if self.grade_key_cmd_why(sheet_id, cmd).is_some() {
            return;
        }
        let Some((of, _, g)) = self.grade_shown(sheet_id) else {
            return;
        };
        let Some(span) = self.project().and_then(|p| Span::of(p, sheet_id, &of)) else {
            return;
        };
        let mut frames = g.key_frames();
        frames.extend(sizing_frames(span.sizing()));
        frames.sort_unstable();
        frames.dedup();
        let play = self.snap.timeline.position as f64;
        let chosen: Vec<i64> = match cmd {
            KeyCmd::Add => return self.add_grade_key(sheet_id, GradeKeyKind::Dynamic),
            KeyCmd::Delete => (frames.into_iter())
                .filter(|f| span.time(*f).round() == play)
                .collect(),
            KeyCmd::DeleteAll => frames,
        };
        let parts = (&of, &g, span.sizing());
        let commands = key_commands(parts, KeyOp::Remove, None, Some(&chosen));
        self.send_requests(commands, Some("Delete Keyframes".into()));
        self.color.grade_keys.forget();
    }

    pub(crate) fn add_grade_key(&mut self, sheet_id: &SheetId, kind: GradeKeyKind) {
        if self.grade_key_cmd_why(sheet_id, KeyCmd::Add).is_some() {
            return;
        }
        let Some((of, _, g)) = self.grade_shown(sheet_id) else {
            return;
        };
        self.settle_grade(sheet_id, &of, &g);
        let Ok(node) = self.color.grade_key_node(&of, &g) else {
            return;
        };
        let Some(span) = self.project().and_then(|p| Span::of(p, sheet_id, &of)) else {
            return;
        };
        let at = self.snap.timeline.position;
        let commands = key_commands(
            (&of, &g, span.sizing()),
            KeyOp::Add { kind, at },
            node,
            None,
        );
        self.send_requests(commands, Some("Add Keyframe".into()));
    }

    pub(crate) fn static_key_item(&mut self, sheet_id: &SheetId, ui: &mut Ui) {
        if self.desk.page != Page::Color {
            return;
        }
        let why = self.grade_key_cmd_why(sheet_id, KeyCmd::Add);
        let mut button = egui::Button::new("Make Static Keyframe");
        if let Some(key) = self.snap.bindings.first(Action::AddStaticKeyframe) {
            button = button.shortcut_text(key);
        }
        let r = ui.add_enabled(why.is_none(), button);
        let r = match why {
            Some(why) => r.on_disabled_hover_text(why),
            None => r,
        };
        if r.clicked() {
            self.add_grade_key(sheet_id, GradeKeyKind::Static);
            ui.close();
        }
    }

    pub(crate) fn grade_keys_panel(&mut self, sheet_id: &SheetId, ui: &mut Ui) {
        self.dynamics_window(sheet_id, ui.ctx());
        let Some((of, _, g)) = self.grade_shown(sheet_id) else {
            ui.strong("Keyframes");
            return;
        };
        self.settle_grade(sheet_id, &of, &g);
        if matches!(of, GradeOf::Group(..)) {
            ui.add_enabled_ui(false, |ui| ui.strong("Keyframes"));
            return;
        }
        let Some(span) = self.project().and_then(|p| Span::of(p, sheet_id, &of)) else {
            return;
        };
        let mut mode = self.color.grade_keys.mode;
        ui.horizontal(|ui| {
            ui.strong("Keyframes");
            ui.separator();
            crate::controls::dialog::switch(ui, |ui| {
                for (m, text) in [
                    (KeyMode::All, "All"),
                    (KeyMode::Color, "Color"),
                    (KeyMode::Sizing, "Sizing"),
                ] {
                    if ui.selectable_label(mode == m, text).clicked() {
                        mode = m;
                    }
                }
            });
        });
        self.color.grade_keys.mode = mode;
        let current = self
            .color
            .current_grade_node(&g)
            .filter(|n| g.node(*n).is_some_and(GradeNode::takes_keyframes));
        let sizing = matches!(of, GradeOf::Clip(..)).then_some(Some(SIZING));
        let tracks: Vec<Option<u32>> = std::iter::once(None)
            .chain(keyed_nodes(&g).into_iter().map(Some))
            .chain(sizing)
            .collect();
        let mut act = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .show(ui, |ui| {
                act = self.key_tracks(ui, (&of, &g, &span), &tracks, current);
            });
        if let Some(act) = act {
            self.grade_key_act((&of, &g, span.sizing()), act);
        }
    }

    fn key_tracks(
        &mut self,
        ui: &mut Ui,
        (of, g, span): (&GradeOf, &Grade, &Span),
        tracks: &[Option<u32>],
        current: Option<u32>,
    ) -> Option<KeyAct> {
        let c = theme::colors();
        let height = RULER + ROW * tracks.len() as f32;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let left = rect.left() + LABEL;
        let map = Map {
            lo: span.lo,
            hi: span.hi,
            left: left + INSET,
            width: (rect.right() - left - 2.0 * INSET).max(1.0),
        };
        let painter = ui.painter_at(rect);
        let play = self.snap.timeline.position;
        let font = egui::FontId::proportional(11.0);
        let ruler = Rect::from_min_max(
            pos2(left, rect.top()),
            pos2(rect.right(), rect.top() + RULER),
        );
        painter.text(
            pos2(rect.left() + 2.0, ruler.center().y),
            egui::Align2::LEFT_CENTER,
            self.tc(play),
            font.clone(),
            c.text_dim,
        );
        let step = tick_frames(
            self.fps().as_f64(),
            map.width / (span.hi - span.lo).max(1.0) as f32,
        );
        let mut t = (span.lo as i64).div_euclid(step) * step;
        while (t as f64) <= span.hi {
            if (t as f64) >= span.lo {
                let x = map.x(t as f64);
                painter.line_segment(
                    [pos2(x, ruler.bottom() - 5.0), pos2(x, ruler.bottom())],
                    Stroke::new(1.0, c.line),
                );
            }
            t += step;
        }
        let r = ui.interact(
            ruler,
            ui.scope_id().with("grade-key-ruler"),
            Sense::click_and_drag(),
        );
        if (r.clicked() || r.dragged())
            && let Some(p) = r.interact_pointer_pos()
        {
            let at = map.t(p.x).round().clamp(span.lo, span.hi - 1.0) as i64;
            self.seek(PlayerId::Timeline, at, r.dragged());
        }
        let mut act = None;
        let timeline = *of == GradeOf::Timeline;
        for (i, &track) in tracks.iter().enumerate() {
            let top = rect.top() + RULER + ROW * i as f32;
            let row = Rect::from_min_max(pos2(rect.left(), top), pos2(rect.right(), top + ROW));
            let lane = Rect::from_min_max(pos2(left, top), row.max);
            painter.line_segment([row.left_top(), row.right_top()], Stroke::new(1.0, c.line));
            let bar = match (self.color.grade_keys.mode, track) {
                (KeyMode::All, None) => Some(ALL_BAR),
                (KeyMode::Sizing, Some(SIZING)) => Some(SIZING_BAR),
                (KeyMode::Color, Some(n)) if Some(n) == current => Some(COLOR_BAR),
                _ => None,
            };
            if let Some(bar) = bar {
                let mark = Rect::from_min_size(row.left_top(), vec2(3.0, ROW));
                painter.rect_filled(mark, 0.0, bar);
            }
            painter.text(
                pos2(row.left() + 6.0, row.center().y),
                egui::Align2::LEFT_CENTER,
                track_name(track),
                font.clone(),
                c.text,
            );
            if let Some((n, d)) = track.and_then(|n| Some((n, g.node(n)?))) {
                let flags = [
                    (Flag::On, d.on),
                    (Flag::Locked, d.locked),
                    (Flag::AutoKey, d.auto_key),
                ];
                for (j, (flag, lit)) in flags.into_iter().enumerate() {
                    let at = pos2(left - BUTTON * (3 - j) as f32, row.center().y);
                    let spot = Rect::from_center_size(at, vec2(BUTTON - 2.0, ROW - 2.0));
                    let id = ui.scope_id().with(("grade-key-flag", i, j));
                    let b = ui
                        .interact(spot, id, Sense::click())
                        .on_hover_text(flag.tip());
                    let tint = match (flag, lit) {
                        (Flag::AutoKey, true) => theme::KEY_ON,
                        (_, true) => c.text,
                        (_, false) => c.text_dim,
                    };
                    match (flag, lit) {
                        (Flag::On, true) => {
                            painter.circle_filled(at, 4.0, tint);
                        }
                        (Flag::On, false) => {
                            painter.circle_stroke(at, 4.0, Stroke::new(1.0, tint));
                        }
                        (Flag::Locked, true) => paint_glyph(&painter, at, icon::LOCK_SIMPLE, tint),
                        (Flag::Locked, false) => {
                            paint_glyph(&painter, at, icon::LOCK_SIMPLE_OPEN, tint)
                        }
                        (Flag::AutoKey, _) => paint_glyph(&painter, at, icon::DIAMOND, tint),
                    }
                    if b.clicked() {
                        act = Some(KeyAct::Node(n, flag, !lit));
                    }
                }
            }
            let keys = keys_of(g, span.sizing(), track);
            let x_of = |f: i64| map.x(span.time(f));
            let hit = |p: Pos2| {
                keys.iter()
                    .map(|(f, _)| *f)
                    .filter(|f| (x_of(*f) - p.x).abs() <= NEAR)
                    .min_by(|a, b| (x_of(*a) - p.x).abs().total_cmp(&(x_of(*b) - p.x).abs()))
            };
            let state = &self.color.grade_keys;
            for &(f, moving) in &keys {
                let at = pos2(x_of(f), row.center().y);
                if !lane.x_range().contains(at.x) {
                    continue;
                }
                let on = state.shows(track, f);
                let color = if on { PICKED } else { c.text };
                match moving {
                    true => diamond(&painter, at, if on { 6.0 } else { 4.5 }, color),
                    false => dot(&painter, at, if on { 5.0 } else { 3.5 }, color),
                }
            }
            let r = ui.interact(
                lane,
                ui.scope_id().with(("grade-key-lane", i)),
                Sense::click_and_drag(),
            );
            let pointer = r.interact_pointer_pos().or(r.hover_pos());
            let keys_state = &mut self.color.grade_keys;
            let origin = match r.drag_started() {
                true => ui.input(|i| i.pointer.press_origin()).or(pointer),
                false => None,
            };
            if let Some(o) = origin {
                match hit(o) {
                    Some(f) => {
                        let picked = Picked {
                            node: track,
                            frame: f,
                        };
                        if !keys_state.picked.contains(&picked) {
                            keys_state.picked = vec![picked];
                        }
                        keys_state.dragging = Some((picked, o.x));
                    }
                    None => {
                        keys_state.picked.clear();
                        keys_state.band = Some((track, o.x));
                    }
                }
            }
            if let Some((_, from)) = keys_state.band.filter(|(t, _)| *t == track)
                && let Some(p) = pointer
            {
                let (a, b) = (from.min(p.x), from.max(p.x));
                let band = Rect::from_min_max(
                    pos2(a.max(lane.left()), row.top() + 1.0),
                    pos2(b.min(lane.right()), row.bottom() - 1.0),
                );
                painter.rect(
                    band,
                    0.0,
                    BAND,
                    Stroke::new(1.0, c.text_dim),
                    egui::StrokeKind::Inside,
                );
                if r.drag_stopped() {
                    keys_state.band = None;
                    keys_state.picked = (keys.iter())
                        .filter(|(f, _)| (a..=b).contains(&x_of(*f)))
                        .map(|(f, _)| Picked {
                            node: track,
                            frame: *f,
                        })
                        .collect();
                }
            }
            if let Some((d, from)) = keys_state.dragging.filter(|(d, _)| d.node == track)
                && let Some(p) = pointer
            {
                let moving = keys_state.frames_in(track);
                for &f in &moving {
                    let x = x_of(f) + p.x - from;
                    let ghost = pos2(x.clamp(lane.left(), lane.right()), row.center().y);
                    diamond(&painter, ghost, 4.0, PICKED.gamma_multiply(0.5));
                }
                if r.drag_stopped() {
                    keys_state.dragging = None;
                    let by = (map.t(p.x) - map.t(from)).round() as i64;
                    if by != 0 {
                        let parts = (of, g, span.sizing());
                        let commands =
                            key_commands(parts, KeyOp::Move { by }, d.node, Some(&moving));
                        self.send_requests(commands, Some("Move Keyframes".into()));
                    }
                }
            }
            let keys_state = &mut self.color.grade_keys;
            if r.clicked() {
                keys_state.picked = (pointer.and_then(hit).into_iter())
                    .map(|f| Picked {
                        node: track,
                        frame: f,
                    })
                    .collect();
            }
            if r.secondary_clicked() {
                keys_state.aim = Some(match pointer.and_then(hit) {
                    Some(f) => {
                        let picked = Picked {
                            node: track,
                            frame: f,
                        };
                        if !keys_state.picked.contains(&picked) {
                            keys_state.picked = vec![picked];
                        }
                        Aim::Key(picked)
                    }
                    None => Aim::Track(track),
                });
            }
            let aim = keys_state.aim;
            let frames = keys_state.frames_in(track);
            let marks = timeline.then(|| has_marks(g, track));
            r.context_menu(|ui| {
                let chosen = match aim {
                    Some(Aim::Key(k)) if k.node == track => {
                        key_menu(ui, (g, span.sizing()), k, &frames)
                    }
                    Some(Aim::Track(t)) if t == track => track_menu(ui, t, marks),
                    _ => None,
                };
                if chosen.is_some() {
                    act = chosen;
                    ui.close();
                }
            });
        }
        let x = map.x(play as f64);
        if (left..=rect.right()).contains(&x) {
            painter.line_segment(
                [pos2(x, rect.top()), pos2(x, rect.bottom())],
                Stroke::new(1.0, c.playhead),
            );
        }
        act
    }

    fn grade_key_act(&mut self, parts: (&GradeOf, &Grade, Option<&InputSizing>), act: KeyAct) {
        let (of, g, sized) = parts;
        let req = match act {
            KeyAct::Add(node, kind) => {
                let at = self.snap.timeline.position;
                let commands = key_commands(parts, KeyOp::Add { kind, at }, node, None);
                self.color.grade_keys.forget();
                return self.send_requests(commands, Some("Add Keyframe".into()));
            }
            KeyAct::Kind(node, frames, kind) => {
                let op = KeyOp::Set {
                    kind: Some(kind),
                    start: None,
                    end: None,
                };
                let commands = key_commands(parts, op, node, Some(&frames));
                self.color.grade_keys.forget();
                return self.send_requests(commands, Some("Change Keyframes".into()));
            }
            KeyAct::Delete(node, frames) => {
                let commands = key_commands(parts, KeyOp::Remove, node, Some(&frames));
                self.color.grade_keys.forget();
                return self.send_requests(commands, Some("Delete Keyframes".into()));
            }
            KeyAct::Marks(node, on) => {
                let Some(base) = grade_keys_target(of) else {
                    return;
                };
                let (target, node) = with_node(base, node);
                if on {
                    Request::Color(ColorCommand::GradeKeysAdd(GradeKeysAdd {
                        target,
                        node,
                        edl: true,
                        ..Default::default()
                    }))
                } else {
                    Request::Color(ColorCommand::GradeKeysRemove(GradeKeysRemove {
                        target,
                        node,
                        edl: true,
                        ..Default::default()
                    }))
                }
            }
            KeyAct::Node(n, flag, on) => {
                let mut node_change = GradeNodeChange::default();
                match flag {
                    Flag::On => node_change.on = Some(on),
                    Flag::Locked => node_change.locked = Some(on),
                    Flag::AutoKey => node_change.auto_key = Some(on),
                }
                self.send_request(Request::Color(ColorCommand::GradeSet(GradeSet {
                    target: grade_targets(of),
                    node: Some(n),
                    node_change: Box::new(node_change),
                    ..Default::default()
                })));
                return;
            }
            KeyAct::Attributes(k) => {
                let sizing_key = (sized.into_iter().flat_map(|s| &s.keys))
                    .filter(|_| k.node.is_none_or(|m| m == SIZING))
                    .find(|key| key.frame == k.frame)
                    .map(|key| (key.kind, key.start, key.end));
                let key = (g.nodes.iter().zip(1u32..))
                    .filter(|(_, n)| k.node.is_none_or(|m| m == *n))
                    .find_map(|(d, _)| d.keys_on(k.frame).first().copied())
                    .or(sizing_key);
                if let Some((_, start, end)) = key {
                    self.color.grade_keys.dynamics = Some(Dynamics {
                        of: of.clone(),
                        key: k,
                        start,
                        end,
                    });
                }
                return;
            }
        };
        self.color.grade_keys.forget();
        self.send_request(req);
    }

    fn dynamics_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(mut d) = self.color.grade_keys.dynamics.take() else {
            return;
        };
        let mut open = true;
        let (mut ok, mut cancel) = (false, false);
        crate::controls::dialog::window(ctx, "Dynamic Attributes", &mut open, |ui| {
            crate::controls::dialog::form(ui, "dynamics-form", |ui| {
                crate::controls::dialog::row(ui, "Start", |ui| {
                    ui.add(slider(&mut d.start, 0..=LAST_PROFILE));
                });
                crate::controls::dialog::row(ui, "End", |ui| {
                    ui.add(slider(&mut d.end, 0..=LAST_PROFILE));
                });
            });
            curve(ui, d.start, d.end);
            crate::controls::dialog::footer(ui, |ui| {
                ok = crate::controls::dialog::main_button(ui, "OK", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if ok {
            let op = KeyOp::Set {
                kind: None,
                start: Some(d.start),
                end: Some(d.end),
            };
            let shown = self.grade_shown(sheet_id).filter(|(of, ..)| *of == d.of);
            let span = self.project().and_then(|p| Span::of(p, sheet_id, &d.of));
            if let (Some((of, _, g)), Some(span)) = (shown, span) {
                let frames = [d.key.frame];
                let commands =
                    key_commands((&of, &g, span.sizing()), op, d.key.node, Some(&frames));
                self.send_requests(commands, Some("Change Keyframes".into()));
            }
        } else if open && !cancel {
            self.color.grade_keys.dynamics = Some(d);
        }
    }
}

fn key_menu(
    ui: &mut Ui,
    (g, s): (&Grade, Option<&InputSizing>),
    k: Picked,
    frames: &[i64],
) -> Option<KeyAct> {
    let sized = (s.into_iter().flat_map(|s| &s.keys))
        .filter(|_| k.node.is_none_or(|m| m == SIZING))
        .filter(|key| frames.contains(&key.frame))
        .map(|key| key.kind == GradeKeyKind::Static);
    let kinds: Vec<bool> = (g.nodes.iter().zip(1u32..))
        .filter(|(_, n)| k.node.is_none_or(|m| m == *n))
        .flat_map(|(d, _)| frames.iter().flat_map(|f| d.keys_on(*f)))
        .map(|(kind, ..)| kind == GradeKeyKind::Static)
        .chain(sized)
        .collect();
    let mut act = None;
    if kinds.iter().any(|s| *s) && ui.button("Change to Dynamic Keyframe").clicked() {
        act = Some(KeyAct::Kind(k.node, frames.to_vec(), GradeKeyKind::Dynamic));
    }
    if kinds.iter().any(|s| !*s) && ui.button("Change to Static Keyframe").clicked() {
        act = Some(KeyAct::Kind(k.node, frames.to_vec(), GradeKeyKind::Static));
    }
    if ui.button("Change Dynamic Attributes").clicked() {
        act = Some(KeyAct::Attributes(k));
    }
    ui.separator();
    if ui.button("Delete Selected Keyframe").clicked() {
        act = Some(KeyAct::Delete(k.node, frames.to_vec()));
    }
    act
}

fn track_menu(ui: &mut Ui, track: Option<u32>, marks: Option<bool>) -> Option<KeyAct> {
    let mut act = None;
    if ui.button("Add Static Keyframe").clicked() {
        act = Some(KeyAct::Add(track, GradeKeyKind::Static));
    }
    if ui.button("Add Dynamic Keyframe").clicked() {
        act = Some(KeyAct::Add(track, GradeKeyKind::Dynamic));
    }
    if let Some(has) = marks {
        ui.separator();
        if ui.button("Add EDL Marks on Tracks").clicked() {
            act = Some(KeyAct::Marks(track, true));
        }
        let delete = ui.add_enabled(has, egui::Button::new("Delete EDL Marks on Tracks"));
        if delete.clicked() {
            act = Some(KeyAct::Marks(track, false));
        }
    }
    act
}

impl crate::pages::effects_page::EffectsPage {
    fn grade_key_node(&self, of: &GradeOf, g: &Grade) -> Result<Option<u32>, &'static str> {
        let clip = matches!(of, GradeOf::Clip(..));
        match self.grade_keys.mode {
            KeyMode::All if keyed_nodes(g).is_empty() && !clip => Err("The grade has no corrector"),
            KeyMode::All => Ok(None),
            KeyMode::Sizing if !clip => Err("Move the playhead over a clip"),
            KeyMode::Sizing => Ok(Some(SIZING)),
            KeyMode::Color => self
                .current_grade_node(g)
                .filter(|n| g.node(*n).is_some_and(GradeNode::takes_keyframes))
                .map(Some)
                .ok_or("Select a corrector or a key mixer"),
        }
    }
}
