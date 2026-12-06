use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Painter, Rect, Stroke, Vec2, pos2};
use serde_json::json;
use vidcut_core::lru::Lru;
use vidcut_core::model::{Clip, Project, TrackFormat, TrackKind};
use vidcut_core::render::{Heard, SampleSource, sample_source};
use vidcut_core::request::Page;

use super::geometry::{Hit, Rows, Scale, clips_in, hit_rows, sound_band, volume_target};
use super::{Layout, Workspace, ZOOM, paint};
use crate::gui::theme;
use crate::live::PlayerId;
use crate::threads::Work;

const SAMPLE_WINDOWS_KEPT: usize = 128;
const BLOCK: i64 = 1024;
const SAMPLE_PX: f64 = 16.0;
const POINTS_LEAST: f64 = 4.0;
const POINT: f32 = 2.5;
const GRAB: f32 = 6.0;
const SENT_FOR: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Block {
    path: PathBuf,
    stream: u32,
    heard: Heard,
    format: TrackFormat,
    origin: u64,
    rate: u32,
    at: i64,
    len: i64,
}

impl Block {
    fn of(s: &SampleSource, at: i64) -> Self {
        Self {
            path: s.path.clone(),
            stream: s.stream,
            heard: s.heard.clone(),
            format: s.format,
            origin: s.origin.to_bits(),
            rate: s.rate,
            at,
            len: BLOCK,
        }
    }
}

type Read = Option<Arc<Vec<Vec<f32>>>>;

#[derive(Debug)]
pub struct SampleWindows {
    kept: Lru<Block, Read, SAMPLE_WINDOWS_KEPT>,
    loading: Option<Block>,
    sender: Sender<(Block, Read)>,
    results: Receiver<(Block, Read)>,
}

impl Default for SampleWindows {
    fn default() -> Self {
        let (sender, results) = channel();
        Self {
            kept: Lru::new(),
            loading: None,
            sender,
            results,
        }
    }
}

impl SampleWindows {
    fn take_loaded(&mut self) {
        while let Ok((block, read)) = self.results.try_recv() {
            if self.loading.as_ref() == Some(&block) {
                self.loading = None;
            }
            self.kept.insert(block, read);
        }
    }

    fn block(&mut self, ctx: &egui::Context, s: &SampleSource, at: i64) -> Read {
        let key = Block::of(s, at);
        if let Some(read) = self.kept.get(&key) {
            return read.clone();
        }
        if self.loading.is_some() {
            return None;
        }
        self.loading = Some(key.clone());
        let (source, sender, ctx) = (s.clone(), self.sender.clone(), ctx.clone());
        let started = crate::threads::spawn("vidcut-samples", Work::Interactive, move || {
            let read = vidcut_av::waveform::samples(&source, at, BLOCK as usize);
            let _ = sender.send((key, read.ok().map(Arc::new)));
            ctx.request_repaint();
        });
        if started.is_err() {
            self.loading = None;
        }
        None
    }

    fn window(
        &mut self,
        ctx: &egui::Context,
        s: &SampleSource,
        (from, to): (i64, i64),
    ) -> Option<Vec<Vec<f32>>> {
        let mut lanes = vec![Vec::new(); s.format.channels()];
        let mut at = from.div_euclid(BLOCK) * BLOCK;
        let mut whole = true;
        while at < to {
            match self.block(ctx, s, at) {
                Some(read) => {
                    let (a, z) = (
                        (from.max(at) - at) as usize,
                        (to.min(at + BLOCK) - at) as usize,
                    );
                    for (lane, values) in lanes.iter_mut().zip(read.iter()) {
                        lane.extend_from_slice(&values[a.min(values.len())..z.min(values.len())]);
                    }
                }
                None => whole = false,
            }
            at += BLOCK;
        }
        whole.then_some(lanes)
    }
}

#[derive(Debug, Clone)]
pub struct SampleDrag {
    clip: String,
    channel: u16,
    line: bool,
    last: (i64, f32),
    shift: i64,
    span: (i64, i64),
    values: BTreeMap<i64, f32>,
}

impl SampleDrag {
    fn reach(&mut self, at: i64, v: f32) {
        if !self.line {
            self.values = BTreeMap::from([(self.last.0, v)]);
            return;
        }
        let at = at.clamp(self.span.0, self.span.1 - 1);
        let (from, was) = self.last;
        let steps = (at - from).abs();
        for k in 0..=steps {
            let w = if steps == 0 {
                1.0
            } else {
                k as f32 / steps as f32
            };
            self.values
                .insert(from + k * (at - from).signum(), was + (v - was) * w);
        }
        self.last = (at, v);
    }
}

#[derive(Debug)]
pub struct Shown {
    clip: String,
    shift: i64,
    from: i64,
    lanes: Vec<Vec<f32>>,
}

#[derive(Debug)]
pub struct SampleView {
    per_frame: f64,
    shown: Vec<Shown>,
    drag: Option<SampleDrag>,
}

impl SampleView {
    pub(super) fn of(&self, clip: &str) -> Option<&Shown> {
        self.shown.iter().find(|s| s.clip == clip)
    }
}

fn per_frame(p: &Project) -> f64 {
    f64::from(p.settings.sample_rate) / p.fps().as_f64()
}

fn half(lane: Rect) -> f32 {
    (lane.height() / 2.0 - 1.0).max(1.0)
}

fn y_of(lane: Rect, v: f32) -> f32 {
    lane.center().y - v.clamp(-1.0, 1.0) * half(lane)
}

fn value_at(lane: Rect, y: f32) -> f32 {
    ((lane.center().y - y) / half(lane)).clamp(-1.0, 1.0)
}

fn sample_at(scale: &Scale, per_frame: f64, x: f32) -> i64 {
    (scale.frame(x) * per_frame).round() as i64
}

fn edits(
    c: &Clip,
    channel: usize,
    drag: Option<&SampleDrag>,
    from: i64,
    len: usize,
) -> Vec<Option<f32>> {
    let mut out = vec![None; len];
    let to = from + len as i64;
    let runs = c
        .audio
        .iter()
        .flat_map(|a| a.samples.iter())
        .flat_map(|r| r.iter());
    for r in runs.filter(|r| usize::from(r.channel) == channel) {
        let (a, b) = (r.at.max(from), (r.at + r.values.len() as i64).min(to));
        for i in a..b {
            out[(i - from) as usize] = Some(r.values[(i - r.at) as usize]);
        }
    }
    let drawn = drag.filter(|d| d.clip == c.id && usize::from(d.channel) == channel);
    for (&i, &v) in drawn.iter().flat_map(|d| d.values.range(from..to)) {
        out[(i - from) as usize] = Some(v);
    }
    out
}

pub(super) fn paint_lane(
    painter: &Painter,
    lane: Rect,
    scale: &Scale,
    c: &Clip,
    view: &SampleView,
    k: usize,
) -> bool {
    let Some(shown) = view.of(&c.id) else {
        return false;
    };
    let Some(source) = shown.lanes.get(k).filter(|l| !l.is_empty()) else {
        return false;
    };
    let visible = painter.clip_rect().intersect(lane);
    if visible.width() <= 0.0 {
        return true;
    }
    let colors = theme::colors();
    painter.hline(
        visible.x_range(),
        lane.center().y,
        Stroke::new(1.0, colors.text_dim.gamma_multiply(0.6)),
    );
    let edited = edits(c, k, view.drag.as_ref(), shown.from, source.len());
    let x_of = |j: usize| scale.x((shown.from + j as i64 - shown.shift) as f64 / view.per_frame);
    let points: Vec<_> = (source.iter().zip(&edited).enumerate())
        .map(|(j, (s, e))| pos2(x_of(j), y_of(lane, e.unwrap_or(*s))))
        .collect();
    painter.add(egui::Shape::line(
        points.clone(),
        Stroke::new(1.0, theme::WAVEFORM),
    ));
    for (j, (s, e)) in source.iter().zip(&edited).enumerate() {
        if e.is_some() {
            painter.circle_filled(pos2(x_of(j), y_of(lane, *s)), POINT, colors.panel_dark);
        }
    }
    for q in points {
        painter.circle_filled(q, POINT, theme::WAVEFORM);
    }
    true
}

impl Workspace {
    pub(crate) fn most_ppf(&self) -> f64 {
        match self
            .project()
            .filter(|_| self.effects_page.page == Page::Audio)
        {
            Some(p) => (SAMPLE_PX * per_frame(p)).max(*ZOOM.end()),
            None => *ZOOM.end(),
        }
    }

    pub(super) fn fine_scale(&mut self, content: Rect, playhead: f64, ppf: f64) -> Scale {
        let fixed = self.timeline.options.fixed_playhead;
        let x = match fixed {
            true => self.fixed_x(content),
            false => content.left(),
        };
        let at = playhead.floor() as i64;
        let shown = |view: f64| {
            let s = Scale::anchored(x, view, ppf);
            (at as f64) < s.frame(content.right()) && ((at + 1) as f64) > s.frame(content.left())
        };
        let entered = self.timeline.fine_seen.is_none();
        let moved = self.timeline.fine_seen != Some(at);
        if fixed && (entered || self.snap.timeline.playing) {
            self.timeline.scroll = playhead;
        } else if moved && !shown(self.timeline.scroll) {
            self.timeline.scroll = match fixed {
                true => playhead,
                false => (playhead - f64::from(content.width()) / ppf * 0.05).max(0.0),
            };
        }
        self.timeline.fine_seen = Some(at);
        Scale::anchored(x, self.timeline.scroll, ppf)
    }

    pub(super) fn fine_scroll(&mut self, by: f64, end: i64, now: Instant) {
        let to = (self.timeline.scroll + by).clamp(0.0, end.max(0) as f64);
        self.timeline.scroll = to;
        if !self.timeline.options.fixed_playhead {
            return;
        }
        let at = to.floor() as i64;
        if at != self.drawn_playhead() {
            self.seek(PlayerId::Timeline, at, true);
        }
        self.timeline.swipe = Some((at as f64, now));
    }

    pub(super) fn sample_view(
        &mut self,
        ctx: &egui::Context,
        p: &Project,
        rows: &Rows,
        scale: &Scale,
    ) -> Option<SampleView> {
        if let Some((rev, since, _)) = &self.timeline.sample_sent
            && (p.rev != *rev || since.elapsed() > SENT_FOR)
        {
            self.timeline.sample_sent = None;
        }
        let per_frame = per_frame(p);
        if self.effects_page.page != Page::Audio
            || !self.timeline.options.waveforms
            || scale.ppf / per_frame < POINTS_LEAST
        {
            self.timeline.sample_drag = None;
            return None;
        }
        let area = rows.area;
        let (a, b) = scale.visible(area.left(), area.right());
        let s0 = sample_at(scale, per_frame, area.left()) - 1;
        let s1 = sample_at(scale, per_frame, area.right()) + 2;
        let abs = |f: i64| p.fps().frame_to_sample(f, p.settings.sample_rate);
        let missing = self.snap.missing.clone();
        let windows = &mut self.timeline.samples;
        windows.take_loaded();
        let mut shown = Vec::new();
        let seen = (rows.rows.iter())
            .filter(|r| r.rect.rect.bottom() > area.top() && r.rect.rect.top() < area.bottom());
        for row in seen {
            let Some(t) = p.track(&row.track).filter(|t| t.kind == TrackKind::Audio) else {
                continue;
            };
            for c in &t.clips[clips_in(t, a - 1, b + 1)] {
                let held = match (c.audio.as_ref(), p.media(&c.media)) {
                    (Some(au), Some(m))
                        if !m.removed && !c.is_offline() && !missing.contains(&m.id) =>
                    {
                        m.info.heard(au)
                    }
                    _ => continue,
                };
                let Some(s) = sample_source(p, &c.id) else {
                    continue;
                };
                let from = (s0.max(abs(c.start)) + s.shift).max(0);
                let to = s1.min(abs(c.end())) + s.shift;
                if to <= from {
                    continue;
                }
                let Some(mut lanes) = windows.window(ctx, &s, (from, to)) else {
                    continue;
                };
                for (k, lane) in lanes.iter_mut().enumerate() {
                    if held.len() != 1 && held.get(k).is_none() {
                        lane.clear();
                    }
                }
                shown.push(Shown {
                    clip: c.id.clone(),
                    shift: s.shift,
                    from,
                    lanes,
                });
            }
        }
        let drag = (self.timeline.sample_drag.clone())
            .or_else(|| self.timeline.sample_sent.as_ref().map(|s| s.2.clone()));
        if self.timeline.sample_sent.is_some() {
            ctx.request_repaint_after(SENT_FOR);
        }
        Some(SampleView {
            per_frame,
            shown,
            drag,
        })
    }

    fn waves(&self, p: &Project, rows: &Rows, scale: &Scale, clip: &str) -> Option<(Rect, usize)> {
        let (ti, ci) = p.find_clip(clip)?;
        let (t, c) = (&p.tracks[ti], &p.tracks[ti].clips[ci]);
        let audio = sound_band(&rows.get(&t.id)?.rect, scale, c)?;
        let waves = paint::wave_band(audio, c, self.wave_look());
        Some((waves, t.format.channels().max(1)))
    }

    pub(crate) fn sample_pointer(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        layout: &Layout,
        view: Option<&SampleView>,
    ) -> bool {
        let (rows, scale) = (&layout.lower, &layout.lower_scale);
        let per_frame = per_frame(p);
        if let Some(mut d) = self.timeline.sample_drag.take() {
            let lane = (self.waves(p, rows, scale, &d.clip))
                .map(|(waves, n)| paint::lane_rect(waves, n, usize::from(d.channel)));
            if let (Some(now), Some(lane)) = (ui.input(|i| i.pointer.latest_pos()), lane) {
                d.reach(
                    sample_at(scale, per_frame, now.x) + d.shift,
                    value_at(lane, now.y),
                );
            }
            ui.ctx().set_cursor_icon(match d.line {
                true => egui::CursorIcon::Crosshair,
                false => egui::CursorIcon::ResizeVertical,
            });
            if resp.drag_stopped() || !ui.input(|i| i.pointer.any_down()) {
                if let Some((&at, _)) = d.values.first_key_value() {
                    let values: Vec<f32> = d.values.values().copied().collect();
                    self.send(
                        "clip.samples",
                        json!({ "clip": d.clip, "channel": d.channel, "at": at, "values": values }),
                    );
                    self.timeline.sample_sent = Some((p.rev, Instant::now(), d));
                }
            } else {
                self.timeline.sample_drag = Some(d);
            }
            return true;
        }
        if !resp.drag_started() {
            return false;
        }
        let (Some(view), Some(press)) = (view, ui.input(|i| i.pointer.press_origin())) else {
            return false;
        };
        let Some(row) = rows.at(press.y) else {
            return false;
        };
        let Some(t) = p.track(&row.track).filter(|t| t.kind == TrackKind::Audio) else {
            return false;
        };
        if t.locked
            || t.muted
            || self.fade_on(p, rows, scale, press, false).is_some()
            || volume_target(t, scale, &row.rect, press, &self.timeline.keys).is_some()
        {
            return false;
        }
        let Hit::Clip(id) = hit_rows(p, rows, scale, press).1 else {
            return false;
        };
        let (Some(c), Some(shown)) = (p.clip(&id), view.of(&id)) else {
            return false;
        };
        if c.audio.as_ref().is_none_or(|a| a.muted) {
            return false;
        }
        let Some((waves, n)) = self.waves(p, rows, scale, &id) else {
            return false;
        };
        let k = ((press.y - waves.top()) / (waves.height() / n as f32)).floor();
        let k = (k.max(0.0) as usize).min(n - 1);
        let lane = paint::lane_rect(waves, n, k);
        let Some(source) = shown
            .lanes
            .get(k)
            .filter(|l| !l.is_empty() && lane.height() >= 4.0)
        else {
            return false;
        };
        let abs = |f: i64| p.fps().frame_to_sample(f, p.settings.sample_rate);
        let span = (
            (abs(c.start) + shown.shift).max(0),
            abs(c.end()) + shown.shift,
        );
        let at = sample_at(scale, per_frame, press.x) + shown.shift;
        let Some(&from) = usize::try_from(at - shown.from)
            .ok()
            .and_then(|j| source.get(j))
            .filter(|_| (span.0..span.1).contains(&at))
        else {
            return false;
        };
        let was = edits(c, k, None, at, 1)[0].unwrap_or(from);
        let moved = ui
            .input(|i| i.pointer.latest_pos())
            .map_or(Vec2::ZERO, |q| q - press);
        let line = moved.x.abs() > moved.y.abs();
        if !line && (press.y - y_of(lane, was)).abs() > GRAB {
            return false;
        }
        let first = if line { value_at(lane, press.y) } else { was };
        self.timeline.sample_drag = Some(SampleDrag {
            clip: id,
            channel: k as u16,
            line,
            last: (at, first),
            shift: shown.shift,
            span,
            values: BTreeMap::from([(at, first)]),
        });
        true
    }
}
