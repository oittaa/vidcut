use std::time::Duration;

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Shape, Stroke, pos2, vec2};
use vidcut_base::lru::Lru;
use vidcut_commands::{JobKind, LoudnessSet, MediaCommand, Request, SoundCommand};
use vidcut_project::loudness::{HISTORY_POINTS, HistoryView, STEPS_PER_SECOND};
use vidcut_project::loudness_curves::{BusCurves, CurveSpan, Reach};
use vidcut_project::model::{Bus, BusId, Project, SheetId, TimelineId};
use vidcut_project::time::{RangeEnd, RangeSpec, Rational, TimeSpec};

use crate::bridge::Snapshot;
use crate::controls::loudness::{Scale as Loudness, integrated_color, loudness_scale};
use crate::controls::theme::{self, dim};

pub(crate) const ROW_HEIGHT: f32 = 104.0;

const MOMENTARY: Color32 = Color32::from_rgb(60, 190, 170);

const SHORT: Color32 = Color32::from_rgb(120, 140, 255);

const TILE_GROUPS: usize = 256;

const DRAWN_KEPT: usize = 64;

const NEXT_POINT: Duration = Duration::from_millis(250);

pub(super) type Drawn = Lru<Drawing, Vec<Shape>, DRAWN_KEPT>;

type Spans = Vec<(f32, CurveSpan)>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Drawing {
    written: u64,
    timeline: TimelineId,
    bus: BusId,
    shown: [bool; 3],
    tile: Tile,
    height: u32,
    levels: [u64; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Tile {
    step: u64,
    first: usize,
    group: usize,
}

impl Tile {
    fn seen(left: f64, width: f32, step: f64) -> impl Iterator<Item = Self> {
        let group = (1.0 / step).ceil().max(1.0) as usize;
        let points = TILE_GROUPS * group;
        let end = left + f64::from(width) / step;
        let tiles = left.max(0.0) as usize / points..(end.max(0.0) as usize) / points + 1;
        tiles.map(move |k| Self {
            step: step.to_bits(),
            first: k * points,
            group,
        })
    }

    fn range(self) -> std::ops::Range<usize> {
        self.first.saturating_sub(self.group)..self.first + TILE_GROUPS * self.group
    }

    fn spans(self, curves: &BusCurves) -> Spans {
        let range = self.range();
        (range.start..range.end.min(curves.len()))
            .step_by(self.group)
            .map(|k| {
                let end = (k + self.group) as f64 - self.first as f64;
                let x = (end * f64::from_bits(self.step)) as f32;
                (x, curves.over(k, k + self.group))
            })
            .collect()
    }
}

fn curve(
    spans: &[(f32, CurveSpan)],
    of: impl Fn(&CurveSpan) -> Reach,
    y: impl Fn(f32) -> f32,
    width: f32,
    color: impl Fn(f32) -> Color32,
) -> Vec<Shape> {
    let mut shapes = Vec::new();
    let mut line: Vec<Pos2> = Vec::new();
    let mut shade = None;
    let mut end = |line: &mut Vec<Pos2>, shade: Option<Color32>| {
        let points = std::mem::take(line);
        if let Some(color) = shade
            && points.len() > 1
        {
            shapes.push(Shape::line(points, Stroke::new(width, color)));
        }
    };
    for (x, span) in spans {
        let Some((low, high)) = of(span).ends() else {
            end(&mut line, shade.take());
            continue;
        };
        let last = line.last().map(|p| p.y);
        let from_high = last.is_some_and(|l| (l - y(high)).abs() < (l - y(low)).abs());
        let ends = if from_high { [high, low] } else { [low, high] };
        for lufs in &ends[usize::from(low == high)..] {
            let now = color(*lufs);
            if shade != Some(now) {
                let joint = line.last().copied();
                end(&mut line, shade.replace(now));
                line.extend(joint);
            }
            line.push(pos2(*x, y(*lufs)));
        }
    }
    end(&mut line, shade);
    shapes
}

fn drawing(spans: &Spans, key: &Drawing, scale: &Loudness, target: f64) -> Vec<Shape> {
    let height = f32::from_bits(key.height);
    let y = |lufs: f32| (1.0 - scale.height(f64::from(lufs))) * height;
    let [integrated, momentary, short] = key.shown;
    let mut shapes = Vec::new();
    if short {
        shapes.extend(curve(spans, |s| s.short, y, 1.0, |_| SHORT));
    }
    if momentary {
        shapes.extend(curve(spans, |s| s.momentary, y, 1.0, |_| MOMENTARY));
    }
    if integrated {
        let color = |lufs: f32| integrated_color(Some(f64::from(lufs) - target));
        shapes.extend(curve(spans, |s| s.integrated, y, 3.0, color));
    }
    shapes
}

fn kept_frames(fps: Rational) -> i64 {
    let seconds = HISTORY_POINTS as f64 / f64::from(STEPS_PER_SECOND);
    (seconds * fps.as_f64()).floor() as i64
}

fn set(change: LoudnessSet) -> Request {
    Request::Sound(SoundCommand::LoudnessSet(change))
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn loudness_row(
        &mut self,
        snap: &Snapshot,
        sheet_id: &SheetId,
        playhead: i64,
        ui: &mut egui::Ui,
    ) -> Vec<Request> {
        let Some(p) = snap.project() else {
            return Vec::new();
        };
        let buses = p.buses();
        let view = snap.loudness_history;
        let Some(bus) = (buses.iter().find(|b| b.id == view.bus)).or(buses.first()) else {
            return Vec::new();
        };
        let rect = ui.max_rect();
        let (header_w, scale, playhead_color) = self.under_rows(rect.left());
        let split = (rect.left() + header_w).min(rect.right());
        let header = Rect::from_min_max(rect.min, pos2(split, rect.bottom()));
        let lane = Rect::from_min_max(pos2(split, rect.top()), rect.max);
        let send = header_ui(ui, header, (p, sheet_id), &buses, bus, view, snap);

        let c = theme::colors();
        ui.interact(lane, ui.scope_id().with("loudness-lane"), Sense::hover());
        let painter = ui.painter_at(lane);
        painter.rect_filled(lane, 0.0, c.panel_dark);
        let (target, span, absolute) = loudness_scale(snap);
        let loudness = Loudness::new(target, span, absolute);
        let inner = lane.shrink2(vec2(0.0, 4.0));
        for lu in loudness.marks() {
            let y = inner.bottom() - loudness.height_of_lu(lu) * inner.height();
            painter.hline(lane.x_range(), y, Stroke::new(1.0, c.line));
            let align = match y < inner.top() + 12.0 {
                true => egui::Align2::LEFT_TOP,
                false => egui::Align2::LEFT_BOTTOM,
            };
            painter.text(
                pos2(lane.left() + 3.0, y),
                align,
                loudness.text_of_lu(lu),
                egui::FontId::proportional(9.0),
                c.text_dim,
            );
        }
        let [low, _, high] = loudness.marks();
        let levels = [target, low, high];
        let frames = p.fps().as_f64() / f64::from(STEPS_PER_SECOND);
        let step = scale.ppf * frames;
        if step > 0.0
            && lane.width() > 0.0
            && let Some(timeline) = sheet_id.timeline()
        {
            let left = scale.frame(lane.left()) / frames;
            let mut tiles: Vec<Drawing> = Vec::new();
            let mut fresh: Vec<(Drawing, Spans)> = Vec::new();
            {
                let readings = snap.loudness.lock().unwrap_or_else(|e| e.into_inner());
                let curves = readings.curves.of(timeline, bus.id.into());
                for tile in Tile::seen(left, lane.width(), step) {
                    let range = tile.range();
                    let Some((curves, written)) =
                        curves.and_then(|c| Some((c, c.last_write(range.start, range.end)?)))
                    else {
                        continue;
                    };
                    let key = Drawing {
                        written,
                        timeline,
                        bus: bus.id,
                        shown: [view.integrated, view.momentary, view.short],
                        tile,
                        height: inner.height().to_bits(),
                        levels: levels.map(f64::to_bits),
                    };
                    if !self.loudness_drawn.contains(&key) {
                        fresh.push((key.clone(), tile.spans(curves)));
                    }
                    tiles.push(key);
                }
            }
            if !fresh.is_empty() {
                ui.ctx().request_repaint_after(NEXT_POINT);
            }
            for (key, spans) in fresh {
                let shapes = drawing(&spans, &key, &loudness, target);
                self.loudness_drawn.insert(key, shapes);
            }
            for key in &tiles {
                let at = vec2(scale.x(key.tile.first as f64 * frames), inner.top());
                let shapes = self.loudness_drawn.get(key).into_iter().flatten();
                painter.extend(shapes.cloned().map(|mut shape| {
                    shape.translate(at);
                    shape
                }));
            }
        }
        let x = scale.x(playhead as f64);
        if lane.x_range().contains(x) {
            painter.vline(x, lane.y_range(), Stroke::new(1.5, playhead_color));
        }
        send
    }
}

fn header_ui(
    ui: &mut egui::Ui,
    rect: Rect,
    (p, sheet_id): (&Project, &SheetId),
    buses: &[Bus],
    bus: &Bus,
    view: HistoryView,
    snap: &Snapshot,
) -> Vec<Request> {
    let mut send = Vec::new();
    let c = theme::colors();
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, c.panel);
    painter.vline(rect.right(), rect.y_range(), Stroke::new(1.0, c.line));
    painter.hline(rect.x_range(), rect.top(), Stroke::new(1.0, c.line));
    let inner = rect.shrink2(vec2(6.0, 4.0));
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.horizontal(|ui| {
        let mut chosen = bus.id;
        egui::ComboBox::from_id_salt("loudness-history-bus")
            .width((inner.width() - 70.0).max(40.0))
            .truncate()
            .selected_text(bus.name.as_str())
            .show_ui(ui, |ui| {
                for b in buses {
                    ui.selectable_value(&mut chosen, b.id, b.name.as_str());
                }
            });
        if chosen != bus.id {
            send.push(set(LoudnessSet {
                history_bus: Some(chosen),
                ..Default::default()
            }));
        }
        let end = p.end(sheet_id).min(kept_frames(p.fps()));
        let busy = (snap.jobs.iter()).any(|j| j.kind == JobKind::Analyze && j.finished.is_none());
        let button = egui::Button::new(RichText::new("Analyze").small());
        if ui.add_enabled(end > 0 && !busy, button).clicked() {
            send.push(Request::Media(MediaCommand::AnalyzeLoudness {
                range: Some(RangeSpec {
                    start: TimeSpec::Frames(0),
                    end: RangeEnd::At(TimeSpec::Frames(end)),
                }),
                history: true,
            }));
        }
    });
    let mut toggle = |on: bool, name: &str, color: Color32, change: LoudnessSet| {
        let text = match on {
            true => RichText::new(name).color(color),
            false => dim(name),
        };
        if ui.selectable_label(on, text.small()).clicked() {
            send.push(set(change));
        }
    };
    let integrated = LoudnessSet {
        integrated: Some(!view.integrated),
        ..Default::default()
    };
    toggle(view.integrated, "Integrated", c.text, integrated);
    let momentary = LoudnessSet {
        momentary: Some(!view.momentary),
        ..Default::default()
    };
    toggle(view.momentary, "Momentary", MOMENTARY, momentary);
    let short = LoudnessSet {
        short: Some(!view.short),
        ..Default::default()
    };
    toggle(view.short, "Short Term", SHORT, short);
    send
}
