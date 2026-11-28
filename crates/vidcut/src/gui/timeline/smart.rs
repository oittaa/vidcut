use std::f64::consts::PI;
use std::time::Duration;

use eframe::egui::{self, Color32, Painter, Stroke, pos2};
use vidcut_core::model::Project;
use vidcut_core::ops::{self, MAIN};

use super::geometry::{Rows, Scale};
use crate::gui::theme;

const IDLE: f64 = 3.0;
const BOB: f64 = 1.0;
const BOBS: f64 = 2.0;
const STROBE: f64 = 1.2;
const STROBES: f64 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Smart {
    pub at: i64,
    pub ok: bool,
    pub lift: f32,
    pub flash: f32,
}

impl Smart {
    pub fn still(p: &Project, at: i64) -> Self {
        Self {
            at,
            ok: ops::edit_has_handles(p, at),
            lift: 0.0,
            flash: 0.0,
        }
    }

    fn color(&self) -> Color32 {
        match self.ok {
            true => theme::colors().ok,
            false => theme::colors().error,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Idle {
    key: Option<(i64, i64, u64)>,
    since: f64,
}

impl Idle {
    pub fn smart(&mut self, ctx: &egui::Context, p: &Project, at: i64, playhead: i64) -> Smart {
        let (now, busy, shown) = ctx.input(|i| {
            let v = i.viewport();
            let shown = v.minimized != Some(true) && v.occluded != Some(true);
            (i.time, !i.events.is_empty() || i.pointer.any_down(), shown)
        });
        if !shown {
            self.key = None;
            return Smart::still(p, at);
        }
        let key = Some((at, playhead, p.rev));
        if busy || self.key != key {
            *self = Self { key, since: now };
        }
        let t = now - self.since - IDLE;
        if t < 0.0 {
            ctx.request_repaint_after(Duration::from_secs_f64(-t));
        } else if t < BOB + STROBE {
            ctx.request_repaint();
        }
        let (lift, flash) = motion(t);
        Smart {
            lift,
            flash,
            ..Smart::still(p, at)
        }
    }
}

fn motion(t: f64) -> (f32, f32) {
    if t < 0.0 || t >= BOB + STROBE {
        return (0.0, 0.0);
    }
    if t < BOB {
        let u = t / BOB;
        return (((PI * BOBS * u).sin().abs() * (1.0 - 0.5 * u)) as f32, 0.0);
    }
    let u = (t - BOB) / STROBE;
    (0.0, (PI * STROBES * u).sin().powi(2) as f32)
}

pub fn mark(painter: &Painter, x: f32, bottom: f32, compact: bool, s: &Smart) {
    let (w, h, shoulder, cut, bar, rise) = match compact {
        true => (5.5, 11.0, 5.0, 1.5, 2.0, 3.0),
        false => (7.0, 14.0, 6.0, 2.0, 2.5, 4.0),
    };
    let x = x.round();
    let tip = (bottom - 1.0 - rise * s.lift).round();
    let top = tip - h;
    let pin = vec![
        pos2(x, tip),
        pos2(x - w, tip - shoulder),
        pos2(x - w, top + cut),
        pos2(x - w + cut, top),
        pos2(x + w - cut, top),
        pos2(x + w, top + cut),
        pos2(x + w, tip - shoulder),
    ];
    let c = theme::colors();
    let color = s.color();
    let halo = Stroke::new(4.5, c.panel_dark);
    painter.add(egui::Shape::closed_line(pin.clone(), halo));
    if s.flash > 0.0 {
        let glow = Stroke::new(9.0, color.gamma_multiply(0.45 * s.flash));
        painter.add(egui::Shape::closed_line(pin.clone(), glow));
    }
    let edge = Stroke::new(1.5, c.text);
    painter.add(egui::Shape::convex_polygon(pin, color, edge));
    if !s.ok {
        let y = top + (h - shoulder) * 0.5 + 1.0;
        let ends = [pos2(x - w + 3.0, y), pos2(x + w - 3.0, y)];
        painter.line_segment(ends, Stroke::new(bar, c.panel_dark));
    }
}

pub fn flash(painter: &Painter, rows: &Rows, scale: &Scale, s: &Smart) {
    let Some(row) = rows.get(MAIN).filter(|_| s.flash > 0.0) else {
        return;
    };
    let x = scale.xf(s.at);
    let color = s.color();
    for (width, alpha) in [(14.0, 0.3), (7.0, 0.45), (3.0, 1.0)] {
        let stroke = Stroke::new(width, color.gamma_multiply(alpha * s.flash));
        painter.vline(x, row.rect.rect.y_range(), stroke);
    }
}
