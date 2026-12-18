use std::time::{Duration, Instant};
use vidcut_commands::{DynamicZoomSet, GuiPanel, OneOrMany, Page, PictureChange, ZoomBoxSet};
use vidcut_project::model::SheetId;

use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use serde_json::{Value, json};
use vidcut_project::keyframes::PictureValue;
use vidcut_project::model::{
    AutoColor, Clip, ClipId, CompositeMode, DynamicZoom, Ease, Handle, Keyframe, Picture,
    PictureTool, Project, Timed, TrackKind, ZoomBox,
};
use vidcut_project::place::{Level, anchored, apply};
use vidcut_settings::shortcuts::Action;

use crate::bridge::{self, Place};
use crate::color::window_overlay::Framing;
use crate::timeline::tools::landing;
use crate::workspace::Workspace;
use vidcut_project::lookup::grade::GradeOf;
use vidcut_project::lookup::picture::{has_picture, takes_effects, zoom_shown};

const GRAB: f32 = 6.0;
const SNAP: f32 = 8.0;
const LIFT: f32 = 26.0;
const LINES: [f64; 3] = [1.0 / 3.0, 0.5, 2.0 / 3.0];
const ZOOM: (f64, f64) = (0.01, 100.0);
const START: Color32 = Color32::from_rgb(70, 200, 90);
const END: Color32 = Color32::from_rgb(230, 70, 60);
const TURN_BAND: f32 = 12.0;
const STEP: f64 = 15.0;
const NOTCH_ZOOM: f64 = 1.1;
const STILL: Duration = Duration::from_millis(400);
const TOOL_DOT: f32 = 3.0;
const TOOL_DOT_ON: Color32 = Color32::from_rgb(230, 50, 50);
const DIMMED: f32 = 0.45;
const ACCEL_MIN: f64 = 0.15;
const ACCEL_MAX: f64 = 0.85;
const ACCEL_COLOR: Color32 = Color32::from_rgb(0, 128, 128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    pub(super) const ALL: [Side; 4] = [Side::Left, Side::Right, Side::Top, Side::Bottom];

    pub(super) fn across(self) -> bool {
        matches!(self, Side::Left | Side::Right)
    }

    fn factor(axis: Vec2, (from, to): (Vec2, Vec2)) -> Option<f64> {
        let (s0, s1) = (from.dot(axis), to.dot(axis));
        (s0.abs() > 1.0).then(|| f64::from(s1 / s0))
    }

    pub(super) fn stretched(
        self,
        axis: Vec2,
        held_at: (Vec2, Vec2),
        [zx, zy]: [f64; 2],
        at: impl Fn(f64, f64) -> f64,
    ) -> Option<[f64; 2]> {
        let k = Self::factor(axis, held_at)?;
        Some(if self.across() {
            [at(zx, k), zy]
        } else {
            [zx, at(zy, k)]
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Boxed {
    Start,
    End,
}

impl Boxed {
    fn of(self, z: &DynamicZoom) -> ZoomBox {
        match self {
            Boxed::Start => z.start,
            Boxed::End => z.end,
        }
    }

    fn set(self, z: &mut DynamicZoom, b: ZoomBox) {
        match self {
            Boxed::Start => z.start = b,
            Boxed::End => z.end = b,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    Move,
    Anchor,
    Corner,
    Stretch(Side),
    Turn,
    Crop(Side),
    ZoomMove(Boxed),
    ZoomSize(Boxed),
    Path(i64),
    PathHandle(i64, bool),
    PathAccel(i64, bool),
}

impl Hold {
    fn is_path(self) -> bool {
        matches!(
            self,
            Self::Path(_) | Self::PathHandle(..) | Self::PathAccel(..)
        )
    }
}

#[derive(Debug, Clone)]
struct Held {
    clip: ClipId,
    hold: Hold,
    from: Pos2,
    start: Picture,
    now: Picture,
    guides: (Option<f64>, Option<f64>),
}

#[derive(Debug, Clone)]
struct Wheeled {
    clip: ClipId,
    start: Picture,
    now: Picture,
    zoom: f64,
    turn: f64,
    steps: f64,
    last: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Overlay {
    Tool(PictureTool),
    Speed,
    Color,
    Reframe,
    Effects,
}

impl Overlay {
    pub(super) fn panel(self) -> Option<GuiPanel> {
        match self {
            Self::Tool(PictureTool::Transform) => Some(GuiPanel::Transform),
            Self::Tool(PictureTool::Crop) => Some(GuiPanel::Crop),
            Self::Tool(PictureTool::DynamicZoom) => Some(GuiPanel::DynamicZoom),
            Self::Tool(
                PictureTool::Composite
                | PictureTool::Composition
                | PictureTool::Stabilization
                | PictureTool::LensCorrection,
            ) => None,
            Self::Speed => Some(GuiPanel::SpeedTool),
            Self::Color => Some(GuiPanel::ColorTool),
            Self::Reframe => Some(GuiPanel::SmartReframe),
            Self::Effects => Some(GuiPanel::EffectsOverlay),
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Grab {
    pub(super) tool: Option<PictureTool>,
    pub(super) row: bool,
    pub(super) speed: bool,
    pub(super) color: bool,
    pub(super) reframe: bool,
    pub(super) effects: bool,
    put_away: Option<Overlay>,
    pub(super) effect: crate::viewer::effect_overlay::Grab,
    held: Option<Held>,
    wheel: Option<Wheeled>,
    landing: Option<(ClipId, Picture, Instant, Picture)>,
    sent: Vec<(ClipId, Picture)>,
    graded: Option<vidcut_project::model::Grade>,
    pub(super) path_menu: Option<(ClipId, i64)>,
    path_selected: Option<(ClipId, i64)>,
    path_landing: Option<(ClipId, Picture, Instant, Picture)>,
}

#[derive(Debug, Clone, Copy)]
struct PathHandle {
    frame: i64,
    out: bool,
    origin: Pos2,
    end: Pos2,
    accel: Option<Pos2>,
}

#[derive(Debug, Default)]
struct MotionPath {
    dots: Vec<Pos2>,
    points: Vec<(i64, Pos2)>,
    selected: Option<i64>,
    handles: Vec<PathHandle>,
}

impl Grab {
    pub(super) fn cancel_landing(&mut self) {
        self.landing = None;
    }

    pub(super) fn shown(&self) -> Option<Overlay> {
        match self.tool {
            Some(t) => Some(Overlay::Tool(t)),
            None if self.speed => Some(Overlay::Speed),
            None if self.color => Some(Overlay::Color),
            None if self.reframe => Some(Overlay::Reframe),
            None if self.effects => Some(Overlay::Effects),
            None => None,
        }
    }

    pub(super) fn hidden(&self) -> Option<Overlay> {
        self.put_away
    }

    pub(super) fn show(&mut self, o: Overlay) {
        let tool = match o {
            Overlay::Tool(t) => Some(t),
            Overlay::Speed | Overlay::Color | Overlay::Reframe | Overlay::Effects => None,
        };
        (self.tool, self.color) = (tool, o == Overlay::Color);
        self.speed = o == Overlay::Speed;
        (self.reframe, self.effects) = (o == Overlay::Reframe, o == Overlay::Effects);
        self.put_away = None;
    }

    fn hide(&mut self) {
        let Some(o) = self.shown() else {
            return;
        };
        (self.tool, self.color, self.reframe, self.effects) = (None, false, false, false);
        self.speed = false;
        self.put_away = Some(o);
    }

    pub(super) fn forget_hidden(&mut self, panel: GuiPanel) {
        if self.put_away.and_then(Overlay::panel) == Some(panel) {
            self.put_away = None;
        }
    }
}

pub(super) fn overlay_button(
    ui: &mut egui::Ui,
    label: &str,
    (lit, dim): (bool, bool),
    found: bool,
) -> egui::Response {
    ui.scope(|ui| {
        if dim {
            ui.multiply_opacity(DIMMED);
        }
        let b = egui::Button::selectable(lit || dim, label);
        ui.add_enabled(found || lit || dim, b)
    })
    .inner
}

fn slopes(back: &[f64; 8], [x, y]: [f64; 2]) -> [f64; 2] {
    let [u, v] = apply(back, [x, y]);
    let [a, b, _, c, d, _, g, h] = *back;
    let w = (g * x + h * y + 1.0).abs().max(1e-9);
    [
        (a - u * g).hypot(b - u * h) / w,
        (c - v * g).hypot(d - v * h) / w,
    ]
}

struct Shown {
    clip: ClipId,
    picture: Picture,
    place: Place,
    origin: Pos2,
    scale: Vec2,
}

impl Shown {
    fn at(&self, [x, y]: [f64; 2]) -> Pos2 {
        self.origin + vec2(x as f32 * self.scale.x, y as f32 * self.scale.y)
    }

    fn screen(&self, uv: [f64; 2]) -> Pos2 {
        self.at(self.place.level.forward(uv))
    }

    fn frame_at(&self, p: Pos2) -> [f64; 2] {
        [
            f64::from((p.x - self.origin.x) / self.scale.x),
            f64::from((p.y - self.origin.y) / self.scale.y),
        ]
    }

    fn corners(&self) -> [Pos2; 4] {
        self.corners_on(&self.place.level)
    }

    fn corners_on(&self, l: &Level) -> [Pos2; 4] {
        let [u0, v0, u1, v1] = l.shown;
        [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(|uv| self.on(l, uv))
    }

    fn side(&self, side: Side) -> Pos2 {
        let [u0, v0, u1, v1] = self.place.level.shown;
        let (um, vm) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
        self.screen(match side {
            Side::Left => [u0, vm],
            Side::Right => [u1, vm],
            Side::Top => [um, v0],
            Side::Bottom => [um, v1],
        })
    }

    fn pivot(&self) -> Pos2 {
        self.at(self.place.anchor)
    }

    fn anchor_to(&self, p0: &Picture, p: Pos2) -> [f64; 2] {
        let ([x, y], [ax, ay], [px, py]) = (self.frame_at(p), self.place.anchor, p0.pivot());
        let [_, _, fw, fh] = self.place.fit;
        let at = |v: f64| rounded(v.clamp(0.5 - Picture::REACH, 0.5 + Picture::REACH), 4);
        [
            at(px + (x - ax) / fw.max(1.0)),
            at(py + (y - ay) / fh.max(1.0)),
        ]
    }

    fn per_frame(&self) -> [f64; 2] {
        [
            self.place.size.0 / self.place.fit[2].max(1.0),
            self.place.size.1 / self.place.fit[3].max(1.0),
        ]
    }

    fn path_spot(&self, pos: [f64; 2], f: i64) -> Pos2 {
        let at = Picture {
            position: Some(pos),
            anchor: Some(self.picture.channel_at(PictureValue::Anchor, f as f64)),
            ..Picture::default()
        };
        self.at(anchored(&at, self.place.fit))
    }

    fn path(&self, selected: Option<i64>) -> MotionPath {
        let pic = &self.picture;
        let keys = pic.keys_of(PictureValue::Position);
        if keys.len() < 2 {
            return MotionPath::default();
        }
        let spot = |f: i64| self.path_spot(pic.place_at(f as f64), f);
        let first = keys.iter().map(|k| k.frame).min().unwrap_or(0);
        let last = keys.iter().map(|k| k.frame).max().unwrap_or(0);
        let points: Vec<(i64, Pos2)> = keys.iter().map(|k| (k.frame, spot(k.frame))).collect();
        let selected = selected.filter(|f| points.iter().any(|(kf, _)| kf == f));
        let mut handles = Vec::new();
        if let Some(frame) = selected
            && pic.smoothed(PictureValue::Position, frame)
        {
            let [px, py] = pic.place_at(frame as f64);
            let origin = self.path_spot([px, py], frame);
            for out in [false, true] {
                let Some(gap) = path_gap(&keys, frame, out) else {
                    continue;
                };
                let hx = axis_handle(&pic.position_keys, frame, out);
                let hy = axis_handle(&pic.position_y_keys, frame, out);
                if hx.is_none() && hy.is_none() {
                    continue;
                }
                let vx = hx.map_or(0.0, |h| h.value);
                let vy = hy.map_or(0.0, |h| h.value);
                let end = self.path_spot([px + vx, py + vy], frame);
                if end.distance(origin) <= 1.0 {
                    continue;
                }
                let frames = match (hx, hy) {
                    (Some(a), Some(b)) => (a.frames.abs() + b.frames.abs()) * 0.5,
                    (Some(a), None) => a.frames.abs(),
                    (None, Some(b)) => b.frames.abs(),
                    (None, None) => 0.0,
                };
                let norm = (frames / gap).clamp(0.0, 1.0);
                let frac = (ACCEL_MAX - norm * (ACCEL_MAX - ACCEL_MIN)) as f32;
                let accel = (end.distance(origin) >= 14.0).then(|| origin + (end - origin) * frac);
                handles.push(PathHandle {
                    frame,
                    out,
                    origin,
                    end,
                    accel,
                });
            }
        }
        MotionPath {
            dots: (first..=last).map(spot).collect(),
            points,
            selected,
            handles,
        }
    }

    fn zoom(&self) -> DynamicZoom {
        self.picture.dynamic_zoom.unwrap_or_default()
    }

    fn on(&self, l: &Level, uv: [f64; 2]) -> Pos2 {
        self.at(l.forward(uv))
    }

    fn back(&self, l: &Level, p: Pos2) -> [f64; 2] {
        apply(l.area(), self.frame_at(p))
    }

    fn end(&self, e: Boxed) -> &Level {
        match e {
            Boxed::Start => &self.place.ends[0],
            Boxed::End => &self.place.ends[1],
        }
    }

    fn end_corners(&self, e: Boxed) -> [Pos2; 4] {
        self.corners_on(self.end(e))
    }

    fn end_middle(&self, e: Boxed) -> Pos2 {
        let l = self.end(e);
        let [u0, v0, u1, v1] = l.shown;
        self.on(l, [(u0 + u1) / 2.0, (v0 + v1) / 2.0])
    }

    fn end_holds(&self, e: Boxed, p: Pos2) -> bool {
        let l = self.end(e);
        let [u, v] = self.back(l, p);
        let [u0, v0, u1, v1] = l.shown;
        u >= u0 && u <= u1 && v >= v0 && v <= v1
    }

    fn plain_span(&self) -> [f64; 2] {
        let l = &self.place.plain;
        let across = self.on(l, [1.0, 0.5]) - self.on(l, [0.0, 0.5]);
        let down = self.on(l, [0.5, 1.0]) - self.on(l, [0.5, 0.0]);
        [f64::from(across.length()), f64::from(down.length())]
    }

    fn flips(&self) -> [f64; 2] {
        let sign = |on: bool| if on { -1.0 } else { 1.0 };
        [
            sign(self.picture.flip_horizontal),
            sign(self.picture.flip_vertical),
        ]
    }

    fn turn_at(&self) -> Pos2 {
        let (top, bottom) = if self.picture.flip_vertical {
            (Side::Bottom, Side::Top)
        } else {
            (Side::Top, Side::Bottom)
        };
        let (a, b) = (self.side(top), self.side(bottom));
        a + (a - b).normalized() * LIFT
    }

    fn axis(&self, side: Side) -> Vec2 {
        let (a, b) = if side.across() {
            (self.screen([1.0, 0.5]), self.screen([0.0, 0.5]))
        } else {
            (self.screen([0.5, 1.0]), self.screen([0.5, 0.0]))
        };
        (a - b).normalized()
    }

    fn cropped(&self, side: Side) -> f64 {
        let k = &self.picture.crop;
        match side {
            Side::Left => k.left,
            Side::Right => k.right,
            Side::Top => k.top,
            Side::Bottom => k.bottom,
        }
    }

    fn inside(&self, p: Pos2, margin: f32) -> bool {
        let at = self.frame_at(p);
        let [u, v] = apply(self.place.level.area(), at);
        let [du, dv] = slopes(self.place.level.area(), at);
        let per = |d: f64| f64::from(margin / self.scale.x) * d;
        let (mu, mv) = (per(du), per(dv));
        let [u0, v0, u1, v1] = self.place.level.shown;
        u >= u0 - mu && u <= u1 + mu && v >= v0 - mv && v <= v1 + mv
    }

    fn grip(&self, p: Pos2, tool: PictureTool) -> Option<Hold> {
        let near = |q: Pos2| q.distance(p) <= GRAB * 1.6;
        match tool {
            PictureTool::Transform => {
                if self.corners().into_iter().any(near) {
                    Some(Hold::Corner)
                } else if near(self.turn_at()) {
                    Some(Hold::Turn)
                } else if let Some(s) = Side::ALL.into_iter().find(|s| near(self.side(*s))) {
                    Some(Hold::Stretch(s))
                } else if near(self.pivot()) {
                    Some(Hold::Anchor)
                } else if self.inside(p, GRAB) {
                    Some(Hold::Move)
                } else {
                    let reach = GRAB * 1.6 + TURN_BAND;
                    self.corners()
                        .into_iter()
                        .any(|q| q.distance(p) <= reach)
                        .then_some(Hold::Turn)
                }
            }
            PictureTool::Crop => Side::ALL
                .into_iter()
                .rev()
                .filter(|s| near(self.side(*s)))
                .max_by(|a, b| self.cropped(*a).total_cmp(&self.cropped(*b)))
                .map(Hold::Crop),
            PictureTool::DynamicZoom => {
                let z = self.zoom();
                let ends = [Boxed::Start, Boxed::End];
                if let Some(e) = ends
                    .into_iter()
                    .find(|e| self.end_corners(*e).into_iter().any(near))
                {
                    return Some(Hold::ZoomSize(e));
                }
                [Boxed::End, Boxed::Start]
                    .into_iter()
                    .filter(|e| self.end_holds(*e, p))
                    .max_by(|a, b| a.of(&z).size.total_cmp(&b.of(&z).size))
                    .map(Hold::ZoomMove)
            }
            PictureTool::Composite
            | PictureTool::Composition
            | PictureTool::Stabilization
            | PictureTool::LensCorrection => None,
        }
    }

    fn cursor(&self, hold: Hold, p: Pos2) -> CursorIcon {
        let along = |side: Side| {
            let n = self.axis(side);
            if n.x.abs() >= n.y.abs() {
                CursorIcon::ResizeHorizontal
            } else {
                CursorIcon::ResizeVertical
            }
        };
        let diagonal = |d: Vec2| {
            if d.x * d.y > 0.0 {
                CursorIcon::ResizeNwSe
            } else {
                CursorIcon::ResizeNeSw
            }
        };
        match hold {
            Hold::Move
            | Hold::Anchor
            | Hold::ZoomMove(_)
            | Hold::Path(_)
            | Hold::PathHandle(..)
            | Hold::PathAccel(..) => CursorIcon::Move,
            Hold::Turn => CursorIcon::PointingHand,
            Hold::Corner => diagonal(p - self.pivot()),
            Hold::ZoomSize(e) => diagonal(p - self.end_middle(e)),
            Hold::Stretch(s) | Hold::Crop(s) => along(s),
        }
    }
}

fn shape_of(
    p: &Project,
    sheet_id: &SheetId,
    c: Timed<&Clip>,
    shown: Picture,
    picture: Rect,
    at: i64,
) -> Shown {
    let place = bridge::ask().place(p, sheet_id, c, &shown, at);
    let (w, h) = place.size;
    Shown {
        clip: c.id,
        picture: shown,
        place,
        origin: picture.min,
        scale: vec2(picture.width() / w as f32, picture.height() / h as f32),
    }
}

pub(crate) fn ease_label(e: Ease) -> &'static str {
    match e {
        Ease::Linear => "Linear",
        Ease::EaseIn => "Ease In",
        Ease::EaseOut => "Ease Out",
        Ease::EaseInOut => "Ease In and Out",
    }
}

pub(crate) fn mode_label(m: CompositeMode) -> &'static str {
    use CompositeMode as M;
    match m {
        M::Normal => "Normal",
        M::Add => "Add",
        M::Subtract => "Subtract",
        M::Difference => "Difference",
        M::Multiply => "Multiply",
        M::Screen => "Screen",
        M::Overlay => "Overlay",
        M::Hardlight => "Hardlight",
        M::Softlight => "Softlight",
        M::Darken => "Darken",
        M::Lighten => "Lighten",
        M::ColorDodge => "Color Dodge",
        M::ColorBurn => "Color Burn",
        M::Exclusion => "Exclusion",
        M::Hue => "Hue",
        M::Saturation => "Saturation",
        M::Color => "Color",
        M::Luminosity => "Luminosity",
        M::Divide => "Divide",
        M::LinearDodge => "Linear Dodge",
        M::LinearBurn => "Linear Burn",
        M::LinearLight => "Linear Light",
        M::VividLight => "Vivid Light",
        M::PinLight => "Pin Light",
        M::HardMix => "Hard Mix",
        M::LighterColor => "Lighter Color",
        M::DarkerColor => "Darker Color",
        M::Foreground => "Foreground",
        M::Alpha => "Alpha",
        M::InvertedAlpha => "Inverted Alpha",
        M::Lum => "Lum",
        M::InvertedLum => "Inverted Lum",
    }
}

fn rounded(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (v * k).round() / k
}

fn angle_of(v: Vec2) -> f32 {
    (-v.y).atan2(v.x)
}

pub(super) fn zoom_text([zx, zy]: [f64; 2]) -> String {
    if zx == zy {
        format!("{:.0}%", zx * 100.0)
    } else {
        format!("{:.0}% × {:.0}%", zx * 100.0, zy * 100.0)
    }
}

fn turn_text(p: &Picture) -> String {
    let r = p.turn();
    if (r - r.round()).abs() < 0.05 {
        let whole = r.round() + 0.0;
        format!("{whole:.0}°")
    } else {
        format!("{r:.1}°")
    }
}

fn wrapped(r: f64) -> f64 {
    (r + 180.0).rem_euclid(360.0) - 180.0
}

fn stepped(r: f64, up: bool) -> f64 {
    let n = r / STEP;
    let n = if up {
        (n + 1e-6).floor() + 1.0
    } else {
        (n - 1e-6).ceil() - 1.0
    };
    wrapped(n * STEP)
}

pub(crate) fn target<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    selected: &[ClipId],
    at: i64,
) -> Option<Timed<&'a Clip>> {
    let shows = |ti: usize, c: Timed<&Clip>| {
        let t = p.tracks(sheet_id).at(ti);
        t.kind == TrackKind::Video
            && t.video_enabled
            && c.enabled
            && c.start <= at
            && at < c.end()
            && has_picture(&c)
    };
    selected.iter().find_map(|&id| {
        let (ti, ci) = p.find_clip(sheet_id, id)?;
        let c = p.tracks(sheet_id).at(ti).clips.at(ci);
        shows(ti, c).then_some(c)
    })
}

pub(super) fn topmost(p: &Project, sheet_id: &SheetId, at: i64) -> Option<ClipId> {
    topmost_by(p, sheet_id, at, has_picture)
}

pub(crate) fn topmost_by(
    p: &Project,
    sheet_id: &SheetId,
    at: i64,
    keep: fn(&Clip) -> bool,
) -> Option<ClipId> {
    p.tracks(sheet_id)
        .iter()
        .rev()
        .filter(|t| t.kind == TrackKind::Video && t.video_enabled)
        .filter_map(|t| t.clips.under(at))
        .find(|c| c.enabled && keep(c))
        .map(|c| c.id)
}

fn grade_has_follow(g: &vidcut_project::model::Grade) -> bool {
    g.every_node().any(|d| {
        d.windows
            .iter()
            .any(|w| w.follow.as_ref().is_some_and(|f| f.active()))
    })
}

impl Workspace {
    fn grab_wanted(&self, sheet_id: &SheetId) -> Option<(ClipId, Picture, Picture)> {
        let g = &self.viewer.picture_grab;
        if let Some(h) = &g.held {
            return Some((h.clip, h.now.clone(), h.start.clone()));
        }
        if let Some(w) = &g.wheel {
            return Some((w.clip, w.now.clone(), w.start.clone()));
        }
        let (clip, to, since, from) = g.landing.as_ref()?;
        let stored = self
            .project()?
            .clip(sheet_id, *clip)?
            .picture
            .clone()
            .unwrap_or_default();
        let landed = landing(to, since.elapsed(), from, &stored)?;
        Some((*clip, landed.clone(), from.clone()))
    }

    pub(crate) fn picture_wanted(&self, sheet_id: &SheetId) -> Vec<(ClipId, Picture)> {
        let frame = self.snap.timeline.position;
        let preview = |id: ClipId, baseline: &Picture, picture: &Picture| {
            let Some(p) = self.project() else {
                return (id, picture.clone());
            };
            let Some(c) = p.clip(sheet_id, id) else {
                return (id, picture.clone());
            };
            let stored = c.picture.clone().unwrap_or_default();
            let at = c.content_at(frame);
            (id, stored.preview(baseline, picture, at))
        };
        if let Some(graded) = self.graded_wanted() {
            return vec![graded];
        }
        if let Some(moved) = self.path_wanted(sheet_id) {
            return vec![self.with_group(sheet_id, moved)];
        }
        if let Some(moved) = self.effect_wanted(sheet_id) {
            return vec![self.with_group(sheet_id, moved)];
        }
        let wanted = match self.grab_wanted(sheet_id) {
            Some((id, picture, baseline)) => vec![preview(id, &baseline, &picture)],
            None => self
                .inspector_wanted(sheet_id)
                .into_iter()
                .map(|(id, picture)| {
                    let stored = self
                        .project()
                        .and_then(|p| p.clip(sheet_id, id))
                        .and_then(|c| c.picture.clone())
                        .unwrap_or_default();
                    preview(id, &stored, &picture)
                })
                .collect(),
        };
        wanted
            .into_iter()
            .map(|w| self.with_group(sheet_id, w))
            .collect()
    }

    fn path_wanted(&self, sheet_id: &SheetId) -> Option<(ClipId, Picture)> {
        let g = &self.viewer.picture_grab;
        if let Some(h) = g.held.as_ref().filter(|h| h.hold.is_path()) {
            return Some((h.clip, h.now.clone()));
        }
        let (clip, to, since, from) = g.path_landing.as_ref()?;
        let stored = self
            .project()?
            .clip(sheet_id, *clip)?
            .picture
            .clone()
            .unwrap_or_default();
        let landed = landing(to, since.elapsed(), from, &stored)?;
        Some((*clip, landed.clone()))
    }

    pub(crate) fn sync_picture_preview(&mut self, sheet_id: &SheetId) {
        if self.grab_wanted(sheet_id).is_none() {
            self.viewer.picture_grab.landing = None;
        }
        if self.path_wanted(sheet_id).is_none() {
            self.viewer.picture_grab.path_landing = None;
        }
        self.settle_effect_landing(sheet_id);
        self.settle_inspector(sheet_id);
        let mut shown = self.picture_wanted(sheet_id);
        if !shown.is_empty()
            && let Some(p) = self.project()
        {
            let at = self.snap.timeline.position;
            for (id, pic) in &mut shown {
                let needs = pic.grade.as_ref().is_some_and(grade_has_follow)
                    || pic.pre_clip_grade.as_ref().is_some_and(grade_has_follow);
                if !needs {
                    continue;
                }
                let Some(c) = p.clip(sheet_id, *id) else {
                    continue;
                };
                bridge::ask().settle_picture(p, sheet_id, c, pic, at);
            }
        }
        let g = &mut self.viewer.picture_grab;
        if shown != g.sent {
            self.live
                .preview(crate::bridge::Preview::Pictures(shown.clone()));
            g.sent = shown;
        }
        self.sync_grade_preview(sheet_id);
    }

    pub(crate) fn sync_grade_preview(&mut self, sheet_id: &SheetId) {
        let mut grade = self.timeline_grade_wanted();
        if let Some(gr) = grade.as_mut().filter(|gr| grade_has_follow(gr))
            && let Some(p) = self.project()
        {
            bridge::ask().settle_grade(p, sheet_id, gr, self.snap.timeline.position);
        }
        let g = &mut self.viewer.picture_grab;
        if grade != g.graded {
            self.live
                .preview(crate::bridge::Preview::Grade(grade.clone()));
            g.graded = grade;
        }
    }

    fn land_picture(&mut self, sheet_id: &SheetId, clip: ClipId, from: &Picture, to: &Picture) {
        if let Some(mut params) = changed(clip, from, to) {
            let keyed = self
                .project()
                .and_then(|p| p.clip(sheet_id, clip))
                .and_then(|c| c.picture.as_ref().filter(|pic| pic.is_keyed()).map(|_| ()));
            if keyed.is_some() {
                params["at"] = json!(self.snap.timeline.position);
            }
            self.send("picture.set", params);
            self.viewer.picture_grab.landing =
                Some((clip, to.clone(), Instant::now(), from.clone()));
        }
    }

    fn land_path(&mut self, held: &Held, frame: i64) {
        let Some(value) = held.now.key_value(PictureValue::Position, frame) else {
            return;
        };
        if held.now == held.start {
            return;
        }
        let params = json!({
            "clips": [held.clip], "param": PictureValue::Position.name(),
            "frames": [frame], "value": value,
        });
        self.send("keyframes.set", params);
        self.viewer.picture_grab.path_landing = Some((
            held.clip,
            held.now.clone(),
            Instant::now(),
            held.start.clone(),
        ));
    }

    fn land_path_handle(&mut self, held: &Held, frame: i64) {
        if held.now == held.start {
            return;
        }
        let mut commands = Vec::new();
        for (param, from_keys, to_keys) in [
            (
                PictureValue::PositionX.name(),
                &held.start.position_keys,
                &held.now.position_keys,
            ),
            (
                PictureValue::PositionY.name(),
                &held.start.position_y_keys,
                &held.now.position_y_keys,
            ),
        ] {
            let (Some(a), Some(b)) = (
                from_keys.iter().find(|k| k.frame == frame),
                to_keys.iter().find(|k| k.frame == frame),
            ) else {
                continue;
            };
            let mut params = json!({
                "clips": [held.clip], "param": param, "frames": [frame],
            });
            let mut changed = false;
            if a.in_handle != b.in_handle
                && let Some(h) = b.in_handle
            {
                params["in"] = json!(h);
                changed = true;
            }
            if a.out_handle != b.out_handle
                && let Some(h) = b.out_handle
            {
                params["out"] = json!(h);
                changed = true;
            }
            if changed {
                commands.push(json!({ "method": "keyframes.set", "params": params }));
            }
        }
        match commands.len() {
            0 => return,
            1 => {
                let one = commands.remove(0);
                self.send("keyframes.set", one["params"].clone());
            }
            _ => self.send("apply", json!({ "commands": commands })),
        }
        self.viewer.picture_grab.path_landing = Some((
            held.clip,
            held.now.clone(),
            Instant::now(),
            held.start.clone(),
        ));
    }

    pub(super) fn path_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) -> bool {
        let Some((clip, frame)) = self.viewer.picture_grab.path_menu else {
            return false;
        };
        let smoothed = (self.project())
            .and_then(|p| p.clip(sheet_id, clip)?.picture.clone())
            .is_some_and(|pic| pic.smoothed(PictureValue::Position, frame));
        let param = PictureValue::Position.name();
        let mut params = json!({ "clips": [clip], "param": param, "frames": [frame] });
        let mut method = None;
        if ui.radio(!smoothed, "Linear").clicked() {
            params["ease"] = json!("linear");
            method = Some("keyframes.set");
        }
        if ui.radio(smoothed, "Smooth").clicked() {
            params["smooth"] = json!(true);
            method = Some("keyframes.set");
            self.viewer.picture_grab.path_selected = Some((clip, frame));
        }
        if ui.button("Delete Keyframe").clicked() {
            method = Some("keyframes.remove");
            if self.viewer.picture_grab.path_selected == Some((clip, frame)) {
                self.viewer.picture_grab.path_selected = None;
            }
        }
        if let Some(method) = method {
            self.send(method, params);
            self.viewer.picture_grab.path_menu = None;
            ui.close();
        }
        true
    }

    pub(crate) fn end_picture_wheel(&mut self, sheet_id: &SheetId) {
        if let Some(w) = self.viewer.picture_grab.wheel.take() {
            self.land_picture(sheet_id, w.clip, &w.start, &w.now);
        }
    }

    pub(crate) fn settle_picture_wheel(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(last) = self.viewer.picture_grab.wheel.as_ref().map(|w| w.last) else {
            return;
        };
        let quiet = last.elapsed();
        if quiet < STILL {
            ctx.request_repaint_after(STILL - quiet);
        } else {
            self.end_picture_wheel(sheet_id);
            self.sync_picture_preview(sheet_id);
        }
    }

    fn picture_wheel(&mut self, sheet_id: &SheetId, ui: &egui::Ui, s: &Shown, mods: (bool, bool)) {
        let (shift, alt) = mods;
        let (zoom, scroll) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta));
        let notch = ui
            .ctx()
            .options(|o| o.input_options.line_scroll_speed)
            .max(1.0);
        let notches = f64::from(if shift { scroll.x + scroll.y } else { scroll.y } / notch);
        ui.ctx().input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
        let k = f64::from(zoom) * if alt { 1.0 } else { NOTCH_ZOOM.powf(notches) };
        let turn = if alt { notches } else { 0.0 };
        if k == 1.0 && turn == 0.0 {
            return;
        }
        let at = self.snap.player(crate::bridge::PlayerId::Timeline).position;
        let frame = self
            .project_shared()
            .and_then(|p| p.clip(sheet_id, s.clip).map(|c| c.content_at(at)));
        let adopted = frame
            .map(|f| s.picture.adopt(f as f64))
            .unwrap_or_else(|| s.picture.clone());
        let turn0 = adopted.turn();
        let w = self
            .viewer
            .picture_grab
            .wheel
            .get_or_insert_with(|| Wheeled {
                clip: s.clip,
                now: adopted.clone(),
                start: adopted,
                zoom: 1.0,
                turn: turn0,
                steps: 0.0,
                last: Instant::now(),
            });
        w.last = Instant::now();
        if k != 1.0 {
            let [zx, zy] = w.start.scale();
            if zx.min(zy) > 0.0 {
                w.zoom = (w.zoom * k).clamp(ZOOM.0 / zx.min(zy), ZOOM.1 / zx.max(zy));
                w.now.zoom = Some([rounded(zx * w.zoom, 4), rounded(zy * w.zoom, 4)]);
            }
        }
        if turn != 0.0 {
            if shift {
                w.steps += turn;
                while w.steps >= 0.5 {
                    w.turn = stepped(w.turn, true);
                    w.steps -= 1.0;
                }
                while w.steps <= -0.5 {
                    w.turn = stepped(w.turn, false);
                    w.steps += 1.0;
                }
            } else {
                w.steps = 0.0;
                w.turn = wrapped(w.turn + turn);
            }
            w.now.rotation = Some(rounded(w.turn, 2));
        }
    }

    pub(crate) fn picture_tool(&mut self, sheet_id: &SheetId, tool: PictureTool) {
        if self.viewer.picture_grab.tool == Some(tool) {
            self.viewer.picture_grab.tool = None;
        } else {
            self.show_picture_tool(sheet_id, tool);
        }
    }

    pub(crate) fn show_picture_tool(&mut self, sheet_id: &SheetId, tool: PictureTool) {
        self.viewer.picture_grab.show(Overlay::Tool(tool));
        self.select_shown(sheet_id);
    }

    pub(crate) fn show_speed_tool(&mut self, sheet_id: &SheetId) {
        self.viewer.picture_grab.show(Overlay::Speed);
        self.select_shown(sheet_id);
    }

    pub(crate) fn show_color_tool(&mut self, sheet_id: &SheetId) {
        self.viewer.picture_grab.show(Overlay::Color);
        self.select_shown(sheet_id);
    }

    fn show_overlay(&mut self, sheet_id: &SheetId, o: Overlay) {
        match o {
            Overlay::Tool(t) => self.show_picture_tool(sheet_id, t),
            Overlay::Speed => self.show_speed_tool(sheet_id),
            Overlay::Color => self.show_color_tool(sheet_id),
            Overlay::Reframe => self.show_reframe_tool(sheet_id),
            Overlay::Effects => self.viewer.show_effects_overlay(),
        }
    }

    pub(crate) fn viewer_overlay(&mut self, sheet_id: &SheetId, on: Option<bool>) {
        let g = &self.viewer.picture_grab;
        match (g.shown(), g.hidden(), on) {
            (Some(_), _, None | Some(false)) => {
                self.end_picture_wheel(sheet_id);
                self.viewer.picture_grab.hide();
            }
            (None, Some(o), None | Some(true)) => self.show_overlay(sheet_id, o),
            _ => {}
        }
    }

    pub(crate) fn viewer_overlay_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let g = &self.viewer.picture_grab;
        let mode = g.shown().or(g.hidden());
        let key = self.snap.bindings.first(Action::ViewerOverlay);
        let toggle = egui::Button::new("Toggle On/Off").shortcut_text(key.unwrap_or_default());
        if ui.add_enabled(mode.is_some(), toggle).clicked() {
            self.viewer_overlay(sheet_id, None);
            ui.close();
        }
        ui.separator();
        let found = self.tools_clip().is_some();
        for (label, o) in [
            ("Transform", Overlay::Tool(PictureTool::Transform)),
            ("Crop", Overlay::Tool(PictureTool::Crop)),
            ("Dynamic Zoom", Overlay::Tool(PictureTool::DynamicZoom)),
            ("Effects Overlay", Overlay::Effects),
            (crate::viewer::reframe::NAME, Overlay::Reframe),
        ] {
            let on = mode == Some(o);
            if ui
                .add_enabled(found || on, egui::Button::selectable(on, label))
                .clicked()
            {
                self.show_overlay(sheet_id, o);
                ui.close();
            }
        }
    }

    pub(super) fn select_shown(&mut self, sheet_id: &SheetId) {
        let at = self.snap.player(crate::bridge::PlayerId::Timeline).position;
        let Some(p) = self.project_shared() else {
            return;
        };
        if target(&p, sheet_id, &self.snap.selection.clips, at).is_none()
            && let Some(id) = topmost(&p, sheet_id, at)
        {
            self.send("selection.set", json!({ "clips": [id] }));
        }
    }

    fn tools_clip(&self) -> Option<(ClipId, Picture)> {
        let p = self.project_shared()?;
        let at = self.snap.player(crate::bridge::PlayerId::Timeline).position;
        let c = match target(&p, &p.open_sheet(), &self.snap.selection.clips, at) {
            Some(c) => c,
            None => p.clip(&p.open_sheet(), topmost(&p, &p.open_sheet(), at)?)?,
        };
        Some((c.id, c.picture.as_deref().cloned().unwrap_or_default()))
    }

    pub(super) fn picture_tools_row(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let tool = self.viewer.picture_grab.tool;
        let clip = self.tools_clip();
        let found = clip.is_some();
        let hidden = self.viewer.picture_grab.hidden();
        for (label, t) in [
            ("Transform", PictureTool::Transform),
            ("Crop", PictureTool::Crop),
            ("Dynamic Zoom", PictureTool::DynamicZoom),
        ] {
            let lit = tool == Some(t);
            let dim = hidden == Some(Overlay::Tool(t));
            if overlay_button(ui, label, (lit, dim), found).clicked() {
                self.picture_tool(sheet_id, t);
            }
        }
        let g = &self.viewer.picture_grab;
        let lit = g.speed && g.tool.is_none();
        if overlay_button(ui, "Speed", (lit, hidden == Some(Overlay::Speed)), found).clicked() {
            match lit {
                true => self.viewer.picture_grab.speed = false,
                false => self.show_speed_tool(sheet_id),
            }
        }
        let graded = self.graded(clip.as_ref());
        let kept = clip.as_ref().and_then(|(id, p)| {
            let frame = self.grade_frame(sheet_id, &GradeOf::Clip(*id, 1)) as f64;
            let node = p.grade.as_ref()?.node(1)?;
            node.corrector_at(frame)?.auto_color.clone()
        });
        self.color_tool_button(sheet_id, ui, graded.is_some(), kept.as_ref());
        self.viewer.effects_overlay_button(ui, graded.is_some());
        self.reframe_tool_button(sheet_id, ui, clip.as_ref().map(|(id, _)| *id));
        let Some(tool) = self.viewer.picture_grab.tool else {
            self.inspector.leave_transform_tools();
            if self.viewer.picture_grab.speed {
                ui.separator();
                self.speed_tools(sheet_id, ui, clip.as_ref().map(|(id, _)| *id));
            } else if self.viewer.picture_grab.color {
                ui.separator();
                self.color_tools(sheet_id, ui, graded, kept);
            }
            return;
        };
        if tool != PictureTool::Transform {
            self.inspector.leave_transform_tools();
        }
        ui.separator();
        let pic = clip.as_ref().map(|(_, p)| p.clone()).unwrap_or_default();
        let switch = match tool {
            PictureTool::Transform => Some(("transform_off", pic.transform_off)),
            PictureTool::Crop => Some(("crop_off", pic.crop_off)),
            PictureTool::LensCorrection => Some(("lens_correction_off", pic.lens_correction_off)),
            PictureTool::DynamicZoom
            | PictureTool::Composite
            | PictureTool::Composition
            | PictureTool::Stabilization => None,
        };
        if let Some((key, off)) = switch {
            let mut on = !off;
            if ui
                .add_enabled(found, egui::Checkbox::without_text(&mut on))
                .clicked()
                && let Some((id, _)) = &clip
            {
                let mut params = json!({ "clips": id });
                params[key] = json!(!on);
                self.end_picture_wheel(sheet_id);
                self.send("picture.set", params);
            }
        }
        if tool == PictureTool::Transform {
            self.transform_tools(sheet_id, ui, clip.as_ref().map(|(id, _)| *id));
            use egui_phosphor::regular::{FLIP_HORIZONTAL, FLIP_VERTICAL};
            for (icon, label, key, on) in [
                (
                    FLIP_HORIZONTAL,
                    "Flip Horizontal",
                    "flip_horizontal",
                    pic.flip_horizontal,
                ),
                (
                    FLIP_VERTICAL,
                    "Flip Vertical",
                    "flip_vertical",
                    pic.flip_vertical,
                ),
            ] {
                let b = egui::Button::selectable(on, format!("{icon} {label}"));
                if ui.add_enabled(found, b).clicked()
                    && let Some((id, _)) = &clip
                {
                    let mut params = json!({ "clips": id });
                    params[key] = json!(!on);
                    self.end_picture_wheel(sheet_id);
                    self.send("picture.set", params);
                }
            }
        }
        if tool == PictureTool::DynamicZoom {
            self.zoom_tools(sheet_id, ui, clip.as_ref().map(|(id, _)| *id), &pic);
        }
        if ui.add_enabled(found, egui::Button::new("Reset")).clicked()
            && let Some((id, _)) = &clip
        {
            self.end_picture_wheel(sheet_id);
            self.viewer.picture_grab.landing = None;
            self.send("picture.clear", json!({ "clips": [id], "tool": tool }));
        }
    }

    fn graded(&self, clip: Option<&(ClipId, Picture)>) -> Option<ClipId> {
        let &(id, _) = clip?;
        let p = self.project_shared()?;
        takes_effects(p.clip(&p.open_sheet(), id)?.clip).then_some(id)
    }

    fn color_tool_button(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        graded: bool,
        kept: Option<&AutoColor>,
    ) {
        let g = &self.viewer.picture_grab;
        let lit = g.color && g.tool.is_none();
        let dim = g.hidden() == Some(Overlay::Color);
        let r = overlay_button(ui, "Color", (lit, dim), graded);
        if let Some(a) = kept {
            let at = r.rect.right_top() + vec2(-2.0 * TOOL_DOT, 2.0 * TOOL_DOT);
            let dot = match a.on {
                true => TOOL_DOT_ON,
                false => Color32::WHITE,
            };
            ui.painter().circle_filled(at, TOOL_DOT, dot);
        }
        if r.clicked() {
            match lit {
                true => self.viewer.picture_grab.color = false,
                false => self.show_color_tool(sheet_id),
            }
        }
    }

    fn color_tools(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        clip: Option<ClipId>,
        kept: Option<AutoColor>,
    ) {
        let on = kept.as_ref().is_none_or(|a| a.on);
        let mut switch = on;
        let used = kept.is_some();
        let shown = ui.add_enabled(used, egui::Checkbox::without_text(&mut switch));
        let mut sent = None;
        if shown.clicked() {
            sent = Some(("grade.set", json!({ "node": 1, "auto_color_on": switch })));
        }
        let run = egui::Button::new("Auto Color");
        if ui.add_enabled(clip.is_some() && on, run).clicked() {
            sent = Some(("grade.auto_color", json!({ "node": 1, "tool": true })));
        }
        let reset = egui::Button::new("Reset");
        if ui.add_enabled(used && on, reset).clicked() {
            sent = Some(("grade.clear", json!({ "node": 1, "auto_color": true })));
        }
        if let (Some((method, mut params)), Some(id)) = (sent, clip) {
            let key = match method {
                "grade.auto_color" => "clip",
                _ => "clips",
            };
            params[key] = json!(id);
            self.end_picture_wheel(sheet_id);
            self.send(method, params);
        }
    }

    fn zoom_tools(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        clip: Option<ClipId>,
        pic: &Picture,
    ) {
        let z = pic.dynamic_zoom.unwrap_or_default();
        let mut wanted = None;
        if ui
            .add_enabled(clip.is_some(), egui::Button::new("Swap"))
            .clicked()
        {
            wanted = Some(z.swapped());
        }
        ui.add_enabled_ui(clip.is_some(), |ui| {
            egui::ComboBox::from_id_salt("dynamic-zoom-ease")
                .selected_text(ease_label(z.ease))
                .show_ui(ui, |ui| {
                    for e in Ease::ALL {
                        if ui.selectable_label(e == z.ease, ease_label(e)).clicked() {
                            wanted = Some(DynamicZoom { ease: e, ..z });
                        }
                    }
                });
        });
        if let (Some(id), Some(z)) = (clip, wanted)
            && pic.dynamic_zoom != Some(z)
        {
            self.end_picture_wheel(sheet_id);
            self.viewer.picture_grab.landing = None;
            self.send(
                "picture.set",
                json!({ "clips": id, "dynamic_zoom": zoom_shown(&z) }),
            );
        }
    }

    pub(crate) fn window_framing(
        &self,
        sheet_id: &SheetId,
        of: &GradeOf,
        picture: Rect,
    ) -> Option<Framing> {
        let p = self.project_shared()?;
        let (w, h) = (f64::from(p.width()), f64::from(p.height()));
        let clip = match of.clip() {
            None => None,
            Some(id) => Some(p.clip(sheet_id, id)?),
        };
        let windows = bridge::ask().grade_windows(&p, sheet_id, clip, self.snap.timeline.position);
        Some(Framing {
            windows,
            frame: [w, h],
            origin: picture.min,
            scale: vec2(picture.width() / w as f32, picture.height() / h as f32),
            track: vidcut_project::stabilize::SAME,
            back: vidcut_project::stabilize::SAME,
        })
    }

    fn picture_shape(&self, sheet_id: &SheetId, picture: Rect) -> Option<Shown> {
        let p = self.project_shared()?;
        let at = self.snap.player(crate::bridge::PlayerId::Timeline).position;
        let c = target(&p, sheet_id, &self.snap.selection.clips, at)?;
        self.viewer.picture_grab.tool?;
        let shown = match self
            .picture_wanted(sheet_id)
            .into_iter()
            .find(|(id, _)| *id == c.id)
        {
            Some((_, x)) => x,
            None => c.picture.as_deref().cloned().unwrap_or_default(),
        };
        Some(shape_of(&p, sheet_id, c, shown, picture, at))
    }

    fn picture_moved(
        held: &Held,
        s: &Shown,
        to: Pos2,
        picture: Rect,
        mods: (bool, bool, bool),
    ) -> Held {
        let (shift, alt, ctrl) = mods;
        let mut next = held.clone();
        let p0 = &held.start;
        let pivot = s.pivot();
        match held.hold {
            Hold::Move => {
                let mut d = to - held.from;
                let across = d.x.abs() >= d.y.abs();
                let (x_free, y_free) = (!shift || across, !shift || !across);
                if !x_free {
                    d.x = 0.0;
                }
                if !y_free {
                    d.y = 0.0;
                }
                let [x0, y0] = p0.place();
                let [kx, ky] = s.per_frame();
                let (t0, u0) = ((x0 - 0.5) / kx, (y0 - 0.5) / ky);
                let m = s.screen(s.place.middle);
                let (ex, ey) = (
                    f64::from((m.x - picture.min.x) / picture.width()) - t0,
                    f64::from((m.y - picture.min.y) / picture.height()) - u0,
                );
                let mut x = t0 + f64::from(d.x / picture.width());
                let mut y = u0 + f64::from(d.y / picture.height());
                let mut guides = (None, None);
                if !alt {
                    let near = |v: f64, span: f32| {
                        LINES
                            .into_iter()
                            .find(|l| ((v - l).abs() as f32) * span <= SNAP)
                    };
                    if let Some(l) = near(x + ex, picture.width()).filter(|_| x_free) {
                        x = l - ex;
                        guides.0 = Some(l);
                    }
                    if let Some(l) = near(y + ey, picture.height()).filter(|_| y_free) {
                        y = l - ey;
                        guides.1 = Some(l);
                    }
                }
                let at = |v: f64| rounded(v.clamp(0.5 - Picture::REACH, 0.5 + Picture::REACH), 4);
                next.now.position = Some([at(0.5 + x * kx), at(0.5 + y * ky)]);
                next.guides = guides;
            }
            Hold::Path(frame) => {
                if let Some([x0, y0]) = p0.key_value(PictureValue::Position, frame) {
                    let d = to - held.from;
                    let [kx, ky] = s.per_frame();
                    let at =
                        |v: f64| rounded(v.clamp(0.5 - Picture::REACH, 0.5 + Picture::REACH), 4);
                    let x = at(x0 + f64::from(d.x / picture.width()) * kx);
                    let y = at(y0 + f64::from(d.y / picture.height()) * ky);
                    next.now = p0.clone();
                    next.now.put_channel(PictureValue::Position, frame, [x, y]);
                }
            }
            Hold::PathHandle(frame, out) => {
                let d = to - held.from;
                let [kx, ky] = s.per_frame();
                let dvx = f64::from(d.x / picture.width()) * kx;
                let dvy = f64::from(d.y / picture.height()) * ky;
                next.now = p0.clone();
                let hx0 = axis_handle(&p0.position_keys, frame, out);
                let hy0 = axis_handle(&p0.position_y_keys, frame, out);
                if hx0.is_some() || hy0.is_some() {
                    let nx = rounded(hx0.map_or(0.0, |h| h.value) + dvx, 4);
                    let ny = rounded(hy0.map_or(0.0, |h| h.value) + dvy, 4);
                    let fallback_frames = hx0.or(hy0).map_or(0.0, |h| h.frames);
                    if let Some(h) = hx0 {
                        set_axis_handle(
                            &mut next.now.position_keys,
                            frame,
                            out,
                            Handle {
                                frames: h.frames,
                                value: nx,
                            },
                        );
                    } else if next.now.position_keys.iter().any(|k| k.frame == frame) {
                        set_axis_handle(
                            &mut next.now.position_keys,
                            frame,
                            out,
                            Handle {
                                frames: fallback_frames,
                                value: nx,
                            },
                        );
                    }
                    if let Some(h) = hy0 {
                        set_axis_handle(
                            &mut next.now.position_y_keys,
                            frame,
                            out,
                            Handle {
                                frames: h.frames,
                                value: ny,
                            },
                        );
                    } else if next.now.position_y_keys.iter().any(|k| k.frame == frame) {
                        set_axis_handle(
                            &mut next.now.position_y_keys,
                            frame,
                            out,
                            Handle {
                                frames: fallback_frames,
                                value: ny,
                            },
                        );
                    }
                    if !ctrl {
                        let ox_h = axis_handle(&p0.position_keys, frame, !out);
                        let oy_h = axis_handle(&p0.position_y_keys, frame, !out);
                        let len_new = nx.hypot(ny);
                        if (ox_h.is_some() || oy_h.is_some()) && len_new > 1e-6 {
                            let ox0 = ox_h.map_or(0.0, |h| h.value);
                            let oy0 = oy_h.map_or(0.0, |h| h.value);
                            let len_opp = ox0.hypot(oy0);
                            let scale = if len_opp > 1e-6 {
                                len_opp / len_new
                            } else {
                                1.0
                            };
                            let (ox, oy) = (rounded(-nx * scale, 4), rounded(-ny * scale, 4));
                            let opp_frames = ox_h.or(oy_h).map_or(0.0, |h| h.frames);
                            if let Some(h) = ox_h {
                                set_axis_handle(
                                    &mut next.now.position_keys,
                                    frame,
                                    !out,
                                    Handle {
                                        frames: h.frames,
                                        value: ox,
                                    },
                                );
                            } else if next.now.position_keys.iter().any(|k| k.frame == frame) {
                                set_axis_handle(
                                    &mut next.now.position_keys,
                                    frame,
                                    !out,
                                    Handle {
                                        frames: opp_frames,
                                        value: ox,
                                    },
                                );
                            }
                            if let Some(h) = oy_h {
                                set_axis_handle(
                                    &mut next.now.position_y_keys,
                                    frame,
                                    !out,
                                    Handle {
                                        frames: h.frames,
                                        value: oy,
                                    },
                                );
                            } else if next.now.position_y_keys.iter().any(|k| k.frame == frame) {
                                set_axis_handle(
                                    &mut next.now.position_y_keys,
                                    frame,
                                    !out,
                                    Handle {
                                        frames: opp_frames,
                                        value: oy,
                                    },
                                );
                            }
                        }
                    }
                }
            }
            Hold::PathAccel(frame, out) => {
                next.now = p0.clone();
                let keys = p0.keys_of(PictureValue::Position);
                let hx0 = axis_handle(&p0.position_keys, frame, out);
                let hy0 = axis_handle(&p0.position_y_keys, frame, out);
                if let Some(gap) = path_gap(&keys, frame, out)
                    && (hx0.is_some() || hy0.is_some())
                {
                    let [px, py] = p0.place_at(frame as f64);
                    let origin = s.path_spot([px, py], frame);
                    let end = s.path_spot(
                        [
                            px + hx0.map_or(0.0, |h| h.value),
                            py + hy0.map_or(0.0, |h| h.value),
                        ],
                        frame,
                    );
                    let stem = end - origin;
                    let len_sq = stem.length_sq();
                    if len_sq > 1.0 {
                        let proj =
                            f64::from((to - origin).dot(stem) / len_sq).clamp(ACCEL_MIN, ACCEL_MAX);
                        let norm = ((ACCEL_MAX - proj) / (ACCEL_MAX - ACCEL_MIN)).clamp(0.0, 1.0);
                        let mag = rounded(norm * gap, 2);
                        let signed = if out { mag } else { -mag };
                        if let Some(h) = hx0 {
                            set_axis_handle(
                                &mut next.now.position_keys,
                                frame,
                                out,
                                Handle {
                                    frames: signed,
                                    value: h.value,
                                },
                            );
                        }
                        if let Some(h) = hy0 {
                            set_axis_handle(
                                &mut next.now.position_y_keys,
                                frame,
                                out,
                                Handle {
                                    frames: signed,
                                    value: h.value,
                                },
                            );
                        }
                    }
                }
            }
            Hold::Anchor => {
                let d = to - held.from;
                let d = match (shift, d.x.abs() >= d.y.abs()) {
                    (false, _) => d,
                    (true, true) => vec2(d.x, 0.0),
                    (true, false) => vec2(0.0, d.y),
                };
                next.now.anchor = Some(s.anchor_to(p0, pivot + d));
            }
            Hold::Corner if shift => {
                let held_at = (held.from - pivot, to - pivot);
                let at = |z: f64, k: f64| rounded((z * k.max(ZOOM.0)).clamp(ZOOM.0, ZOOM.1), 4);
                let z = [Side::Left, Side::Top]
                    .into_iter()
                    .fold(p0.scale(), |z, side| {
                        side.stretched(s.axis(side), held_at, z, at).unwrap_or(z)
                    });
                next.now.zoom = Some(z);
            }
            Hold::Corner => {
                let near = s.corners().map(|c| c.distance(held.from));
                let i = (0..4)
                    .min_by(|a, b| near[*a].total_cmp(&near[*b]))
                    .unwrap_or(0);
                let one = s.corners_on(&s.place.unzoomed);
                let [zx, zy] = p0.scale();
                let most = zx.max(zy);
                let ratio = if most > 0.0 {
                    [zx / most, zy / most]
                } else {
                    [1.0, 1.0]
                };
                let pixels = |v: Vec2, axis: Vec2| f64::from(v.dot(axis).abs() / s.scale.x);
                let size = [one[1] - one[0], one[3] - one[0]]
                    .into_iter()
                    .zip(ratio)
                    .filter_map(|(axis, r)| {
                        let axis = axis.normalized();
                        let reach = pixels(one[i] - pivot, axis) * r;
                        (reach > 1e-3).then(|| pixels(to - pivot, axis).round() / reach)
                    })
                    .reduce(f64::min);
                if let Some(size) = size {
                    let size = size.min(ZOOM.1);
                    next.now.zoom = Some(ratio.map(|r| rounded(r * size, 4)));
                }
            }
            Hold::Stretch(side) => {
                let held_at = (held.from - pivot, to - pivot);
                let at = |z: f64, k: f64| rounded((z * k.max(ZOOM.0)).clamp(ZOOM.0, ZOOM.1), 4);
                let axis = s.axis(side);
                let z = match shift {
                    true => Side::factor(axis, held_at).map(|k| p0.scale().map(|z| at(z, k))),
                    false => side.stretched(axis, held_at, p0.scale(), at),
                };
                if let Some(z) = z {
                    next.now.zoom = Some(z);
                }
            }
            Hold::Turn if alt => {
                next.now.rotation = p0.rotation;
                next.now.anchor = Some(s.anchor_to(p0, to));
            }
            Hold::Turn => {
                let turned =
                    f64::from(angle_of(to - pivot) - angle_of(held.from - pivot)).to_degrees();
                next.now.anchor = p0.anchor;
                next.now.rotation = Some(rounded(wrapped(p0.turn() + turned), 2));
            }
            Hold::Crop(side) => {
                let at = s.frame_at(to);
                let [u, v] = apply(s.place.level.area(), at);
                let [cx, cy, cw, ch] = s.place.within;
                let (u, v) = ((u - cx) / cw, (v - cy) / ch);
                let k = &mut next.now.crop;
                let side_of = |v: f64| rounded(v.clamp(0.0, 1.0), 4);
                match side {
                    Side::Left => k.left = side_of(u),
                    Side::Right => k.right = side_of(1.0 - u),
                    Side::Top => k.top = side_of(v),
                    Side::Bottom => k.bottom = side_of(1.0 - v),
                }
            }
            Hold::ZoomMove(e) => {
                let mut z = p0.dynamic_zoom.unwrap_or_default();
                let b = e.of(&z);
                let ([u0, v0], [u1, v1]) = (
                    s.back(&s.place.plain, held.from),
                    s.back(&s.place.plain, to),
                );
                let [sx, sy] = s.flips();
                let (mut dx, mut dy) = (-sx * (u1 - u0) * b.size, -sy * (v1 - v0) * b.size);
                if shift {
                    let [across, down] = s.plain_span();
                    if (dx * across).abs() >= (dy * down).abs() {
                        dy = 0.0;
                    } else {
                        dx = 0.0;
                    }
                }
                let at = |v: f64| rounded(v.clamp(-DynamicZoom::REACH, DynamicZoom::REACH), 4);
                let center = [at(b.center[0] + dx), at(b.center[1] + dy)];
                e.set(&mut z, ZoomBox { center, ..b });
                next.now.dynamic_zoom = Some(z);
            }
            Hold::ZoomSize(e) => {
                let mut z = p0.dynamic_zoom.unwrap_or_default();
                let b = e.of(&z);
                let middle = s.end_middle(e);
                let (d0, d1) = (held.from.distance(middle), to.distance(middle));
                if d0 > 1.0 {
                    let size = (b.size * f64::from(d0 / d1.max(0.01)))
                        .clamp(DynamicZoom::SIZE.0, DynamicZoom::SIZE.1);
                    let keep = |c: f64| rounded(0.5 - (0.5 - c) / b.size * size, 4);
                    e.set(
                        &mut z,
                        ZoomBox {
                            center: [keep(b.center[0]), keep(b.center[1])],
                            size: rounded(size, 4),
                        },
                    );
                    next.now.dynamic_zoom = Some(z);
                }
            }
        }
        next
    }

    pub(super) fn picture_controls(
        &mut self,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: Rect,
    ) -> bool {
        let tool = self.viewer.picture_grab.tool;
        let shape = tool.and_then(|_| self.picture_shape(sheet_id, picture));
        let (Some(tool), Some(s)) = (tool, shape) else {
            self.viewer.picture_grab.held = None;
            self.end_picture_wheel(sheet_id);
            self.sync_picture_preview(sheet_id);
            return false;
        };
        let elsewhere = |w: &Wheeled| w.clip != s.clip;
        if tool != PictureTool::Transform
            || resp.drag_started()
            || self
                .viewer
                .picture_grab
                .wheel
                .as_ref()
                .is_some_and(elsewhere)
        {
            self.end_picture_wheel(sheet_id);
        }
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let mods = ui.input(|i| {
            (
                i.modifiers.shift,
                i.modifiers.alt,
                i.modifiers.command || i.modifiers.ctrl,
            )
        });
        let held = self.viewer.picture_grab.held.clone();
        if tool != PictureTool::Transform
            || self
                .viewer
                .picture_grab
                .path_selected
                .as_ref()
                .is_some_and(|(clip, _)| *clip != s.clip)
        {
            self.viewer.picture_grab.path_selected = None;
        }
        let selected_frame = self
            .viewer
            .picture_grab
            .path_selected
            .as_ref()
            .filter(|(clip, _)| *clip == s.clip)
            .map(|(_, f)| *f);
        let path = match tool {
            PictureTool::Transform => s.path(selected_frame),
            _ => MotionPath::default(),
        };
        let on_point = |p: Pos2| {
            path.points
                .iter()
                .find(|(_, q)| q.distance(p) <= GRAB * 1.6)
                .map(|(f, _)| *f)
        };
        let grip = |p: Pos2| pick_path_grip(&path, p).or_else(|| s.grip(p, tool));
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            if let Some(f) = on_point(p) {
                self.viewer.picture_grab.path_selected = Some((s.clip, f));
            } else if pick_path_grip(&path, p).is_none() {
                self.viewer.picture_grab.path_selected = None;
            }
        }
        if resp.secondary_clicked() {
            self.viewer.picture_grab.path_menu = pointer.and_then(on_point).map(|f| (s.clip, f));
        }
        let hover = pointer
            .filter(|_| resp.hovered())
            .and_then(|p| grip(p).map(|h| (h, p)));
        let cursor = match &held {
            Some(h) => pointer.map(|p| s.cursor(h.hold, p)),
            None => hover.map(|(h, p)| s.cursor(h, p)),
        };
        if let Some(c) = cursor {
            ui.ctx().set_cursor_icon(c);
        }
        if resp.drag_started()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
            && let Some(hold) = grip(press)
        {
            if let Hold::Path(f) = hold {
                self.viewer.picture_grab.path_selected = Some((s.clip, f));
            }
            let at = self.snap.player(crate::bridge::PlayerId::Timeline).position;
            let frame = self
                .project_shared()
                .and_then(|p| p.clip(sheet_id, s.clip).map(|c| c.content_at(at)));
            let start = frame
                .filter(|_| !hold.is_path())
                .map(|f| s.picture.adopt(f as f64))
                .unwrap_or_else(|| s.picture.clone());
            self.viewer.picture_grab.held = Some(Held {
                clip: s.clip,
                hold,
                from: press,
                now: start.clone(),
                start,
                guides: (None, None),
            });
        }
        let at = self.snap.player(crate::bridge::PlayerId::Timeline).position;
        if let (Some(held), Some(to), Some(p)) = (
            self.viewer.picture_grab.held.clone(),
            pointer,
            self.project_shared(),
        ) && resp.dragged()
            && let Some(s0) = p
                .clip(sheet_id, held.clip)
                .map(|c| shape_of(&p, sheet_id, c, held.start.clone(), picture, at))
        {
            self.viewer.picture_grab.held =
                Some(Self::picture_moved(&held, &s0, to, picture, mods));
        }
        if tool == PictureTool::Transform
            && self.viewer.picture_grab.held.is_none()
            && resp.hovered()
            && pointer.is_some_and(|p| picture.contains(p))
        {
            self.picture_wheel(sheet_id, ui, &s, (mods.0, mods.1));
        }
        let mut busy = held.is_some() || hover.is_some();
        if resp.drag_stopped()
            && let Some(held) = self.viewer.picture_grab.held.take()
        {
            busy = true;
            match held.hold {
                Hold::Path(frame) => self.land_path(&held, frame),
                Hold::PathHandle(frame, _) | Hold::PathAccel(frame, _) => {
                    self.land_path_handle(&held, frame)
                }
                _ => self.land_picture(sheet_id, held.clip, &held.start, &held.now),
            }
        }
        let g = &self.viewer.picture_grab;
        let readout = match (&g.held, &g.wheel) {
            (Some(h), _) => match h.hold {
                Hold::Corner | Hold::Stretch(_) => Some(zoom_text(h.now.scale())),
                Hold::Turn => Some(turn_text(&h.now)),
                _ => None,
            },
            (None, Some(w)) if w.now.turn() != w.start.turn() => Some(turn_text(&w.now)),
            (None, Some(w)) if w.now.scale() != w.start.scale() => Some(zoom_text(w.now.scale())),
            (None, _) => None,
        };
        if let Some(text) = readout {
            egui::Tooltip::always_open(
                ui.ctx().clone(),
                ui.layer_id(),
                resp.id,
                egui::PopupAnchor::Pointer,
            )
            .gap(12.0)
            .show(|ui| ui.add(egui::Label::new(text).extend()));
        }
        self.sync_picture_preview(sheet_id);
        let shown = self.picture_shape(sheet_id, picture).unwrap_or(s);
        self.viewer
            .paint_picture_controls(ui, picture, &shown, tool);
        busy
    }

    pub(crate) fn trigger_change_speed(&mut self, sheet_id: &SheetId) {
        match self.desk.page {
            Page::Cut => {
                self.viewer.picture_grab.row = true;
                self.show_speed_tool(sheet_id);
            }
            _ => self.open_speed_dialog(sheet_id),
        }
    }
}

fn axis_handle(keys: &[Keyframe], frame: i64, out: bool) -> Option<Handle> {
    let k = keys.iter().find(|k| k.frame == frame)?;
    if out { k.out_handle } else { k.in_handle }
}

fn set_axis_handle(keys: &mut [Keyframe], frame: i64, out: bool, h: Handle) {
    if let Some(k) = keys.iter_mut().find(|k| k.frame == frame) {
        if out {
            k.out_handle = Some(h);
        } else {
            k.in_handle = Some(h);
        }
    }
}

fn path_gap(keys: &[Keyframe], frame: i64, out: bool) -> Option<f64> {
    let neighbor = if out {
        keys.iter().map(|k| k.frame).filter(|f| *f > frame).min()?
    } else {
        keys.iter().map(|k| k.frame).filter(|f| *f < frame).max()?
    };
    let gap = (neighbor - frame).abs() as f64;
    (gap > 0.0).then_some(gap)
}

fn paint_path(painter: &egui::Painter, path: &MotionPath, accent: Color32) {
    if path.dots.is_empty() {
        return;
    }
    let white = Color32::from_rgba_unmultiplied(255, 255, 255, 200);
    painter.add(egui::Shape::line(
        path.dots.clone(),
        Stroke::new(1.0, white),
    ));
    for d in &path.dots {
        painter.circle_filled(*d, 1.5, white);
    }
    for h in &path.handles {
        painter.line_segment([h.origin, h.end], Stroke::new(1.2, white));
        painter.circle_filled(h.end, GRAB * 0.7, Color32::WHITE);
        painter.circle_stroke(h.end, GRAB * 0.7, Stroke::new(1.0, Color32::BLACK));
        if let Some(a) = h.accel {
            painter.circle_filled(a, GRAB * 0.55, ACCEL_COLOR);
            painter.circle_stroke(a, GRAB * 0.55, Stroke::new(1.2, Color32::WHITE));
        }
    }
    for (f, q) in &path.points {
        let r = Rect::from_center_size(*q, Vec2::splat(GRAB * 1.2));
        let picked = path.selected == Some(*f);
        painter.rect_filled(
            r,
            1.0,
            if picked {
                Color32::WHITE
            } else {
                Color32::BLACK
            },
        );
        painter.rect_stroke(
            r,
            1.0,
            Stroke::new(if picked { 2.0 } else { 1.5 }, accent),
            egui::StrokeKind::Middle,
        );
    }
}

fn paint_boxes(painter: &egui::Painter, s: &Shown) {
    let on = s.picture.dynamic_zoom.is_some();
    let path = Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 160));
    painter.line_segment([s.end_middle(Boxed::Start), s.end_middle(Boxed::End)], path);
    for (e, color) in [(Boxed::End, END), (Boxed::Start, START)] {
        let corners = s.end_corners(e);
        let line = Stroke::new(1.5, color);
        for i in 0..4 {
            let edge = [corners[i], corners[(i + 1) % 4]];
            if on {
                painter.line_segment(edge, line);
            } else {
                painter.extend(egui::Shape::dashed_line(&edge, line, 6.0, 4.0));
            }
        }
        for c in corners {
            painter.rect_filled(
                Rect::from_center_size(c, Vec2::splat(GRAB * 1.4)),
                1.0,
                color,
            );
        }
        painter.circle_filled(s.end_middle(e), GRAB * 0.5, color);
    }
}

pub(crate) fn zoom_set(z: &DynamicZoom) -> DynamicZoomSet {
    let box_set = |b: &ZoomBox| ZoomBoxSet {
        center: Some(b.center),
        size: Some(b.size),
    };
    DynamicZoomSet {
        start: Some(box_set(&z.start)),
        end: Some(box_set(&z.end)),
        ease: Some(z.ease),
    }
}

pub(crate) fn picture_change(a: &Picture, b: &Picture) -> Option<PictureChange> {
    let mut c = PictureChange::default();
    if a.dynamic_zoom != b.dynamic_zoom {
        c.dynamic_zoom = Some(b.dynamic_zoom.as_ref().map(zoom_set));
    }
    if a.place() != b.place() {
        c.position = Some(b.place().to_vec());
    }
    if a.scale() != b.scale() {
        c.zoom = Some(OneOrMany::Many(b.scale().to_vec()));
    }
    if a.turn() != b.turn() {
        c.rotation = Some(b.turn());
    }
    if a.pivot() != b.pivot() {
        c.anchor = Some(b.pivot().to_vec());
    }
    if a.pitch() != b.pitch() {
        c.pitch = Some(b.pitch());
    }
    if a.yaw() != b.yaw() {
        c.yaw = Some(b.yaw());
    }
    if a.zoom_link != b.zoom_link {
        c.zoom_link = Some(b.zoom_link != Some(false));
    }
    if a.flip_horizontal != b.flip_horizontal {
        c.flip_horizontal = Some(b.flip_horizontal);
    }
    if a.flip_vertical != b.flip_vertical {
        c.flip_vertical = Some(b.flip_vertical);
    }
    if a.transform_off != b.transform_off {
        c.transform_off = Some(b.transform_off);
    }
    if a.crop_off != b.crop_off {
        c.crop_off = Some(b.crop_off);
    }
    if a.lens_correction_off != b.lens_correction_off {
        c.lens_correction_off = Some(b.lens_correction_off);
    }
    if a.mode() != b.mode() {
        c.composite_mode = Some(b.mode());
    }
    if a.scaling != b.scaling {
        c.scaling = Some(b.scaling);
    }
    if a.resize_filter != b.resize_filter {
        c.resize_filter = Some(b.resize_filter);
    }
    if a.follow != b.follow {
        c.follow = Some(b.follow.as_ref().map(|f| Box::new(follow_set(f))));
    }
    if a.crop.left != b.crop.left {
        c.crop_left = Some(b.crop.left);
    }
    if a.crop.right != b.crop.right {
        c.crop_right = Some(b.crop.right);
    }
    if a.crop.top != b.crop.top {
        c.crop_top = Some(b.crop.top);
    }
    if a.crop.bottom != b.crop.bottom {
        c.crop_bottom = Some(b.crop.bottom);
    }
    if a.softness() != b.softness() {
        c.crop_softness = Some(b.softness());
    }
    if a.distortion() != b.distortion() {
        c.distortion = Some(b.distortion());
    }
    if a.opaque() != b.opaque() {
        c.opacity = Some(b.opaque());
    }
    (c != PictureChange::default()).then_some(c)
}

pub(crate) fn follow_set(f: &vidcut_project::model::PathFollow) -> vidcut_commands::PathFollowSet {
    vidcut_commands::PathFollowSet {
        on: Some(f.on),
        clip: Some(vidcut_commands::ClipRef::Id(f.clip)),
        node: Some(f.node.clone()),
        pattern: Some(f.pattern),
        position: Some(f.position),
        scale: Some(f.scale),
        rotation: Some(f.rotation),
        relative: Some(f.relative),
        offset: Some(f.offset),
        reference: Some(f.reference.map(vidcut_project::time::TimeSpec::Frames)),
    }
}

pub(crate) fn follow_json(f: &vidcut_project::model::PathFollow) -> Value {
    json!({
        "on": f.on,
        "clip": f.clip,
        "node": f.node,
        "pattern": f.pattern,
        "position": f.position,
        "scale": f.scale,
        "rotation": f.rotation,
        "relative": f.relative,
        "offset": f.offset,
        "reference": f.reference,
    })
}

pub(crate) fn changed(clip: ClipId, a: &Picture, b: &Picture) -> Option<Value> {
    let mut params = json!({ "clips": clip });
    if a.dynamic_zoom != b.dynamic_zoom {
        params["dynamic_zoom"] = b.dynamic_zoom.as_ref().map_or(Value::Null, zoom_shown);
    }
    if a.place() != b.place() {
        params["position"] = json!(b.place());
    }
    if a.scale() != b.scale() {
        params["zoom"] = json!(b.scale());
    }
    if a.turn() != b.turn() {
        params["rotation"] = json!(b.turn());
    }
    if a.pivot() != b.pivot() {
        params["anchor"] = json!(b.pivot());
    }
    if a.pitch() != b.pitch() {
        params["pitch"] = json!(b.pitch());
    }
    if a.yaw() != b.yaw() {
        params["yaw"] = json!(b.yaw());
    }
    if a.zoom_link != b.zoom_link {
        params["zoom_link"] = json!(b.zoom_link != Some(false));
    }
    if a.flip_horizontal != b.flip_horizontal {
        params["flip_horizontal"] = json!(b.flip_horizontal);
    }
    if a.flip_vertical != b.flip_vertical {
        params["flip_vertical"] = json!(b.flip_vertical);
    }
    if a.transform_off != b.transform_off {
        params["transform_off"] = json!(b.transform_off);
    }
    if a.crop_off != b.crop_off {
        params["crop_off"] = json!(b.crop_off);
    }
    if a.lens_correction_off != b.lens_correction_off {
        params["lens_correction_off"] = json!(b.lens_correction_off);
    }
    if a.mode() != b.mode() {
        params["composite_mode"] = json!(b.mode());
    }
    if a.scaling != b.scaling {
        params["scaling"] = json!(b.scaling);
    }
    if a.resize_filter != b.resize_filter {
        params["resize_filter"] = json!(b.resize_filter);
    }
    if a.follow != b.follow {
        params["follow"] = b.follow.as_ref().map_or(Value::Null, follow_json);
    }
    for (key, x, y) in [
        ("crop_left", a.crop.left, b.crop.left),
        ("crop_right", a.crop.right, b.crop.right),
        ("crop_top", a.crop.top, b.crop.top),
        ("crop_bottom", a.crop.bottom, b.crop.bottom),
        ("crop_softness", a.softness(), b.softness()),
        ("distortion", a.distortion(), b.distortion()),
        ("opacity", a.opaque(), b.opaque()),
    ] {
        if x != y {
            params[key] = json!(y);
        }
    }
    params
        .as_object()
        .is_some_and(|o| o.len() > 1)
        .then_some(params)
}

fn pick_path_grip(path: &MotionPath, p: Pos2) -> Option<Hold> {
    let point = path
        .points
        .iter()
        .filter_map(|&(f, q)| {
            let d = q.distance(p);
            (d <= GRAB * 1.6).then_some((f, d))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let handle = path
        .handles
        .iter()
        .filter_map(|h| {
            let d = h.end.distance(p);
            (d <= GRAB * 1.4).then_some((Hold::PathHandle(h.frame, h.out), d))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((f, dp)) = point
        && handle.is_none_or(|(_, dh)| dp <= dh)
    {
        return Some(Hold::Path(f));
    }
    if let Some((h, _)) = handle {
        return Some(h);
    }
    path.handles
        .iter()
        .find(|h| h.accel.is_some_and(|a| a.distance(p) <= GRAB * 1.3))
        .map(|h| Hold::PathAccel(h.frame, h.out))
}

impl crate::viewer::ViewerUi {
    fn paint_picture_controls(&self, ui: &egui::Ui, picture: Rect, s: &Shown, tool: PictureTool) {
        let painter = ui.painter_at(picture);
        let accent = crate::theme::colors().accent;
        let stroke = Stroke::new(1.5, accent);
        let corners = s.corners();
        for i in 0..4 {
            painter.line_segment([corners[i], corners[(i + 1) % 4]], stroke);
        }
        match tool {
            PictureTool::Transform => {
                for c in corners {
                    painter.rect_filled(
                        Rect::from_center_size(c, Vec2::splat(GRAB * 1.4)),
                        1.0,
                        accent,
                    );
                }
                for side in Side::ALL {
                    painter.circle_filled(s.side(side), GRAB * 0.7, accent);
                }
                let top = if s.picture.flip_vertical {
                    Side::Bottom
                } else {
                    Side::Top
                };
                painter.line_segment([s.side(top), s.turn_at()], stroke);
                painter.circle_filled(s.turn_at(), GRAB * 0.9, accent);
                let anchor = s.pivot();
                for arm in [vec2(GRAB, 0.0), vec2(0.0, GRAB)] {
                    painter.line_segment([anchor - arm, anchor + arm], stroke);
                }
                let selected_frame = self
                    .picture_grab
                    .path_selected
                    .as_ref()
                    .filter(|(clip, _)| *clip == s.clip)
                    .map(|(_, f)| *f);
                paint_path(&painter, &s.path(selected_frame), accent);
            }
            PictureTool::Crop => {
                let whole = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|uv| s.screen(uv));
                let dashed = Stroke::new(1.0, accent);
                for i in 0..4 {
                    painter.extend(egui::Shape::dashed_line(
                        &[whole[i], whole[(i + 1) % 4]],
                        dashed,
                        6.0,
                        4.0,
                    ));
                }
                for side in Side::ALL {
                    let at = s.side(side);
                    let along = s.axis(if side.across() { Side::Top } else { Side::Left });
                    let half = along * GRAB * 2.5;
                    painter.line_segment([at - half, at + half], Stroke::new(GRAB, accent));
                }
            }
            PictureTool::DynamicZoom => paint_boxes(&painter, s),
            PictureTool::Composite
            | PictureTool::Composition
            | PictureTool::Stabilization
            | PictureTool::LensCorrection => {}
        }
        if let Some(h) = &self.picture_grab.held {
            let guide = Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 140));
            if let Some(x) = h.guides.0 {
                let gx = picture.min.x + x as f32 * picture.width();
                painter.line_segment([pos2(gx, picture.min.y), pos2(gx, picture.max.y)], guide);
            }
            if let Some(y) = h.guides.1 {
                let gy = picture.min.y + y as f32 * picture.height();
                painter.line_segment([pos2(picture.min.x, gy), pos2(picture.max.x, gy)], guide);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use vidcut_project::model::{ClipCache, ClipRetime, NextIds, Settings};

    use super::*;

    fn moved(hold: Hold, (from, to): (Pos2, Pos2), mods: (bool, bool)) -> Picture {
        let mut p = Project::new(Settings::default());
        let c = vidcut_project::model::Timed {
            start: 0,
            clip: Clip {
                id: p.alloc_clip_id(),
                source: vidcut_project::model::ClipSource::Media(p.alloc_media_id()),
                duration: 100,
                source_in: 0,
                phase: 0.0,
                video: true,
                audio: None,
                enabled: true,
                name: None,
                effects: None,
                picture: None,
                speed: None,
                retime: ClipRetime::Project,
                color: None,
                render_cache: ClipCache::Auto,
                link: None,
                linked_at: None,
                color_group: None,
                versions: None,
                takes: None,
                camera_raw: None,
                rendered: false,
                grade_modified: None,
                sound_channels: Vec::new(),
                markers: Vec::new(),
            },
        };
        let picture = Rect::from_min_size(Pos2::ZERO, vec2(960.0, 540.0));
        let s = shape_of(
            &p,
            &p.open_sheet(),
            c.view(),
            Picture::default(),
            picture,
            0,
        );
        let held = Held {
            clip: c.id,
            hold,
            from,
            start: Picture::default(),
            now: Picture::default(),
            guides: (None, None),
        };
        Workspace::picture_moved(&held, &s, to, picture, (mods.0, mods.1, false)).now
    }

    #[test]
    fn shift_on_a_side_zooms_both_ways_by_the_same_amount() {
        let drag = (pos2(0.0, 270.0), pos2(48.0, 270.0));
        let p = moved(Hold::Stretch(Side::Left), drag, (true, false));
        assert_eq!(p.zoom, Some([0.9, 0.9]));
    }

    #[test]
    fn shift_on_a_corner_zooms_each_way_apart() {
        let drag = (pos2(0.0, 0.0), pos2(48.0, 54.0));
        let p = moved(Hold::Corner, drag, (true, false));
        assert_eq!(p.zoom, Some([0.9, 0.8]));
    }

    #[test]
    fn the_center_handle_moves_the_anchor_point_and_not_the_picture() {
        let drag = (pos2(480.0, 270.0), pos2(500.0, 276.0));
        let p = moved(Hold::Anchor, drag, (false, false));
        assert_eq!((p.anchor, p.position), (Some([0.5208, 0.5111]), None));
    }

    #[test]
    fn shift_on_the_center_handle_keeps_the_anchor_move_on_one_axis() {
        let drag = (pos2(480.0, 270.0), pos2(500.0, 276.0));
        let p = moved(Hold::Anchor, drag, (true, false));
        assert_eq!(p.anchor, Some([0.5208, 0.5]));
    }

    #[test]
    fn alt_on_the_rotation_handle_puts_the_anchor_point_at_the_release_point() {
        let drag = (pos2(480.0, -26.0), pos2(502.0, 246.0));
        let p = moved(Hold::Turn, drag, (false, true));
        assert_eq!((p.rotation, p.anchor), (None, Some([0.5229, 0.4556])));
    }

    #[test]
    fn shift_on_the_rotation_handle_turns_with_no_step() {
        let drag = (pos2(480.0, 170.0), pos2(524.0, 222.0));
        let p = moved(Hold::Turn, drag, (true, false));
        assert_eq!(p.rotation, Some(-42.51));
    }

    #[test]
    fn a_shown_tool_turns_the_other_tools_off() {
        let mut g = Grab::default();
        g.show(Overlay::Color);
        g.show(Overlay::Tool(PictureTool::DynamicZoom));
        let flags = (g.tool, g.color, g.reframe, g.effects);
        assert_eq!(flags, (Some(PictureTool::DynamicZoom), false, false, false));
    }

    #[test]
    fn hiding_keeps_the_tool() {
        let mut g = Grab::default();
        g.show(Overlay::Tool(PictureTool::Crop));
        g.hide();
        let kept = Some(Overlay::Tool(PictureTool::Crop));
        assert_eq!((g.shown(), g.hidden()), (None, kept));
    }

    #[test]
    fn hiding_with_no_tool_keeps_nothing() {
        let mut g = Grab::default();
        g.hide();
        assert_eq!((g.shown(), g.hidden()), (None, None));
    }

    #[test]
    fn a_shown_tool_ends_the_hidden_one() {
        let mut g = Grab::default();
        g.show(Overlay::Effects);
        g.hide();
        g.show(Overlay::Color);
        assert_eq!((g.shown(), g.hidden()), (Some(Overlay::Color), None));
    }

    #[test]
    fn closing_the_hidden_tool_forgets_it() {
        let mut g = Grab::default();
        g.show(Overlay::Reframe);
        g.hide();
        g.forget_hidden(GuiPanel::SmartReframe);
        assert_eq!(g.hidden(), None);
    }

    #[test]
    fn closing_another_tool_keeps_the_hidden_one() {
        let mut g = Grab::default();
        g.show(Overlay::Tool(PictureTool::Transform));
        g.hide();
        g.forget_hidden(GuiPanel::Crop);
        assert_eq!(g.hidden(), Some(Overlay::Tool(PictureTool::Transform)));
    }

    fn smoothed_picture() -> Picture {
        let key = |frame: i64, value: f64, i: Option<Handle>, o: Option<Handle>| Keyframe {
            frame,
            value,
            in_handle: i,
            out_handle: o,
            step: None,
            repeat: None,
        };
        let h = |frames: f64, value: f64| Some(Handle { frames, value });
        Picture {
            position_keys: vec![
                key(0, 0.2, None, h(5.0, 0.05)),
                key(20, 0.5, h(-5.0, -0.075), h(5.0, 0.075)),
                key(40, 0.8, h(-5.0, -0.05), None),
            ],
            position_y_keys: vec![
                key(0, 0.5, None, h(5.0, 0.0)),
                key(20, 0.5, h(-5.0, 0.0), h(5.0, 0.0)),
                key(40, 0.5, h(-5.0, 0.0), None),
            ],
            ..Picture::default()
        }
    }

    fn path_shown(pic: Picture) -> (Rect, Shown) {
        let p = Project::new(Settings::default());
        let c: vidcut_project::model::Timed = serde_json::from_value(json!({
            "id": "c1",
            "media": "m1",
            "start": 0,
            "duration": 60,
            "source_in": 0,
            "video": true,
            "enabled": true
        }))
        .unwrap();
        let picture = Rect::from_min_size(Pos2::ZERO, vec2(960.0, 540.0));
        let s = shape_of(&p, &p.open_sheet(), c.view(), pic, picture, 20);
        (picture, s)
    }

    #[test]
    fn motion_path_bezier_handle_drag_mirrors_opposite_unless_ctrl_held() {
        let start = smoothed_picture();
        let (picture, s) = path_shown(start.clone());
        let path = s.path(Some(20));
        assert_eq!(path.handles.len(), 2);
        let out_h = path.handles.iter().find(|h| h.out).unwrap();
        assert!(out_h.accel.is_some());
        let held = Held {
            clip: NextIds::first().alloc_clip(),
            hold: Hold::PathHandle(20, true),
            from: out_h.end,
            start: start.clone(),
            now: start.clone(),
            guides: (None, None),
        };
        let to = out_h.end + vec2(0.0, 54.0);
        let linked = Workspace::picture_moved(&held, &s, to, picture, (false, false, false)).now;
        assert_eq!(linked.position_keys[1].out_handle.unwrap().value, 0.075);
        assert_eq!(linked.position_y_keys[1].out_handle.unwrap().value, 0.1);
        assert_eq!(linked.position_keys[1].in_handle.unwrap().value, -0.045);
        assert_eq!(linked.position_y_keys[1].in_handle.unwrap().value, -0.06);
        let broken = Workspace::picture_moved(&held, &s, to, picture, (false, false, true)).now;
        assert_eq!(broken.position_y_keys[1].out_handle.unwrap().value, 0.1);
        assert_eq!(broken.position_keys[1].in_handle.unwrap().value, -0.075);
        assert_eq!(broken.position_y_keys[1].in_handle.unwrap().value, 0.0);
    }

    #[test]
    fn motion_path_accel_handle_drag_updates_frames_on_both_axes() {
        let start = smoothed_picture();
        let (picture, s) = path_shown(start.clone());
        let path = s.path(Some(20));
        let out_h = path.handles.iter().find(|h| h.out).unwrap();
        let accel = out_h.accel.unwrap();
        let held = Held {
            clip: NextIds::first().alloc_clip(),
            hold: Hold::PathAccel(20, true),
            from: accel,
            start: start.clone(),
            now: start,
            guides: (None, None),
        };
        let mid = out_h.origin + (out_h.end - out_h.origin) * 0.5;
        let after = Workspace::picture_moved(&held, &s, mid, picture, (false, false, false)).now;
        assert_eq!(after.position_keys[1].out_handle.unwrap().frames, 10.0);
        assert_eq!(after.position_y_keys[1].out_handle.unwrap().frames, 10.0);
        assert_eq!(after.position_keys[1].out_handle.unwrap().value, 0.075);
        assert_eq!(after.position_y_keys[1].out_handle.unwrap().value, 0.0);
    }

    #[test]
    fn zero_length_motion_path_handle_does_not_block_point_drag() {
        let mut flat = smoothed_picture();
        flat.position_keys[1].in_handle = Some(Handle {
            frames: -5.0,
            value: 0.0,
        });
        flat.position_keys[1].out_handle = Some(Handle {
            frames: 5.0,
            value: 0.0,
        });
        let (_, s) = path_shown(flat);
        let path = s.path(Some(20));
        assert!(path.handles.is_empty());
        let (_, spot) = path.points.iter().find(|(f, _)| *f == 20).copied().unwrap();
        assert_eq!(pick_path_grip(&path, spot), Some(Hold::Path(20)));

        let (_, s2) = path_shown(smoothed_picture());
        let path2 = s2.path(Some(20));
        let out_h = path2.handles.iter().find(|h| h.out).unwrap();
        assert_eq!(pick_path_grip(&path2, out_h.origin), Some(Hold::Path(20)));
        assert_eq!(
            pick_path_grip(&path2, out_h.end),
            Some(Hold::PathHandle(20, true))
        );
    }
}
