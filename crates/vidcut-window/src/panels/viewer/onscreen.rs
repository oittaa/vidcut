use crate::bridge::Picked;
use crate::bridge::{self, Fonts};
use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use vidcut_base::lru::Lru;
use vidcut_commands::{ClipRef, OneOrMany, PictureCommand, Request, TitlesChange};
use vidcut_project::model::SheetId;
use vidcut_project::model::{Clip, ClipId, Project, Timed, Title, TitleKind, TitlePart, TrackKind};
use vidcut_project::nesting::Run;
use vidcut_project::time::TimeSpec;

use crate::controls::kept::landing;
use crate::controls::title_text::{Laid, Typing};
use crate::panels::viewer::placing::Side;

const GRAB: f32 = 6.0;
const SNAP: f32 = 8.0;
const LIFT: f32 = 26.0;
const LINES: [f64; 3] = [1.0 / 3.0, 0.5, 2.0 / 3.0];
const KEPT: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Hold {
    Move,
    Zoom,
    Stretch(Side),
    Turn,
}

#[derive(Debug, Clone)]
struct Held {
    clip: ClipId,
    hold: Hold,
    from: Pos2,
    title: Title,
    now: Title,
    guides: (Option<f64>, Option<f64>),
}

#[derive(Debug, Default)]
pub(super) struct Grab {
    selected: Option<ClipId>,
    held: Option<Held>,
    typing: Option<Typing>,
    typed_shown: Option<Shown>,
    typed_outline: Option<[Pos2; 4]>,
    landing: Option<(ClipId, Title, std::time::Instant, Title)>,
    sent: Option<(ClipId, Title)>,
    fonts: Fonts,
    boxes: Lru<(Title, (u32, u32)), [f32; 6], KEPT>,
    letters: Lru<(Title, (u32, u32)), Vec<vidcut_project::letters::Letters>, KEPT>,
}

#[derive(Debug, Clone)]
struct Shown {
    clip: ClipId,
    title: Title,
    corners: [Pos2; 4],
    pivot: Pos2,
    angle: f32,
    turn_at: Pos2,
    run: Option<Run>,
}

impl Shown {
    fn within(&self, p: Pos2, margin: f32) -> bool {
        let (sin, cos) = self.angle.sin_cos();
        let d = p - self.pivot;
        let back = self.pivot + vec2(d.x * cos - d.y * sin, d.x * sin + d.y * cos);
        let upright = |q: Pos2| {
            let d = q - self.pivot;
            self.pivot + vec2(d.x * cos - d.y * sin, d.x * sin + d.y * cos)
        };
        let r = Rect::from_points(&self.corners.map(upright)).expand(margin);
        r.contains(back)
    }

    fn inside(&self, p: Pos2) -> bool {
        self.within(p, GRAB)
    }

    fn near(&self, p: Pos2) -> bool {
        self.within(p, LIFT + GRAB * 1.6)
    }

    fn side(&self, side: Side) -> Pos2 {
        let (a, b) = match side {
            Side::Left => (0, 3),
            Side::Right => (1, 2),
            Side::Top => (0, 1),
            Side::Bottom => (3, 2),
        };
        self.corners[a].lerp(self.corners[b], 0.5)
    }

    fn grip(&self, p: Pos2) -> Option<Hold> {
        let handles = self.title.kind != TitleKind::Scroll;
        let near = |q: Pos2| q.distance(p) <= GRAB * 1.6;
        if handles && near(self.turn_at) {
            Some(Hold::Turn)
        } else if handles && self.corners.into_iter().any(near) {
            Some(Hold::Zoom)
        } else if handles && let Some(s) = Side::ALL.into_iter().find(|s| near(self.side(*s))) {
            Some(Hold::Stretch(s))
        } else {
            self.inside(p).then_some(Hold::Move)
        }
    }

    fn cursor(&self, hold: Hold, p: Pos2) -> CursorIcon {
        match hold {
            Hold::Move => CursorIcon::Move,
            Hold::Turn => CursorIcon::PointingHand,
            Hold::Stretch(side) => {
                let n = axis(&self.title, side);
                if n.x.abs() >= n.y.abs() {
                    CursorIcon::ResizeHorizontal
                } else {
                    CursorIcon::ResizeVertical
                }
            }
            Hold::Zoom => {
                let d = p - self.corners[0].lerp(self.corners[2], 0.5);
                if d.x * d.y > 0.0 {
                    CursorIcon::ResizeNwSe
                } else {
                    CursorIcon::ResizeNeSw
                }
            }
        }
    }
}

fn showing<'a>(p: &'a Project, sheet_id: &SheetId, at: i64) -> Vec<(Timed<&'a Clip>, Title)> {
    p.tracks(sheet_id)
        .iter()
        .rev()
        .filter(|t| t.kind == TrackKind::Video && t.video_enabled)
        .filter_map(|t| {
            let c = t.clips.under(at).filter(|c| c.enabled)?;
            Some((c, c.title()?.sampled(c.content_at(at) as f64)))
        })
        .collect()
}

fn rounded(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (v * k).round() / k
}

fn angle_of(v: Vec2) -> f32 {
    (-v.y).atan2(v.x)
}

pub(crate) use crate::controls::text::{line_bounds, line_outline};

fn line_unturned(p: Pos2, pivot: Pos2, stretch: f32, sin: f32, cos: f32) -> Pos2 {
    let d = p - pivot;
    let across = if stretch.abs() > 1e-6 {
        (d.x * cos - d.y * sin) / stretch
    } else {
        0.0
    };
    pivot + vec2(across, d.x * sin + d.y * cos)
}

fn inside_line(
    letters: &vidcut_project::letters::Letters,
    picture: Rect,
    size: (f32, f32),
    p: Pos2,
) -> bool {
    let Some((rect, pivot, stretch, sin, cos)) = line_bounds(letters, picture, size) else {
        return false;
    };
    let q = line_unturned(p, pivot, stretch, sin, cos);
    rect.expand(GRAB).contains(q)
}

fn pick_part(
    letters: &[vidcut_project::letters::Letters],
    picture: Rect,
    size: (f32, f32),
    p: Pos2,
) -> Option<TitlePart> {
    letters
        .iter()
        .filter_map(|b| {
            let (rect, pivot, stretch, sin, cos) = line_bounds(b, picture, size)?;
            let q = line_unturned(p, pivot, stretch, sin, cos);
            let dx = (rect.min.x - q.x).max(q.x - rect.max.x).max(0.0);
            let dy = (rect.min.y - q.y).max(q.y - rect.max.y).max(0.0);
            let outside = dx.hypot(dy);
            let center_dy = (q.y - rect.center().y).abs();
            let rank = if b.part == TitlePart::Upper { 0u8 } else { 1u8 };
            Some((b.part, outside, center_dy, rank))
        })
        .min_by(|a, b| {
            (a.1 > 0.0)
                .cmp(&(b.1 > 0.0))
                .then_with(|| a.1.total_cmp(&b.1))
                .then_with(|| a.2.total_cmp(&b.2))
                .then_with(|| a.3.cmp(&b.3))
        })
        .map(|(part, ..)| part)
}

fn axis(t: &Title, side: Side) -> Vec2 {
    let (sin, cos) = (t.turn().to_radians() as f32).sin_cos();
    if side.across() {
        vec2(cos, -sin)
    } else {
        vec2(sin, cos)
    }
}

impl Grab {
    fn sync_fonts(&mut self, fonts: Fonts) {
        if self.fonts != fonts {
            self.boxes.clear();
            self.letters.clear();
            self.fonts = fonts;
        }
    }

    fn upright_box(&mut self, t: &Title, size: (u32, u32)) -> Option<[f32; 6]> {
        let key = (t.clone(), size);
        if let Some(b) = self.boxes.get(&key) {
            return Some(*b);
        }
        let upright = Title {
            rotation: None,
            style: vidcut_project::model::TitleStyle {
                shadow: None,
                ..t.style.clone()
            },
            ..t.clone()
        };
        let s = bridge::ask().title_picture(&self.fonts, &upright, size, size.1)?;
        let b = [
            s.x as f32,
            s.y as f32,
            s.width as f32,
            s.height as f32,
            s.lift,
            s.travel,
        ];
        self.boxes.insert(key, b);
        Some(b)
    }
}

pub(crate) struct TitleEnv<'a> {
    pub(crate) project: Option<&'a std::sync::Arc<Project>>,
    pub(crate) at: i64,
    pub(crate) viewer: vidcut_commands::ViewerMode,
    pub(crate) selected_clips: Picked<'a, ClipId>,
    pub(crate) fonts: &'a dyn Fn() -> Fonts,
    pub(crate) title_dialog_preview: Option<(ClipId, Title)>,
    pub(crate) title_dialog_text: Option<(ClipId, String)>,
}

pub(crate) struct TitleBegin {
    pub(crate) send: Vec<Request>,
    pub(crate) title_placed: Option<(ClipId, Title)>,
    pub(crate) show_title: Option<(ClipId, bool)>,
    shapes: Vec<Shown>,
    pointer: Option<Pos2>,
}

pub(crate) type TitlePending = (ClipId, Option<TitlePart>, Laid, [Pos2; 4], Option<String>);

#[derive(Default)]
pub(crate) struct TitleTyped {
    pub(crate) retype_title: Option<String>,
    pub(crate) commit_title_form: Option<Vec<String>>,
    pub(crate) pending: Option<TitlePending>,
}

impl crate::panels::viewer::ViewerUi {
    pub(crate) fn stored_title(
        project: Option<&Project>,
        sheet_id: &SheetId,
        clip: ClipId,
    ) -> Option<Title> {
        project?.clip(sheet_id, clip)?.title().cloned()
    }

    fn title_wanted(&self, env: &TitleEnv<'_>, sheet_id: &SheetId) -> Option<(ClipId, Title)> {
        let g = &self.title_grab;
        if let Some(h) = &g.held {
            return Some((h.clip, h.now.clone()));
        }
        if let Some(p) = &env.title_dialog_preview {
            return Some(p.clone());
        }
        let (clip, to, since, from) = g.landing.as_ref()?;
        landing(
            to,
            since.elapsed(),
            from,
            &Self::stored_title(env.project.map(|p| p.as_ref()), sheet_id, *clip)?,
        )
        .map(|t| (*clip, t.clone()))
    }

    pub(crate) fn title_landing(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        clip: ClipId,
        to: &Title,
    ) {
        self.title_grab.landing = Self::stored_title(project, sheet_id, clip)
            .map(|from| (clip, to.clone(), std::time::Instant::now(), from));
    }

    pub(crate) fn sync_title_preview(
        &mut self,
        env: &TitleEnv<'_>,
        sheet_id: &SheetId,
    ) -> Option<Option<(ClipId, Title)>> {
        let wanted = self.title_wanted(env, sheet_id);
        let g = &mut self.title_grab;
        if wanted.is_none() {
            g.landing = None;
        }
        if wanted != g.sent {
            g.sent = wanted.clone();
            return Some(wanted);
        }
        None
    }

    fn title_shapes(
        &mut self,
        env: &TitleEnv<'_>,
        sheet_id: &SheetId,
        picture: Rect,
    ) -> Vec<Shown> {
        let Some(p) = env.project else {
            return Vec::new();
        };
        let at = env.at;
        let size = (p.width(), p.height());
        let (w, h) = (f64::from(size.0), f64::from(size.1));
        let scale = vec2(picture.width() / w as f32, picture.height() / h as f32);
        let wanted = self.title_wanted(env, sheet_id);
        let fonts = (env.fonts)();
        self.title_grab.sync_fonts(fonts);
        let mut out = Vec::new();
        for (c, stored) in showing(p, sheet_id, at) {
            let title = match &wanted {
                Some((id, t)) if *id == c.id => t.clone(),
                _ => stored,
            };
            let base = Title {
                position: None,
                zoom: None,
                rotation: None,
                upper: None,
                ..title.clone()
            };
            let Some([bx, by, bw, bh, lift, travel]) = self.title_grab.upright_box(&base, size)
            else {
                continue;
            };
            let [zx, zy] = title.scale().map(|v| v as f32);
            let [qx, qy] = base.place().map(|v| v as f32);
            let [px, py] = title.place();
            let (rx, ry) = (px as f32, py as f32);
            let (fw, fh) = (w as f32, h as f32);
            let x = rx * fw + (bx - qx * fw) * zx;
            let y = if title.moves() {
                by
            } else {
                ry * fh + (by - qy * fh) * zy
            };
            let (bw, bh) = (bw * zx, bh * zy);
            let run = title.moves().then_some(Run {
                at: at - c.start,
                of: c.duration,
                held: false,
            });
            let dy = match run {
                Some(run) => run.top(0, h, (f64::from(lift), f64::from(travel))) as f32 - y,
                None => 0.0,
            };
            let frame = |fx: f32, fy: f32| picture.min + vec2(fx * scale.x, fy * scale.y);
            let pivot = frame((px * w) as f32, (py * h) as f32);
            let angle = title.turn().to_radians() as f32;
            let (sin, cos) = angle.sin_cos();
            let turned = |q: Pos2| {
                let d = q - pivot;
                pivot + vec2(d.x * cos + d.y * sin, -d.x * sin + d.y * cos)
            };
            let corners = [
                frame(x, y + dy),
                frame(x + bw, y + dy),
                frame(x + bw, y + bh + dy),
                frame(x, y + bh + dy),
            ]
            .map(turned);
            let top_middle = Pos2::new(
                (corners[0].x + corners[1].x) / 2.0,
                (corners[0].y + corners[1].y) / 2.0,
            );
            let up = vec2(-sin, -cos) * LIFT;
            out.push(Shown {
                clip: c.id,
                title,
                corners,
                pivot,
                angle,
                turn_at: top_middle + up,
                run,
            });
        }
        out
    }

    fn moved(&self, held: &Held, to: Pos2, picture: Rect, shift: bool, free: bool) -> Held {
        let mut next = held.clone();
        let t0 = &held.title;
        match held.hold {
            Hold::Move => {
                let mut d = to - held.from;
                if shift {
                    if d.x.abs() >= d.y.abs() {
                        d.y = 0.0;
                    } else {
                        d.x = 0.0;
                    }
                }
                let [x0, y0] = t0.place();
                let mut x = x0 + f64::from(d.x / picture.width());
                let mut y = y0 + f64::from(d.y / picture.height());
                let mut guides = (None, None);
                if !free {
                    let near = |v: f64, span: f32| {
                        LINES
                            .into_iter()
                            .find(|l| ((v - l).abs() as f32) * span <= SNAP)
                    };
                    if let Some(l) = near(x, picture.width()) {
                        x = l;
                        guides.0 = Some(l);
                    }
                    if t0.kind != TitleKind::Scroll
                        && let Some(l) = near(y, picture.height())
                    {
                        y = l;
                        guides.1 = Some(l);
                    }
                }
                if t0.kind == TitleKind::Scroll {
                    y = y0;
                }
                next.now.position = Some([
                    rounded(x.clamp(Title::ACROSS.0, Title::ACROSS.1), 4),
                    rounded(y.clamp(Title::DOWN.0, Title::DOWN.1), 4),
                ]);
                next.guides = guides;
            }
            Hold::Zoom => {
                let pivot = self.pivot_on(t0, picture);
                let (d0, d1) = (held.from.distance(pivot), to.distance(pivot));
                if d0 > 1.0 {
                    let [zx, zy] = t0.scale();
                    let (least, most) = Title::ZOOM;
                    let low = (least / zx).max(least / zy);
                    let high = (most / zx).min(most / zy);
                    let k = f64::from(d1 / d0).clamp(low, high);
                    next.now.zoom = Some([rounded(zx * k, 3), rounded(zy * k, 3)]);
                }
            }
            Hold::Stretch(side) => {
                let pivot = self.pivot_on(t0, picture);
                let held_at = (held.from - pivot, to - pivot);
                let (least, most) = Title::ZOOM;
                let at = |z: f64, k: f64| rounded((z * k).clamp(least, most), 3);
                if let Some(z) = side.stretched(axis(t0, side), held_at, t0.scale(), at) {
                    next.now.zoom = Some(z);
                }
            }
            Hold::Turn => {
                let pivot = self.pivot_on(t0, picture);
                let turned =
                    f64::from(angle_of(to - pivot) - angle_of(held.from - pivot)).to_degrees();
                let mut r = t0.turn() + turned;
                if shift {
                    r = (r / 15.0).round() * 15.0;
                }
                let r = (r + 180.0).rem_euclid(360.0) - 180.0;
                next.now.rotation = Some(rounded(r, 2));
            }
        }
        next
    }

    fn pivot_on(&self, t: &Title, picture: Rect) -> Pos2 {
        let [px, py] = t.place();
        picture.min + vec2(px as f32 * picture.width(), py as f32 * picture.height())
    }

    pub(crate) fn title_controls_begin(
        &mut self,
        env: &TitleEnv<'_>,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: Rect,
    ) -> TitleBegin {
        let mut send = Vec::new();
        let mut title_placed = None;
        let mut show_title = None;
        let shapes = self.title_shapes(env, sheet_id, picture);
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let (shift, free) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
        let selected = self.title_grab.selected;
        let typed = self.typed_title();
        let grip = |p: Pos2| {
            shapes
                .iter()
                .filter(|s| Some(s.clip) == selected)
                .chain(&shapes)
                .filter(|s| Some(s.clip) != typed)
                .find_map(|s| Some((s, s.grip(p)?)))
        };
        let cursor = match &self.title_grab.held {
            Some(h) => shapes
                .iter()
                .find(|s| s.clip == h.clip)
                .zip(pointer)
                .map(|(s, p)| s.cursor(h.hold, p)),
            None => pointer
                .filter(|_| resp.hovered())
                .and_then(|p| grip(p).map(|(s, hold)| s.cursor(hold, p))),
        };
        if let Some(c) = cursor {
            ui.ctx().set_cursor_icon(c);
        }
        if resp.drag_started()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
            && let Some((s, hold)) = grip(press)
        {
            self.title_grab.selected = Some(s.clip);
            self.title_grab.held = Some(Held {
                clip: s.clip,
                hold,
                from: press,
                title: s.title.clone(),
                now: s.title.clone(),
                guides: (None, None),
            });
        }
        if let (Some(held), Some(to)) = (self.title_grab.held.clone(), pointer)
            && resp.dragged()
        {
            self.title_grab.held = Some(self.moved(&held, to, picture, shift, free));
        }
        if resp.drag_stopped()
            && let Some(held) = self.title_grab.held.take()
            && let Some(request) = changed(&held, env.at)
        {
            send.push(request);
            self.title_landing(
                env.project.map(|p| p.as_ref()),
                sheet_id,
                held.clip,
                &held.now,
            );
            title_placed = Some((held.clip, held.now));
        }
        if resp.clicked() {
            let hit = pointer.and_then(|p| shapes.iter().find(|s| s.inside(p)));
            self.title_grab.selected = hit.map(|s| s.clip);
        }
        if resp.double_clicked()
            && let Some(p) = pointer
            && let Some((id, part)) = self.hit_title_text(env, &shapes, picture, p)
            && Some(id) != typed
        {
            show_title = Some((id, false));
            self.title_grab.typed_outline = None;
            self.title_grab.typing = Some(match part {
                Some(part) => Typing::line(id, part, Some(p)),
                None => Typing::new(id, Some(p)),
            });
        }
        TitleBegin {
            send,
            title_placed,
            show_title,
            shapes,
            pointer,
        }
    }

    pub(crate) fn title_controls_type(
        &mut self,
        env: &TitleEnv<'_>,
        ui: &egui::Ui,
        begin: &TitleBegin,
        picture: Rect,
    ) -> TitleTyped {
        let Some(clip) = self.typed_title() else {
            return TitleTyped::default();
        };
        let part = self.title_grab.typing.as_ref().and_then(Typing::part);
        let text = env
            .title_dialog_text
            .as_ref()
            .filter(|(c, _)| *c == clip)
            .map(|(_, t)| t.clone());
        let s = text
            .as_deref()
            .and_then(|t| self.typed_shape(&begin.shapes, clip, t));
        let (Some(s), Some(text)) = (s, text) else {
            return TitleTyped {
                commit_title_form: self.stop_title_text(),
                ..Default::default()
            };
        };
        let (laid, outline) = self.typed_laid(env, &s, part, picture);
        let Some(mut typing) = self.title_grab.typing.take() else {
            return TitleTyped::default();
        };
        let (changed, done) = typing.frame(ui, &text, &laid, outline, None);
        let fresh = changed.clone();
        if done {
            self.title_grab.typed_shown = None;
            self.title_grab.typed_outline = None;
            return TitleTyped {
                retype_title: changed,
                commit_title_form: Some(typing.passed()),
                pending: None,
            };
        }
        self.title_grab.typing = Some(typing);
        TitleTyped {
            retype_title: changed,
            commit_title_form: None,
            pending: Some((clip, part, laid, outline, fresh)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn title_controls_finish(
        &mut self,
        env: &TitleEnv<'_>,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: Rect,
        begin: TitleBegin,
        pending: Option<TitlePending>,
    ) -> Option<Option<(ClipId, Title)>> {
        let typing = match pending {
            None => None,
            Some((_, _, laid, outline, None)) => Some((laid, outline, None)),
            Some((clip, part, _, _, Some(text))) => {
                let shapes = self.title_shapes(env, sheet_id, picture);
                self.typed_shape(&shapes, clip, &text).map(|s| {
                    let (laid, outline) = self.typed_laid(env, &s, part, picture);
                    (laid, outline, Some(shapes))
                })
            }
        };
        if let Some(h) = &self.title_grab.held
            && matches!(h.hold, Hold::Zoom | Hold::Stretch(_))
        {
            let zoom = crate::panels::viewer::placing::zoom_text(h.now.scale());
            egui::Tooltip::always_open(
                ui.ctx().clone(),
                ui.layer_id(),
                resp.id,
                egui::PopupAnchor::Pointer,
            )
            .gap(12.0)
            .show(|ui| ui.add(egui::Label::new(zoom).extend()));
        }
        let preview = self.sync_title_preview(env, sheet_id);
        let TitleBegin {
            shapes, pointer, ..
        } = begin;
        match typing {
            Some((laid, outline, fresh)) => {
                let shapes = fresh.unwrap_or(shapes);
                self.paint_title_controls(ui, picture, &shapes, pointer, Some(outline));
                if let Some(t) = &self.title_grab.typing {
                    t.paint(ui, &laid, outline, picture);
                }
            }
            None => self.paint_title_controls(ui, picture, &shapes, pointer, None),
        }
        preview
    }

    fn title_letters_for(
        &mut self,
        env: &TitleEnv<'_>,
        title: &Title,
    ) -> (Vec<vidcut_project::letters::Letters>, (u32, u32)) {
        let fonts = (env.fonts)();
        self.title_grab.sync_fonts(fonts.clone());
        let size = env.project.map_or((1, 1), |p| (p.width(), p.height()));
        let key = (title.clone(), size);
        let letters = match self.title_grab.letters.get(&key) {
            Some(l) => l.clone(),
            None => {
                let l = bridge::ask().title_letters(&fonts, title, size);
                self.title_grab.letters.insert(key, l.clone());
                l
            }
        };
        (letters, size)
    }

    fn hit_title_text(
        &mut self,
        env: &TitleEnv<'_>,
        shapes: &[Shown],
        picture: Rect,
        p: Pos2,
    ) -> Option<(ClipId, Option<TitlePart>)> {
        for s in shapes {
            if s.title.kind == TitleKind::LowerThird {
                let (letters, size) = self.title_letters_for(env, &s.title);
                let frame = (size.0 as f32, size.1 as f32);
                if letters.iter().any(|b| inside_line(b, picture, frame, p)) || s.inside(p) {
                    let part = pick_part(&letters, picture, frame, p).unwrap_or(TitlePart::Lower);
                    return Some((s.clip, Some(part)));
                }
            } else if s.inside(p) {
                return Some((s.clip, None));
            }
        }
        None
    }

    fn typed_laid(
        &mut self,
        env: &TitleEnv<'_>,
        s: &Shown,
        part: Option<TitlePart>,
        picture: Rect,
    ) -> (Laid, [Pos2; 4]) {
        let (letters, size) = self.title_letters_for(env, &s.title);
        let (w, h) = (size.0 as f32, size.1 as f32);
        let run = s.run;
        let drop = |b: &vidcut_project::letters::Letters| match run {
            Some(r) => {
                r.top(0, f64::from(h), (b.lift.into(), b.travel.into())) as f32 - b.top as f32
            }
            None => 0.0,
        };
        if let Some(part) = part {
            let picked: Vec<vidcut_project::letters::Letters> =
                letters.into_iter().filter(|b| b.part == part).collect();
            let outline = picked
                .first()
                .and_then(|b| line_outline(b, picture, (w, h)))
                .inspect(|&box4| {
                    self.title_grab.typed_outline = Some(box4);
                })
                .or(self.title_grab.typed_outline)
                .unwrap_or(s.corners);
            let along = s.title.align().fraction() as f32;
            let home = [
                outline[0].lerp(outline[1], along),
                outline[3].lerp(outline[2], along),
            ];
            return (Laid::new(&picked, picture, (w, h), drop, home), outline);
        }
        let tall = (s.title.text_fraction(size.1) * s.title.scale()[1]) as f32 * picture.height();
        let home = [
            s.pivot - vec2(0.0, tall / 2.0),
            s.pivot + vec2(0.0, tall / 2.0),
        ];
        (Laid::new(&letters, picture, (w, h), drop, home), s.corners)
    }

    pub(crate) fn type_title_text(
        &mut self,
        env: &TitleEnv<'_>,
        sheet_id: &SheetId,
    ) -> Result<ClipId, String> {
        let p = env.project.ok_or("Open a project first")?;
        if env.viewer != vidcut_commands::ViewerMode::Timeline {
            return Err("The viewer does not show the timeline".into());
        }
        let shown: Vec<(ClipId, Title)> = showing(p, sheet_id, env.at)
            .into_iter()
            .map(|(c, t)| (c.id, t))
            .collect();
        let (id, title) = env
            .selected_clips
            .iter()
            .find_map(|id| shown.iter().find(|(s, _)| *s == id))
            .or(shown.first())
            .cloned()
            .ok_or("No title at the playhead")?;
        self.picture_grab.tool = None;
        self.title_grab.selected = Some(id);
        self.title_grab.typed_outline = None;
        self.title_grab.typing = Some(if title.kind == TitleKind::LowerThird {
            let part = if vidcut_project::rich::plain(&title.text).contains('\n') {
                TitlePart::Upper
            } else {
                TitlePart::Lower
            };
            Typing::line(id, part, None)
        } else {
            Typing::new(id, None)
        });
        Ok(id)
    }

    pub(crate) fn stop_title_text(&mut self) -> Option<Vec<String>> {
        let g = &mut self.title_grab;
        g.typed_shown = None;
        g.typed_outline = None;
        g.typing.take().map(|t| t.passed())
    }

    fn typed_title(&self) -> Option<ClipId> {
        self.title_grab.typing.as_ref().map(|t| t.clip)
    }

    fn typed_shape(&mut self, shapes: &[Shown], clip: ClipId, text: &str) -> Option<Shown> {
        let g = &mut self.title_grab;
        match shapes.iter().find(|s| s.clip == clip) {
            Some(s) => {
                g.typed_shown = Some(s.clone());
                Some(s.clone())
            }
            None if vidcut_project::rich::plain(text).trim().is_empty() => {
                let mut s = g.typed_shown.clone().filter(|s| s.clip == clip)?;
                s.title.text = text.to_string();
                Some(s)
            }
            None => None,
        }
    }

    pub(crate) fn typing_title_text(&self) -> bool {
        self.title_grab.typing.is_some()
    }

    fn paint_title_controls(
        &self,
        ui: &egui::Ui,
        picture: Rect,
        shapes: &[Shown],
        pointer: Option<Pos2>,
        typed_outline: Option<[Pos2; 4]>,
    ) {
        let painter = ui.painter_at(picture);
        let accent = crate::controls::theme::colors().accent;
        let selected = self.title_grab.selected;
        let held = self.title_grab.held.as_ref();
        let typed = self.typed_title();
        for s in shapes {
            let chosen = Some(s.clip) == selected;
            let hovered = pointer.is_some_and(|p| s.near(p));
            let typing = Some(s.clip) == typed;
            if !chosen && !hovered && !typing {
                continue;
            }
            let stroke = if typing {
                Stroke::new(1.0, Color32::WHITE)
            } else {
                Stroke::new(if chosen { 1.5 } else { 1.0 }, accent)
            };
            let corners = if typing {
                typed_outline.unwrap_or(s.corners)
            } else {
                s.corners
            };
            for i in 0..4 {
                painter.line_segment([corners[i], corners[(i + 1) % 4]], stroke);
            }
            if s.title.kind != TitleKind::Scroll && !typing {
                for c in s.corners {
                    painter.rect_filled(
                        Rect::from_center_size(c, Vec2::splat(GRAB * 1.4)),
                        1.0,
                        accent,
                    );
                }
                for side in Side::ALL {
                    painter.circle_filled(s.side(side), GRAB * 0.7, accent);
                }
                painter.line_segment([s.side(Side::Top), s.turn_at], stroke);
                painter.circle_filled(s.turn_at, GRAB * 0.9, accent);
            }
        }
        if let Some(hd) = held {
            let guide = Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 140));
            if let Some(x) = hd.guides.0 {
                let gx = picture.min.x + x as f32 * picture.width();
                painter.line_segment([pos2(gx, picture.min.y), pos2(gx, picture.max.y)], guide);
            }
            if let Some(y) = hd.guides.1 {
                let gy = picture.min.y + y as f32 * picture.height();
                painter.line_segment([pos2(picture.min.x, gy), pos2(picture.max.x, gy)], guide);
            }
        }
    }
}

fn changed(held: &Held, at: i64) -> Option<Request> {
    let (a, b) = (&held.title, &held.now);
    let mut change = TitlesChange::default();
    if a.position != b.position {
        change.position = Some(b.place().to_vec());
    }
    if a.zoom != b.zoom {
        change.zoom = Some(OneOrMany::Many(b.scale().to_vec()));
    }
    if a.rotation != b.rotation {
        change.rotation = Some(b.turn());
    }
    if change == TitlesChange::default() {
        return None;
    }
    Some(Request::Picture(PictureCommand::TitlesSet {
        clip: ClipRef::Id(held.clip),
        at: Some(TimeSpec::Frames(at)),
        change: Box::new(change),
    }))
}

#[cfg(test)]
mod tests {
    use super::{line_outline, pick_part};
    use eframe::egui::{Pos2, Rect, pos2};
    use vidcut_project::letters::{Letter, Letters};
    use vidcut_project::model::TitlePart;

    fn block(part: TitlePart, x: [f32; 2], y: [f32; 2]) -> Letters {
        Letters {
            part,
            letters: vec![Letter {
                at: 0,
                x,
                y,
                rtl: false,
            }],
            pivot: [50.0, (y[0] + y[1]) / 2.0],
            stretch: 1.0,
            turn: 0.0,
            top: y[0] as i32,
            height: (y[1] - y[0]) as u32,
            lift: 0.0,
            travel: 0.0,
        }
    }

    #[test]
    fn pick_part_chooses_clicked_lower_third_line() {
        let picture = Rect::from_min_max(Pos2::ZERO, pos2(200.0, 200.0));
        let lines = vec![
            block(TitlePart::Lower, [20.0, 120.0], [135.0, 175.0]),
            block(TitlePart::Upper, [20.0, 100.0], [100.0, 140.0]),
        ];
        assert_eq!(
            pick_part(&lines, picture, (200.0, 200.0), pos2(50.0, 110.0)),
            Some(TitlePart::Upper)
        );
        assert_eq!(
            pick_part(&lines, picture, (200.0, 200.0), pos2(50.0, 165.0)),
            Some(TitlePart::Lower)
        );
        assert_eq!(
            pick_part(&lines, picture, (200.0, 200.0), pos2(50.0, 136.0)),
            Some(TitlePart::Upper)
        );
        assert_eq!(
            pick_part(&lines, picture, (200.0, 200.0), pos2(50.0, 139.0)),
            Some(TitlePart::Lower)
        );
    }

    #[test]
    fn line_outline_stretches_about_the_line_pivot() {
        let picture = Rect::from_min_max(Pos2::ZERO, pos2(200.0, 200.0));
        let mut line = block(TitlePart::Upper, [40.0, 60.0], [100.0, 140.0]);
        line.stretch = 2.0;
        let corners = line_outline(&line, picture, (200.0, 200.0)).unwrap();
        assert_eq!(
            corners,
            [
                pos2(30.0, 100.0),
                pos2(70.0, 100.0),
                pos2(70.0, 140.0),
                pos2(30.0, 140.0),
            ]
        );
    }
}
