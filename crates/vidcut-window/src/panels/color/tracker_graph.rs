use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui, Vec2};
use egui_phosphor::regular as icon;
use vidcut_commands::{ColorCommand, Request, WindowCommand};
use vidcut_project::model::SheetId;
use vidcut_project::model::{Grade, GradeWindow, WindowTrack};
use vidcut_project::time::TimeSpec;

use super::magic_mask::{clip_frames, ruler};
use crate::controls::number::slider;
use crate::controls::theme;
use crate::panels::color::window_tracker::TrackerPalette;
use vidcut_project::lookup::grade::GradeOf;

pub(crate) const COLORS: [Color32; 5] = [
    Color32::from_rgb(230, 95, 95),
    Color32::from_rgb(95, 200, 115),
    Color32::from_rgb(85, 150, 240),
    Color32::from_rgb(230, 200, 75),
    Color32::from_rgb(185, 115, 230),
];
const NAMES: [&str; 4] = ["Pan", "Tilt", "Zoom", "Rotate"];
const GRAPH: f32 = 90.0;
const SLIDER: f32 = 28.0;
const LEAST_WIDTH: f32 = 120.0;
const MOST: f32 = crate::bridge::TRACKER_SCALE_MOST as f32;
const PARTS: i64 = 4;
const LEAST_RANGE: f64 = 0.02;
const KEY: f32 = 4.0;
const PICKED: f32 = 2.0;
const CURVE: f32 = 1.5;
const BACK: Color32 = Color32::from_rgb(24, 25, 28);
const MIDDLE: Color32 = Color32::from_rgb(64, 64, 68);
const BOX: Color32 = Color32::from_rgb(210, 210, 210);

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Boxed {
    on: (GradeOf, u32, usize),
    corners: [[f64; 2]; 2],
}

impl Boxed {
    fn holds(&self, [f, v]: [f64; 2]) -> bool {
        let [[f0, v0], [f1, v1]] = self.corners;
        (f0.min(f1)..=f0.max(f1)).contains(&f) && (v0.min(v1)..=v0.max(v1)).contains(&v)
    }

    fn frames(&self) -> (i64, i64) {
        let [[f0, _], [f1, _]] = self.corners;
        (f0.min(f1).ceil() as i64, f0.max(f1).floor() as i64)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackerOption {
    Reset,
    Clear,
    DeleteKey,
}

pub(crate) fn readings(m: &[f64; 9]) -> [f64; 4] {
    let [a, b, x, c, d, y, ..] = *m;
    [x, y, (a.hypot(c) + b.hypot(d)) / 2.0, (c - b).atan2(a + d)]
}

fn units(m: &[f64; 9], height: f64) -> [f64; 4] {
    let [x, y, zoom, turn] = readings(m);
    [x / height, y / height, zoom - 1.0, turn]
}

fn ends(t: &WindowTrack) -> (i64, i64) {
    (t.first, t.first + t.matrices.len() as i64 - 1)
}

fn range(t: &WindowTrack, height: f64) -> f64 {
    let all = t.matrices.iter().flatten().flat_map(|m| units(m, height));
    all.map(f64::abs).fold(LEAST_RANGE, f64::max)
}

fn picked(t: &WindowTrack, boxed: &Boxed, height: f64) -> Option<[i64; 2]> {
    let ((a, b), (f0, f1)) = (ends(t), boxed.frames());
    let hit = |f: &i64| {
        let m = t.at(*f);
        m.is_some_and(|m| {
            units(&m, height)
                .iter()
                .any(|v| boxed.holds([*f as f64, *v]))
        })
    };
    let mut hits = (f0.max(a)..=f1.min(b)).filter(hit);
    let first = hits.next()?;
    Some([first, hits.next_back().unwrap_or(first)])
}

fn window(grade: &Grade, n: u32, i: usize) -> Option<&GradeWindow> {
    grade.node(n).and_then(|d| d.windows.get(i))
}

struct View {
    rect: Rect,
    lo: i64,
    count: f64,
    scale: f64,
}

impl View {
    fn x(&self, f: f64) -> f32 {
        let part = (f - self.lo as f64) / self.count;
        self.rect.left() + part as f32 * self.rect.width()
    }

    fn y(&self, v: f64) -> f32 {
        self.rect.center().y - (v * self.scale) as f32 * self.rect.height() / 2.0
    }

    fn at(&self, p: Pos2) -> [f64; 2] {
        let part = f64::from((p.x - self.rect.left()) / self.rect.width());
        let up = f64::from((self.rect.center().y - p.y) / (self.rect.height() / 2.0));
        [self.lo as f64 + part * self.count, up / self.scale]
    }
}

pub(crate) fn tracker_options(
    ui: &mut Ui,
    (has, boxed, keyed): (bool, bool, bool),
) -> Option<TrackerOption> {
    let mut out = None;
    ui.menu_button(icon::DOTS_THREE, |ui| {
        for (text, act, on) in [
            (
                "Reset Track Data on Active Window",
                TrackerOption::Reset,
                has,
            ),
            ("Clear Selected Track Data", TrackerOption::Clear, boxed),
            ("Delete Keyframe", TrackerOption::DeleteKey, keyed),
        ] {
            if ui.add_enabled(on, egui::Button::new(text)).clicked() {
                out = Some(act);
                ui.close();
            }
        }
    });
    out
}

fn grade_timeline_target(of: &GradeOf) -> Option<vidcut_commands::GradeTimelineTarget> {
    match of {
        GradeOf::Clip(id, layer) => Some(vidcut_commands::GradeTimelineTarget {
            clip: Some(vidcut_commands::ClipRef::Id(*id)),
            layer: (*layer > 1).then_some(*layer),
            timeline: false,
        }),
        GradeOf::Group(..) => None,
        GradeOf::Timeline => Some(vidcut_commands::GradeTimelineTarget {
            timeline: true,
            ..Default::default()
        }),
    }
}

impl TrackerPalette {
    fn picked_range(
        &self,
        height: f64,
        grade: &Grade,
        window_index: usize,
        (of, n): (&GradeOf, u32),
    ) -> Option<[i64; 2]> {
        let boxed = (self.boxed.as_ref()).filter(|b| b.on == (of.clone(), n, window_index))?;
        let track = window(grade, n, window_index)?.track.as_ref()?;
        picked(track, boxed, height)
    }

    pub(crate) fn state(
        &self,
        height: f64,
        grade: &Grade,
        window_index: usize,
        (of, n, frame): (&GradeOf, u32, i64),
    ) -> (bool, bool, bool) {
        let w = window(grade, n, window_index);
        let open = grade.node(n).is_some_and(|d| !d.locked) && w.is_some();
        let has = w.is_some_and(|w| w.track.is_some() || !w.moves.is_empty());
        let keyed = w.is_some_and(|w| w.moves.iter().any(|m| m.frame == frame));
        let boxed = self
            .picked_range(height, grade, window_index, (of, n))
            .is_some();
        (open && has, open && boxed, open && keyed)
    }

    pub(crate) fn option_act(
        &mut self,
        height: f64,
        window_index: usize,
        position: i64,
        (of, grade): (&GradeOf, &Grade),
        n: u32,
        act: TrackerOption,
    ) -> Option<Request> {
        let target = grade_timeline_target(of)?;
        let req = match act {
            TrackerOption::Reset => Request::Color(ColorCommand::GradeWindowTrackClear {
                target,
                node: n,
                window: window_index,
                frames: None,
            }),
            TrackerOption::Clear => {
                let frames = self.picked_range(height, grade, window_index, (of, n))?;
                self.boxed = None;
                Request::Color(ColorCommand::GradeWindowTrackClear {
                    target,
                    node: n,
                    window: window_index,
                    frames: Some(frames),
                })
            }
            TrackerOption::DeleteKey => Request::Color(ColorCommand::GradeWindowMoveRemove {
                target,
                node: n,
                window: window_index,
                at: Some(TimeSpec::Frames(position)),
            }),
        };
        Some(req)
    }

    pub(crate) fn graph(
        &mut self,
        ui: &mut Ui,
        project: Option<&vidcut_project::model::Project>,
        sheet_id: &SheetId,
        grade: &Grade,
        window_index: usize,
        (of, n, frame): (&GradeOf, u32, i64),
    ) -> Option<Request> {
        let p = project?;
        let c = of.clip().and_then(|id| p.clip(sheet_id, id))?;
        let w = window(grade, n, window_index);
        let track = w.and_then(|w| w.track.as_ref());
        let keys: Vec<i64> = w.map_or(Vec::new(), |w| w.moves.iter().map(|m| m.frame).collect());
        let height = p.frame_size()[1];
        let now = (track.and_then(|t| t.at(frame))).map_or([0.0; 4], |m| readings(&m));
        ui.horizontal(|ui| {
            for (k, (name, v)) in NAMES.iter().zip(now).enumerate() {
                let text = match k {
                    0 | 1 => format!("{name} {v:.2}"),
                    _ => format!("{name} {v:.3}"),
                };
                ui.label(RichText::new(text).color(COLORS[k]));
            }
        });
        let on = (of.clone(), n, window_index);
        if self.boxed.as_ref().is_some_and(|b| b.on != on) {
            self.boxed = None;
        }
        let (lo, hi) = clip_frames(c);
        let (lo, hi) = track
            .map(ends)
            .map_or((lo, hi), |(a, b)| (lo.min(a), hi.max(b)));
        let all = (hi - lo + 1).max(1);
        let shown = ((all as f32 / self.wide).ceil() as i64).clamp(1, all);
        let first = (frame - shown / 2).clamp(lo, (hi - shown + 1).max(lo));
        let width = (ui.available_width() - SLIDER).max(LEAST_WIDTH);
        let mut seek = None;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                let span = (first, first + shown - 1);
                let (rule, to) = ruler(ui, width, (p, &c), span, (frame, PARTS, 0.0));
                seek = to;
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(width, GRAPH), Sense::click_and_drag());
                let view = View {
                    rect,
                    lo: first,
                    count: shown as f64,
                    scale: f64::from(self.tall) / track.map_or(1.0, |t| range(t, height)),
                };
                let painter = ui.painter();
                for f in keys.iter().filter(|f| (span.0..=span.1).contains(*f)) {
                    let at = Pos2::new(view.x(*f as f64), rule.center().y);
                    crate::controls::keyframe::diamond(painter, at, KEY, theme::KEY_ON);
                }
                let origin = ui.input(|i| i.pointer.press_origin());
                if resp.drag_started() {
                    self.from = origin.map(|o| view.at(o));
                }
                if resp.dragged()
                    && let (Some(from), Some(to)) = (self.from, resp.interact_pointer_pos())
                {
                    let corners = [from, view.at(to)];
                    self.boxed = Some(Boxed {
                        on: on.clone(),
                        corners,
                    });
                }
                if resp.drag_stopped() {
                    self.from = None;
                }
                if resp.clicked() {
                    self.boxed = None;
                }
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, 0.0, BACK);
                painter.hline(rect.x_range(), rect.center().y, Stroke::new(1.0, MIDDLE));
                if let Some(t) = track {
                    let (a, b) = ends(t);
                    let frames = span.0.max(a)..=span.1.min(b);
                    let values: Vec<(i64, [f64; 4])> = frames
                        .filter_map(|f| Some((f, units(&t.at(f)?, height))))
                        .collect();
                    for (k, color) in COLORS.iter().take(NAMES.len()).enumerate() {
                        let line = (values.iter())
                            .map(|(f, v)| Pos2::new(view.x(*f as f64), view.y(v[k])))
                            .collect();
                        painter.add(Shape::line(line, Stroke::new(CURVE, *color)));
                    }
                    if let Some(boxed) = &self.boxed {
                        for (f, v) in &values {
                            for u in v.iter().filter(|u| boxed.holds([*f as f64, **u])) {
                                let at = Pos2::new(view.x(*f as f64), view.y(*u));
                                painter.circle_filled(at, PICKED, BOX);
                            }
                        }
                    }
                }
                if let Some(boxed) = &self.boxed {
                    let [a, b] = boxed.corners;
                    let corner = |[f, v]: [f64; 2]| Pos2::new(view.x(f), view.y(v));
                    let line = Stroke::new(1.0, BOX);
                    let shape = Rect::from_two_pos(corner(a), corner(b));
                    painter.rect_stroke(shape, 0.0, line, egui::StrokeKind::Inside);
                }
                if (span.0..=span.1).contains(&frame) {
                    let x = view.x(frame as f64);
                    painter.vline(
                        x,
                        rect.y_range(),
                        Stroke::new(1.0, theme::colors().playhead),
                    );
                }
            });
            ui.scope(|ui| {
                ui.spacing_mut().slider_width = GRAPH;
                let tall = slider(&mut self.tall, 1.0..=MOST)
                    .vertical()
                    .logarithmic(true)
                    .show_value(false);
                ui.add(tall).on_hover_text("Curve Height");
            });
        });
        ui.scope(|ui| {
            ui.spacing_mut().slider_width = width;
            let wide = slider(&mut self.wide, 1.0..=MOST)
                .logarithmic(true)
                .show_value(false);
            ui.add(wide).on_hover_text("Time Zoom");
        });
        seek.and_then(|f| super::magic_mask::time_of(p, sheet_id, of, f))
            .map(|t| {
                Request::Window(WindowCommand::PlayerSeek {
                    at: TimeSpec::Frames(t),
                    viewer: None,
                    fast: false,
                })
            })
    }
}
