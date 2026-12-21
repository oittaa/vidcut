use std::f64::consts::PI;
use std::time::Duration;
use vidcut_project::model::SheetId;

use eframe::egui::{self, Color32, Painter, Stroke, pos2};
use vidcut_project::model::{Project, TrackSlot};

use super::geometry::{Rows, Scale};
use crate::controls::theme;
use vidcut_project::lookup;

const IDLE: f64 = 3.0;
const BOB: f64 = 1.0;
const BOBS: f64 = 2.0;
const STROBE: f64 = 1.2;
const STROBES: f64 = 3.0;
const RISE: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Smart {
    pub(super) at: i64,
    pub(super) ok: bool,
    pub(super) lift: f32,
    pub(super) flash: f32,
}

impl Smart {
    pub(super) fn still(p: &Project, sheet_id: &SheetId, at: i64) -> Self {
        Self {
            at,
            ok: lookup::edit_has_handles(p, sheet_id, at),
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
pub(super) struct Idle {
    key: Option<(i64, i64, u64)>,
    since: f64,
}

impl Idle {
    pub(super) fn smart(
        &mut self,
        ctx: &egui::Context,
        p: &Project,
        sheet_id: &SheetId,
        at: i64,
        playhead: i64,
    ) -> Smart {
        let (now, busy, shown) = ctx.input(|i| {
            let v = i.viewport();
            let shown = v.minimized != Some(true) && v.occluded != Some(true);
            (i.time, !i.events.is_empty() || i.pointer.any_down(), shown)
        });
        if !shown {
            self.key = None;
            return Smart::still(p, sheet_id, at);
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
            ..Smart::still(p, sheet_id, at)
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

pub(super) fn mark(painter: &Painter, x: f32, bottom: f32, s: &Smart) {
    let tip = bottom - RISE * s.lift;
    let points = vec![
        pos2(x, tip),
        pos2(x - 5.0, tip - 7.0),
        pos2(x + 5.0, tip - 7.0),
    ];
    painter.add(egui::Shape::convex_polygon(points, s.color(), Stroke::NONE));
}

pub(super) fn flash(
    painter: &Painter,
    p: &Project,
    sheet_id: &SheetId,
    rows: &Rows,
    scale: &Scale,
    s: &Smart,
) {
    let Some(main) = p.tracks(sheet_id).id_of_slot(TrackSlot::MAIN) else {
        return;
    };
    let Some(row) = rows.get_track(main).filter(|_| s.flash > 0.0) else {
        return;
    };
    let x = scale.xf(s.at);
    let color = s.color();
    for (width, alpha) in [(14.0, 0.3), (7.0, 0.45), (3.0, 1.0)] {
        let stroke = Stroke::new(width, color.gamma_multiply(alpha * s.flash));
        painter.vline(x, row.rect.rect.y_range(), stroke);
    }
}
