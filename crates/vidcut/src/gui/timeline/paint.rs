use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use eframe::egui::layers::ShapeIdx;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Mesh, Painter, Pos2, Rangef, Rect, Shape, Stroke,
    StrokeKind, pos2, vec2,
};
use eframe::emath::GuiRounding;
use vidcut_av::waveform::Waveform;
use vidcut_core::model::{
    Clip, Media, MediaPool, Project, Speed, TrackKind, TrackView, Transition,
};
use vidcut_core::ops;
use vidcut_core::otio::transitions::place;
use vidcut_core::render_cache::Part;
use vidcut_core::request::ClipView;
use vidcut_core::time::Rational;

use super::geometry::{
    Bands, FADE_HANDLE, KEY_GRAB, Rows, Scale, TrackRect, VOLUME_BAND, band, chosen_on, covered,
    curve_y, elastic_close, elastic_strip, fade_handle, fade_point, fade_span, fade_y,
    handle_point, key_point, layer_row, sound_band, sound_of, sound_only, speed_keyframes,
    speed_labels, speed_strip, volume_y,
};
use super::gesture::{Preview, Target};
use crate::gui::pool::elide;
use crate::gui::theme;
use crate::gui::tiles::{self, TileKey, Tiles};
use crate::live::Picked;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub names: bool,
    pub durations: bool,
    pub status: bool,
    pub speed_keyframes: bool,
    pub clip_view: ClipView,
    pub waveforms: bool,
    pub wave: Wave,
    pub below: bool,
    pub target: bool,
    pub fades: bool,
    pub lanes: bool,
    pub layers: bool,
    pub volume: bool,
    pub elastic: bool,
    pub flags: u16,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wave {
    pub centered: bool,
    pub full: bool,
    pub borders: bool,
    pub zoom: f32,
    pub style: vidcut_core::request::WaveformStyle,
    pub bg: Option<Color32>,
}

impl Default for Wave {
    fn default() -> Self {
        Self {
            centered: true,
            full: true,
            borders: false,
            zoom: 1.0,
            style: vidcut_core::request::WaveformStyle::Spectral,
            bg: None,
        }
    }
}

const NAME_BAND: f32 = 15.0;

pub struct Assets<'a> {
    pub waveforms: &'a HashMap<String, Arc<Waveform>>,
    pub tiles: Option<&'a Tiles>,
    pub missing: &'a HashSet<String>,
    pub transcribed: &'a HashSet<String>,
    pub pool: &'a MediaPool,
    pub titles: &'a HashMap<String, egui::TextureId>,
    pub keys: &'a [(String, i64)],
    pub audio_trim: &'a [String],
    pub sync: bool,
    pub pointer: Option<Pos2>,
    pub fading: Option<&'a str>,
    pub elastic_view: Option<&'a str>,
    pub hovered_media: Option<&'a str>,
}

pub const PULSE: f64 = 1.0;
pub const PULSE_STEP: std::time::Duration = std::time::Duration::from_millis(40);

pub fn pulse(time: f64) -> f32 {
    (0.66 + 0.06 * (time * std::f64::consts::TAU / PULSE).cos()) as f32
}

fn placed<'a>(
    p: &Project,
    t: TrackView<'a>,
    (a, b): (i64, i64),
) -> impl Iterator<Item = (i64, &'a Transition)> {
    (t.head.transitions.iter())
        .filter_map(move |x| Some((place(p, t, x)?, x)))
        .filter(move |(at, x)| at + x.after >= a && at - x.before <= b)
}

pub fn marker_color(name: &str) -> Color32 {
    match name {
        "red" => Color32::from_rgb(220, 70, 60),
        "green" => Color32::from_rgb(90, 190, 90),
        "yellow" => Color32::from_rgb(230, 200, 60),
        "purple" => Color32::from_rgb(160, 100, 220),
        "cyan" => Color32::from_rgb(80, 200, 210),
        "pink" => Color32::from_rgb(230, 120, 180),
        "fuchsia" => Color32::from_rgb(200, 70, 200),
        "rose" => Color32::from_rgb(230, 110, 130),
        "lavender" => Color32::from_rgb(170, 150, 230),
        "sky" => Color32::from_rgb(120, 190, 240),
        "mint" => Color32::from_rgb(120, 220, 170),
        "lemon" => Color32::from_rgb(240, 240, 120),
        "sand" => Color32::from_rgb(210, 180, 130),
        "cocoa" => Color32::from_rgb(150, 100, 70),
        "cream" => Color32::from_rgb(240, 230, 200),
        _ => Color32::from_rgb(80, 140, 230),
    }
}

fn darker(c: Color32, k: f32) -> Color32 {
    let f = |v: u8| (v as f32 * k).round() as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

fn ink_on(fill: Color32) -> Color32 {
    let luma = 0.299 * fill.r() as f32 + 0.587 * fill.g() as f32 + 0.114 * fill.b() as f32;
    match luma > 140.0 {
        true => Color32::from_gray(16),
        false => Color32::WHITE,
    }
}

fn step(scale: &Scale, fps: f64, min_px: f64) -> f64 {
    let px_per_s = scale.ppf * fps;
    for s in [
        1.0 / fps,
        2.0 / fps,
        5.0 / fps,
        10.0 / fps,
        0.5,
        1.0,
        2.0,
        5.0,
        10.0,
        15.0,
        30.0,
        60.0,
        120.0,
        300.0,
        600.0,
        1800.0,
        3600.0,
    ] {
        if s * px_per_s >= min_px {
            return s;
        }
    }
    7200.0
}

const CACHE_LINE: f32 = 3.0;
const TO_CACHE: Color32 = Color32::from_rgb(225, 60, 60);
const CACHED: Color32 = Color32::from_rgb(60, 130, 235);
const HATCH: f32 = 5.0;
const HATCH_UNDER: f32 = 0.35;

pub fn cache_line(painter: &Painter, rect: Rect, scale: &Scale, line: &[Part]) {
    let band = egui::Rangef::new(rect.bottom() - CACHE_LINE, rect.bottom());
    let (a, b) = scale.visible(rect.left(), rect.right());
    let span = |from: i64, to: i64| {
        let x0 = scale.xf(from).max(rect.left());
        let x1 = scale.xf(to).min(rect.right());
        (x1 > x0).then(|| Rect::from_x_y_ranges(x0..=x1, band))
    };
    for p in line
        .iter()
        .filter(|p| p.start < b && p.start + p.frames > a)
    {
        if let Some(r) = span(p.start, p.start + p.frames) {
            hatch(painter, r, scale.xf(0));
        }
        for &(from, to) in &p.cached {
            if let Some(r) = span(from, to) {
                painter.rect_filled(r, CornerRadius::ZERO, CACHED);
            }
        }
    }
}

pub fn export_bar(painter: &Painter, rect: Rect, scale: &Scale, a: i64, done: i64, paused: bool) {
    if done <= 0 {
        return;
    }
    let band = egui::Rangef::new(rect.bottom() - CACHE_LINE, rect.bottom());
    let x0 = scale.xf(a).max(rect.left());
    let x1 = scale.xf(a + done).min(rect.right());
    if x1 <= x0 {
        return;
    }
    let color = match paused {
        true => Color32::from_rgb(230, 175, 55),
        false => theme::colors().accent,
    };
    painter.rect_filled(
        Rect::from_x_y_ranges(x0..=x1, band),
        CornerRadius::ZERO,
        color,
    );
}

fn hatch_mesh(r: Rect, phase: f32) -> egui::Mesh {
    let h = r.height();
    let start = phase + ((r.left() - h - phase) / HATCH).floor() * HATCH;
    let mut mesh = egui::Mesh::default();
    if !(r.width() > 0.0
        && h > 0.0
        && start.is_finite()
        && r.right().is_finite()
        && start < r.right())
    {
        return mesh;
    }
    let count = ((r.right() - start) / HATCH).ceil() as usize + 1;
    mesh.vertices.reserve(count * 4);
    mesh.indices.reserve(count * 6);
    let mut k = start;
    while k < r.right() {
        let base = mesh.vertices.len() as u32;
        mesh.colored_vertex(pos2(k + h, r.top()), TO_CACHE);
        mesh.colored_vertex(pos2(k + 2.0 + h, r.top()), TO_CACHE);
        mesh.colored_vertex(pos2(k + 2.0, r.bottom()), TO_CACHE);
        mesh.colored_vertex(pos2(k, r.bottom()), TO_CACHE);
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
        k += HATCH;
    }
    mesh
}

fn hatch(painter: &Painter, r: Rect, phase: f32) {
    painter.rect_filled(r, CornerRadius::ZERO, TO_CACHE.gamma_multiply(HATCH_UNDER));
    let mesh = hatch_mesh(r, phase);
    if !mesh.is_empty() {
        painter.with_clip_rect(r).add(egui::Shape::mesh(mesh));
    }
}

pub fn cache_reasons(rect: Rect, scale: &Scale, line: &[Part], pos: Pos2) -> Option<String> {
    let near = (rect.bottom() - 2.0 * CACHE_LINE..=rect.bottom() + 1.0).contains(&pos.y);
    if !near || !rect.x_range().contains(pos.x) {
        return None;
    }
    let frame = scale.under(pos.x);
    let p = line.iter().find(|p| p.holds(frame))?;
    let why = crate::live::stats::reason_names(&p.reasons);
    Some(match p.has(frame) {
        true => format!("Cached: {}", why.join(", ")),
        false => why.join(", "),
    })
}

pub(crate) fn preview_mark(painter: &Painter, x: f32, top: f32, bottom: f32) {
    let color = theme::colors().clip.lerp_to_gamma(Color32::WHITE, 0.5);
    let stroke = Stroke::new(1.5, color);
    painter.line_segment([pos2(x, top), pos2(x, bottom)], stroke);
    for y in [top, bottom] {
        painter.line_segment([pos2(x - 3.0, y), pos2(x + 3.0, y)], stroke);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn ruler(
    painter: &Painter,
    rect: Rect,
    scale: &Scale,
    p: &Project,
    smart: Option<&super::smart::Smart>,
    preview: Option<i64>,
    compact: bool,
) {
    profiling::function_scope!();
    painter.rect_filled(rect, CornerRadius::ZERO, theme::colors().panel_dark);
    let fps = p.fps();
    let f = fps.as_f64();
    let s = step(scale, f, if compact { 110.0 } else { 90.0 });
    let (a, b) = scale.visible(rect.left(), rect.right());
    let first = ((a.max(0) as f64 / f) / s).floor() * s;
    let mut t = first;
    while t * f <= b as f64 {
        let frame = (t * f).round() as i64;
        let x = scale.xf(frame);
        if x >= rect.left() - 1.0 {
            painter.line_segment(
                [pos2(x, rect.bottom() - 5.0), pos2(x, rect.bottom())],
                Stroke::new(1.0, theme::colors().text_dim),
            );
            painter.text(
                pos2(x + 3.0, rect.top() + 1.0),
                Align2::LEFT_TOP,
                p.timecode(frame),
                FontId::monospace(if compact { 9.0 } else { 10.0 }),
                theme::colors().text_dim,
            );
        }
        t += s;
    }
    let colors = theme::colors();
    if p.marks.audio.is_some() {
        for (pair, color, y) in [
            (p.marks.video(), marker_color("blue"), rect.center().y),
            (p.marks.audio(), marker_color("green"), rect.bottom()),
        ] {
            if pair.mark_in.is_none() && pair.mark_out.is_none() {
                continue;
            }
            let x0 = scale.xf(pair.mark_in.unwrap_or(0));
            let x1 = scale.xf(pair.mark_out.unwrap_or(p.end()));
            painter.rect_filled(
                Rect::from_x_y_ranges(x0..=x1, (y - 3.0)..=y),
                CornerRadius::ZERO,
                color,
            );
            for (x, w) in [
                (pair.mark_in.map(|_| x0), 6.0),
                (pair.mark_out.map(|_| x1), -6.0),
            ] {
                if let Some(x) = x {
                    painter.add(egui::Shape::convex_polygon(
                        vec![pos2(x, y - 7.0), pos2(x + w, y), pos2(x, y)],
                        color,
                        Stroke::NONE,
                    ));
                }
            }
        }
    } else if p.marks.mark_in.is_some() || p.marks.mark_out.is_some() {
        let x0 = scale.xf(p.marks.mark_in.unwrap_or(0));
        let x1 = scale.xf(p.marks.mark_out.unwrap_or(p.end()));
        painter.rect_filled(
            Rect::from_x_y_ranges(x0..=x1, (rect.bottom() - 6.0)..=rect.bottom()),
            CornerRadius::ZERO,
            colors.text_dim.gamma_multiply(0.8),
        );
        for (x, left) in [
            (p.marks.mark_in.map(|_| x0), true),
            (p.marks.mark_out.map(|_| x1), false),
        ] {
            if let Some(x) = x {
                let w = if left { 7.0 } else { -7.0 };
                let top = rect.bottom() - super::geometry::MARK_BAND;
                painter.add(egui::Shape::convex_polygon(
                    vec![pos2(x, top), pos2(x + w, top), pos2(x, rect.bottom())],
                    colors.text,
                    Stroke::new(1.5, colors.panel_dark),
                ));
            }
        }
    }
    if let Some(f) = preview {
        let top = rect.bottom() - super::geometry::MARK_BAND;
        preview_mark(painter, scale.xf(f), top, rect.bottom() - 1.0);
    }
    let (w, h, shoulder, tip, dot) = match compact {
        true => (4.0, 11.0, 5.5, 1.5, 1.4),
        false => (5.0, 14.0, 7.0, 2.0, 1.7),
    };
    let base = rect.bottom();
    for k in &p.markers {
        let x = scale.xf(k.at);
        if x < rect.left() - 6.0 || x > rect.right() + 6.0 {
            continue;
        }
        let color = marker_color(&k.color);
        let flag = vec![
            pos2(x - w, base - h),
            pos2(x + w, base - h),
            pos2(x + w, base - shoulder),
            pos2(x, base - tip),
            pos2(x - w, base - shoulder),
        ];
        painter.add(egui::Shape::convex_polygon(
            flag,
            color,
            Stroke::new(1.0, darker(color, 0.55)),
        ));
        if !k.note.is_empty() {
            let y = base - h + (h - shoulder) * 0.65;
            painter.circle_filled(pos2(x, y), dot, Color32::from_white_alpha(240));
        }
    }
    if let Some(s) = smart {
        super::smart::mark(painter, scale.xf(s.at), rect.bottom(), s);
    }
}

#[derive(Clone, Copy)]
pub struct Chosen<'a> {
    pub clips: &'a Picked,
    pub linked: bool,
}

impl Chosen<'_> {
    fn has(&self, p: &Project, c: &Clip) -> bool {
        self.clips.contains(&c.id)
            || (self.linked && !self.clips.is_empty())
                && (c.link.into_iter().flat_map(|link| p.tracks.linked(link)))
                    .any(|(_, o)| self.clips.contains(&o.id))
    }
}

pub fn reach(
    p: &Project,
    t: TrackView<'_>,
    scale: &Scale,
    x: egui::Rangef,
) -> Option<egui::Rangef> {
    let (a, b) = scale.visible(x.min, x.max);
    let rows = t.rows().flat_map(|r| r.within(a, b));
    let sounds = band(p, t, (a, b)).into_iter().map(|x| x.sound);
    let spans = rows.chain(sounds).map(|c| (c.start, c.end()));
    let (from, to) = spans.reduce(|x, y| (x.0.min(y.0), x.1.max(y.1)))?;
    Some(egui::Rangef::new(scale.xf(from) - 1.0, scale.xf(to) + 1.0))
}

fn pixels(scale: f32, (top, bottom): (f32, f32)) -> Option<(f32, f32)> {
    let part = 0.25 / scale;
    let a = (top + part).round_to_pixel_center(scale);
    let b = (bottom - part).round_to_pixel_center(scale);
    (a != b).then(|| (a.min(b), a.max(b)))
}

fn snapped(r: Rangef, scale: f32) -> Rangef {
    Rangef::new(r.min.round_to_pixels(scale), r.max.round_to_pixels(scale))
}

fn upright(
    (mesh, scale, rows): (&mut Mesh, f32, Rangef),
    x: f32,
    span: (f32, f32),
    color: Color32,
) {
    let Some((first, last)) = pixels(scale, span) else {
        return;
    };
    let half = 0.5 / scale;
    let y = Rangef::new(first - half, last + half).intersection(snapped(rows, scale));
    if y.span() > 0.0 {
        let x = snapped(Rangef::new(x, x + 1.0), scale);
        mesh.add_colored_rect(Rect::from_x_y_ranges(x, y), color);
    }
}

fn across(mesh: &mut Mesh, scale: f32, x: Rangef, y: f32, color: Color32) {
    let y = y.round_to_pixel_center(scale);
    let line = Rect::from_x_y_ranges(snapped(x, scale), y - 0.5..=y + 0.5);
    mesh.add_colored_rect(line, color);
}

struct Boxes {
    at: ShapeIdx,
    scale: f32,
    under: Vec<Shape>,
    over: Vec<Shape>,
}

impl Boxes {
    fn on(painter: &Painter) -> Self {
        Self {
            at: painter.add(Shape::Noop),
            scale: painter.pixels_per_point(),
            under: Vec::new(),
            over: Vec::new(),
        }
    }

    fn mesh(&mut self) -> &mut Mesh {
        if !matches!(self.under.last(), Some(Shape::Mesh(_))) {
            self.under.push(Shape::mesh(Mesh::default()));
        }
        match self.under.last_mut() {
            Some(Shape::Mesh(mesh)) => Arc::make_mut(mesh),
            _ => unreachable!("a mesh was added"),
        }
    }

    fn fill(&mut self, r: Rect, corners: CornerRadius, color: Color32) {
        if r.width() >= 2.0 {
            self.under.push(Shape::rect_filled(r, corners, color));
            return;
        }
        let scale = self.scale;
        let mut r = r.round_to_pixels(scale);
        r.max.x = r.max.x.max(r.min.x + 1.0 / scale);
        self.mesh().add_colored_rect(r, color);
    }

    fn across(&mut self, x: Rangef, y: f32, color: Color32) {
        let scale = self.scale;
        across(self.mesh(), scale, x, y, color);
    }

    fn paint(self, painter: &Painter) {
        painter.set(self.at, Shape::Vec(self.under));
        painter.extend(self.over);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn track(
    painter: &Painter,
    tr: &TrackRect,
    scale: &Scale,
    p: &Project,
    t: TrackView<'_>,
    chosen: Chosen<'_>,
    assets: &Assets,
    look: Look,
    bands: &Bands,
) {
    profiling::function_scope!();
    let rect = tr.rect;
    let fill = if look.target {
        theme::colors().track_target
    } else {
        theme::colors().track
    };
    let painter = &painter.with_clip_rect(rect);
    painter.rect_filled(rect, CornerRadius::ZERO, fill);
    let seen = painter.clip_rect();
    let (a, b) = scale.visible(seen.left(), seen.right());
    let fps = p.fps();
    let span = |c: &Clip| (c.start, c.end());
    let picked = |c: &Clip| chosen.has(p, c);
    let mut boxes = Boxes::on(painter);
    if look.layers && t.kind == TrackKind::Audio {
        let drop = layer_row(t, tr, 0).rect;
        painter.rect_filled(drop, CornerRadius::ZERO, darker(fill, 0.85));
        for (k, list) in t.rows().enumerate() {
            let row = layer_row(t, tr, t.layers.len() + 1 - k);
            for c in list.within(a - 1, b + 1) {
                clip(
                    (painter, &mut boxes),
                    &row,
                    scale,
                    p,
                    t,
                    c,
                    (
                        if k == 0 {
                            picked(c)
                        } else {
                            chosen.clips.contains(&c.id)
                        },
                        false,
                    ),
                    assets,
                    look,
                    fps,
                );
            }
        }
        boxes.paint(painter);
        return;
    }
    let shown = t.clips.within(a - 1, b + 1);
    if tr.audio_top > rect.top() && bands.paired {
        let mut sounds: Vec<(TrackView<'_>, &Clip, Option<&Clip>)> = band(p, t, (a - 1, b + 1))
            .into_iter()
            .map(|x| (x.track, x.sound, Some(x.picture)))
            .collect();
        if let Some(under) = bands.alone_under(&t.id).and_then(|id| p.track(id)) {
            let alone = under.clips.within(a - 1, b + 1).iter();
            sounds.extend(alone.filter(|c| sound_only(p, c)).map(|c| (under, c, None)));
        }
        let on = (painter, &mut boxes);
        sound_band_of(on, tr, scale, p, &sounds, assets, look, (a, b));
    }
    for (i, c) in shown.iter().enumerate() {
        let next = shown.get(i + 1);
        if covered(scale, span(c), next.map(span)) && (!picked(c) || next.is_some_and(picked)) {
            continue;
        }
        let opened = assets.audio_trim.contains(&c.id);
        let heard = opened && bands.paired && t.kind == TrackKind::Video;
        let looks = (picked(c), heard && sound_of(p, c).is_some());
        let on = (painter, &mut boxes);
        clip(on, tr, scale, p, t, c, looks, assets, look, fps);
    }
    boxes.paint(painter);
    let mut cuts: Vec<(i64, &Transition)> = placed(p, t, (a, b)).collect();
    cuts.sort_by_key(|&(at, _)| at);
    let reach = |&(at, x): &(i64, &Transition)| (at - x.before, at + x.after);
    for (k, cut) in cuts.iter().enumerate() {
        if !covered(scale, reach(cut), cuts.get(k + 1).map(reach)) {
            transition(painter, tr, scale, cut.0, cut.1);
        }
    }
    for (c, x0, x1) in ops::layers::raised(t, a - 1, b + 1) {
        let part = Rect::from_x_y_ranges(scale.xf(x0)..=scale.xf(x1), rect.y_range());
        let painter = &painter.with_clip_rect(part);
        let mut boxes = Boxes::on(painter);
        clip(
            (painter, &mut boxes),
            tr,
            scale,
            p,
            t,
            c,
            (picked(c), false),
            assets,
            look,
            fps,
        );
        boxes.paint(painter);
    }
    if t.locked {
        let mut x = rect.left() - rect.height();
        while x < rect.right() {
            painter.line_segment(
                [pos2(x, rect.bottom()), pos2(x + rect.height(), rect.top())],
                Stroke::new(1.0, Color32::from_black_alpha(90)),
            );
            x += 8.0;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn sound_band_of(
    (painter, boxes): (&Painter, &mut Boxes),
    tr: &TrackRect,
    scale: &Scale,
    p: &Project,
    sounds: &[(TrackView<'_>, &Clip, Option<&Clip>)],
    assets: &Assets,
    look: Look,
    (a, b): (i64, i64),
) {
    profiling::function_scope!();
    let fps = p.fps();
    let rect = tr.rect;
    for &(track, s, picture) in sounds.iter().filter(|x| x.1.end() >= a && x.1.start <= b) {
        let opened = picture
            .into_iter()
            .chain([s])
            .any(|c| assets.audio_trim.contains(&c.id));
        let tr = &TrackRect {
            rect,
            audio_top: if opened { rect.top() } else { tr.audio_top },
        };
        let how = (false, opened);
        let on = (painter, &mut *boxes);
        sound(on, tr, scale, p, track, s, assets, look, fps, how);
    }
    let ids: HashSet<&str> = sounds.iter().map(|x| x.1.id.as_str()).collect();
    let strip = TrackRect::new(
        Rect::from_min_max(pos2(rect.left(), tr.audio_top), rect.max),
        1.0,
    );
    let mut tracks: Vec<TrackView<'_>> = sounds.iter().map(|x| x.0).collect();
    tracks.sort_by(|x, y| x.id.cmp(&y.id));
    tracks.dedup_by(|x, y| x.id == y.id);
    for at in tracks {
        let shown = |id: &Option<String>| id.as_deref().is_some_and(|id| ids.contains(id));
        for (cut, x) in placed(p, at, (a, b)).filter(|(_, x)| shown(&x.from) || shown(&x.to)) {
            transition(painter, &strip, scale, cut, x);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn sound(
    (painter, boxes): (&Painter, &mut Boxes),
    tr: &TrackRect,
    scale: &Scale,
    p: &Project,
    t: TrackView<'_>,
    c: &Clip,
    assets: &Assets,
    look: Look,
    fps: Rational,
    (line, sound_only): (bool, bool),
) {
    let media = assets.pool.get(c.media.as_str());
    let offline =
        assets.missing.contains(&c.media) || media.is_some_and(|m| m.removed) || c.is_offline();
    let tint = c.shown_color(media).and_then(theme::clip_color);
    let corners = theme::clip_corners();
    if c.is_sound_block() {
        let (x0, x1) = (
            scale.xf(c.start),
            scale.xf(c.end()).max(scale.xf(c.start) + 1.0),
        );
        let block = Rect::from_x_y_ranges(x0..=x1, tr.audio_top..=tr.rect.bottom());
        let fill = clip_fill(c, c.enabled && t.video_enabled, offline, tint);
        boxes.fill(parted(block), corners, fill);
    }
    let Some(audio) = sound_band(tr, scale, c) else {
        return;
    };
    let muted = c.audio.as_ref().is_some_and(|x| x.muted) || t.muted;
    let color = if offline {
        theme::colors().offline
    } else if muted {
        theme::colors().clip_disabled
    } else if let Some(t) = tint {
        let dim = |v: u8| (f32::from(v) * 0.8) as u8;
        Color32::from_rgb(dim(t.r()), dim(t.g()), dim(t.b()))
    } else {
        theme::colors().audio
    };
    let ap = painter.with_clip_rect(tr.rect.intersect(audio.expand(1.0)));
    boxes.fill(parted(audio), corners, color);
    let named = !look.wave.full && !c.video && audio.height() >= NAME_BAND * 2.0;
    let waves = match named {
        true => {
            let line = audio.top() + NAME_BAND;
            boxes.across(audio.x_range(), line, Color32::from_black_alpha(120));
            Rect::from_x_y_ranges(audio.x_range(), line + 1.0..=audio.bottom())
        }
        false => audio,
    };
    if (look.waveforms || sound_only) && !muted && !offline && waves.height() >= 8.0 {
        let held = held_channels(c, media);
        let wave = Wave {
            bg: Some(color),
            ..look.wave
        };
        let on = (painter.clip_rect().intersect(tr.rect), &mut *boxes);
        match look.lanes {
            true => lanes(on, waves, scale, (p, t, c), assets, (fps, wave), &held),
            false => waveform(on, waves, scale, (p, c), assets, (fps, wave), &held),
        }
    }
    let fades = look.fades && line;
    if fades {
        fade_ramps(&ap, audio, scale, c);
    }
    if line && look.volume {
        volume_line((&ap, boxes), audio, scale, c, assets.keys);
    }
    let near = assets.fading == Some(c.id.as_str())
        || assets
            .pointer
            .is_some_and(|q| audio.expand(KEY_GRAB).contains(q));
    if fades && near && !t.locked && audio.height() >= VOLUME_BAND {
        fade_handles(&ap, audio, scale, c);
    }
    if muted && look.status {
        ap.text(
            audio.left_center() + vec2(4.0, 0.0),
            Align2::LEFT_CENTER,
            "muted",
            FontId::proportional(9.0),
            theme::colors().text_dim,
        );
    }
    if look.status
        && let Some(a) = c.audio.as_ref()
    {
        let mut names: Vec<String> = a
            .plugins
            .iter()
            .map(|p| p.display_name().to_string())
            .collect();
        if let Some(e) = &a.effects {
            names.extend(e.names());
        }
        if !names.is_empty() {
            effects_badge(&ap, audio, &names);
        }
    }
    if look.status
        && !c.video
        && (!look.speed_keyframes || speed_strip(tr, scale, c).is_none())
        && let Some(speed) = &c.speed
    {
        speed_badge(&ap, audio, speed);
    }
}

fn clip_fill(c: &Clip, enabled: bool, offline: bool, tint: Option<Color32>) -> Color32 {
    if offline {
        theme::colors().offline
    } else if !enabled {
        theme::colors().clip_disabled
    } else if let Some(t) = tint {
        t
    } else if c.adjustment {
        theme::colors().adjustment
    } else if c.is_generator() {
        theme::colors().generator
    } else if c.compound.is_some() {
        theme::colors().compound
    } else {
        theme::colors().clip
    }
}

#[allow(clippy::too_many_arguments)]
fn clip(
    (painter, boxes): (&Painter, &mut Boxes),
    tr: &TrackRect,
    scale: &Scale,
    p: &Project,
    t: TrackView<'_>,
    c: &Clip,
    (selected, heard): (bool, bool),
    assets: &Assets,
    look: Look,
    fps: Rational,
) {
    let rect = tr.rect;
    let sound_only = (c.audio.is_some() || heard) && assets.audio_trim.contains(&c.id);
    let tr = &TrackRect {
        rect,
        audio_top: if sound_only { rect.top() } else { tr.audio_top },
    };
    let (x0, x1) = (
        scale.xf(c.start),
        scale.xf(c.end()).max(scale.xf(c.start) + 1.0),
    );
    let video = Rect::from_x_y_ranges(x0..=x1, rect.top()..=tr.audio_top - 1.0);
    let row = painter;
    let painter = row.with_clip_rect(rect.intersect(Rect::from_x_y_ranges(
        (x0 - 1.0)..=(x1 + 1.0),
        rect.y_range(),
    )));
    let enabled = c.enabled && t.video_enabled;
    let media = assets.pool.get(c.media.as_str());
    let offline =
        assets.missing.contains(&c.media) || media.is_some_and(|m| m.removed) || c.is_offline();
    let tint = c.shown_color(media).and_then(theme::clip_color);
    let fill = clip_fill(c, enabled, offline, tint);
    let has_picture = c.video && video.height() > 2.0;
    let corners = theme::clip_corners();
    if has_picture {
        boxes.fill(parted(video), corners, fill);
    } else if video.height() > 2.0 {
        boxes.under.push(Shape::rect_stroke(
            video.shrink(1.0),
            corners,
            Stroke::new(1.0, theme::colors().clip_disabled),
            StrokeKind::Inside,
        ));
    }
    let width = x1 - x0;
    let enough_size = match look.clip_view {
        ClipView::ColorStrip => video.height() >= 6.0 && width >= 4.0,
        _ => video.height() >= 24.0 && width > 24.0,
    };
    if look.clip_view != ClipView::None && enabled && !offline && has_picture && enough_size {
        let inner = video.shrink2(vec2(1.0, 1.0));
        match look.clip_view {
            ClipView::Thumbnail => thumbnails(&painter, inner, p, c, assets),
            ClipView::ColorStrip => color_strip(&painter, inner, scale, p, c, assets),
            _ => filmstrip(&painter, inner, scale, p, c, assets),
        }
        if let Some(t) = tint {
            painter.rect_filled(parted(video), corners, t.gamma_multiply(0.35));
        }
        if look.clip_view != ClipView::ColorStrip
            && let Some(tex) = assets.titles.get(c.id.as_str())
        {
            let inner = video.shrink2(vec2(1.0, 1.0));
            let aspect = p.width() as f32 / p.height().max(1) as f32;
            let w = (inner.height() * aspect).min(inner.width());
            painter.with_clip_rect(inner).image(
                *tex,
                Rect::from_min_size(inner.min, vec2(w, inner.height())),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }
    let how = (true, sound_only);
    let on = (row, &mut *boxes);
    sound(on, tr, scale, p, t, c, assets, look, fps, how);
    let controls = (look.elastic && assets.elastic_view == Some(c.id.as_str()))
        .then(|| elastic_strip(tr, scale, c))
        .flatten();
    let strip = look
        .speed_keyframes
        .then(|| speed_strip(tr, scale, c))
        .flatten()
        .or(controls);
    if let Some(strip) = strip {
        let bottom = if c.audio.is_some() {
            rect.bottom()
        } else {
            video.bottom()
        };
        speed_marks(&painter, tr, scale, c, strip, bottom);
    }
    if let Some(strip) = controls {
        let close = elastic_close(strip);
        painter.rect_filled(close, CornerRadius::same(2), theme::colors().clip);
        painter.text(
            close.center(),
            Align2::CENTER_CENTER,
            "×",
            FontId::proportional(12.0),
            Color32::WHITE,
        );
    }
    let keyed = c
        .audio
        .as_ref()
        .is_some_and(|a| a.is_keyed() || a.is_pan_keyed())
        || c.picture.as_ref().is_some_and(|p| p.is_keyed())
        || c.title.as_ref().is_some_and(|t| t.is_keyed());
    if keyed {
        let band = if has_picture { video } else { rect };
        let top = strip.map_or(band.top(), |s| s.bottom());
        let at = pos2(x0.max(painter.clip_rect().left()) + 8.0, top + 8.0);
        let diamond = vec![
            at + vec2(0.0, -3.5),
            at + vec2(3.5, 0.0),
            at + vec2(0.0, 3.5),
            at + vec2(-3.5, 0.0),
        ];
        painter.add(egui::Shape::convex_polygon(
            diamond,
            theme::KEY_ON,
            Stroke::new(1.0, Color32::from_black_alpha(180)),
        ));
    }
    let mut left = x0.max(painter.clip_rect().left()) + if keyed { 12.0 } else { 0.0 };
    let top = strip.map_or(video.top().min(tr.audio_top), |s| s.bottom());
    if look.status
        && width > 30.0
        && let Some(d) = (assets.sync).then(|| ops::linked::offset(p, c)).flatten()
    {
        let galley = painter.layout_no_wrap(
            sync_text(d, fps),
            FontId::proportional(10.0),
            Color32::WHITE,
        );
        let badge =
            Rect::from_min_size(pos2(left + 2.0, top + 2.0), galley.size() + vec2(4.0, 1.0));
        painter.rect_filled(badge, CornerRadius::same(2), theme::colors().error);
        painter.galley(badge.min + vec2(2.0, 0.0), galley, Color32::WHITE);
        left = badge.right();
    }
    let below = look.below && has_picture;
    let mut after_name = x0.max(painter.clip_rect().left()) + 4.0;
    let mut bar = left;
    let mut bar_top = match below {
        true => video.bottom() - 16.0,
        false => top + 2.0,
    };
    let flagged = flag_colors(media, look.flags);
    let flag_room = match flagged.len() {
        0 => 0.0,
        n => FLAG * n as f32 + 4.0,
    };
    if look.names && width > 30.0 {
        let name = p
            .clip_name(c)
            .or_else(|| c.title.as_ref().map(vidcut_core::model::Title::label))
            .or_else(|| {
                c.generator
                    .as_ref()
                    .map(|g| vidcut_core::generators::name(g).to_string())
            })
            .or_else(|| (p.clip_compound(c)).map(|k| vidcut_core::otio::compound_kind(p, k)))
            .unwrap_or_default();
        let told = c.audio.is_some() && assets.transcribed.contains(&c.media);
        let multicam = c.angle.is_some() && p.clip_compound(c).is_some_and(|k| k.multicam);
        let selector = c.takes.is_some();
        let nested =
            (c.compound.as_deref()).is_some_and(|id| vidcut_core::ops::nested::is_nested(p, id));
        let badges =
            f32::from(u8::from(told) + u8::from(multicam) + u8::from(selector) + u8::from(nested));
        let room = x1 - left - 16.0 * badges - flag_room;
        let mut label = elide(&name, ((room - 8.0) / 6.5).max(3.0) as usize);
        if multicam {
            label = format!("{} {label}", egui_phosphor::regular::SQUARES_FOUR);
        }
        if nested {
            label = format!("{} {label}", egui_phosphor::regular::FILM_STRIP);
        }
        if told {
            label = format!("{} {label}", egui_phosphor::regular::CHAT_TEXT);
        }
        if selector {
            label = format!("{} {label}", egui_phosphor::regular::STACK);
        }
        let galley = painter.layout_no_wrap(label, FontId::proportional(11.0), Color32::WHITE);
        let pos = match below {
            true => pos2(left + 4.0, video.bottom() - 3.0 - galley.size().y),
            false => pos2(left + 4.0, top + 2.0),
        };
        let back = Rect::from_min_size(pos - vec2(2.0, 0.0), galley.size() + vec2(4.0, 1.0));
        painter.rect_filled(back, CornerRadius::same(2), Color32::from_black_alpha(110));
        painter.galley(pos, galley, Color32::WHITE);
        bar = back.right();
        bar_top = pos.y;
        if below {
            after_name = bar + 4.0;
        }
    }
    if width > 30.0 {
        let x = (bar + 2.0).min(x1 - flag_room);
        let end = flags(&painter, &flagged, pos2(x, bar_top), x1 - 2.0);
        if let Some(end) = end.filter(|_| below) {
            after_name = after_name.max(end + 4.0);
        }
    }
    if look.durations && width > 70.0 && video.height() > 30.0 {
        let f = fps.as_f64().round().max(1.0) as i64;
        let text = format!("{}:{:02}", c.duration / f, c.duration % f);
        let colors = theme::colors();
        let galley = painter.layout_no_wrap(text, FontId::monospace(10.0), colors.text);
        let at = pos2(after_name, video.bottom() - 3.0 - galley.size().y);
        painter.rect_filled(
            Rect::from_min_size(at, galley.size()).expand2(vec2(3.0, 1.0)),
            CornerRadius::same(3),
            colors.panel_dark.gamma_multiply(0.92),
        );
        painter.galley(at, galley, colors.text);
    }
    if look.status && has_picture {
        effects_badge(&painter, video, &picture_effects(c));
    }
    if look.status
        && has_picture
        && strip.is_none()
        && let Some(speed) = &c.speed
    {
        speed_badge(&painter, video, speed);
    }
    if look.status && width > 40.0 {
        let status = if offline {
            Some(("offline", Color32::WHITE))
        } else {
            (!c.enabled).then_some(("disabled", theme::colors().text_dim))
        };
        let band = if has_picture { Some(video) } else { None };
        if let (Some((text, color)), Some(band)) = (status, band) {
            painter.text(
                band.center(),
                Align2::CENTER_CENTER,
                text,
                FontId::proportional(10.0),
                color,
            );
        }
    }
    let outline = if selected {
        Some(theme::colors().accent)
    } else if !c.media.is_empty() && assets.hovered_media == Some(c.media.as_str()) {
        Some(theme::colors().accent.gamma_multiply(0.85))
    } else {
        None
    };
    if let Some(color) = outline {
        boxes.over.push(Shape::rect_stroke(
            Rect::from_x_y_ranges(x0..=x1, rect.y_range()),
            CornerRadius::same(2),
            Stroke::new(2.0, color),
            StrokeKind::Inside,
        ));
    }
}

fn parted(r: Rect) -> Rect {
    if r.width() >= 2.0 {
        r.shrink2(vec2(0.5, 0.0))
    } else {
        r
    }
}

fn transition(painter: &Painter, tr: &TrackRect, scale: &Scale, at: i64, x: &Transition) {
    let rect = tr.rect;
    let band = rect.top()..=rect.bottom();
    let (x0, x1) = (scale.xf(at - x.before), scale.xf(at + x.after));
    let r = Rect::from_x_y_ranges(
        x0.min(scale.xf(at) - 2.0)..=x1.max(scale.xf(at) + 2.0),
        band,
    );
    if r.height() < 4.0 {
        return;
    }
    let painter = painter.with_clip_rect(rect);
    painter.rect_filled(r, CornerRadius::same(2), Color32::from_white_alpha(70));
    painter.line_segment(
        [r.left_bottom(), r.right_top()],
        Stroke::new(1.0, Color32::from_black_alpha(160)),
    );
    painter.rect_stroke(
        r,
        CornerRadius::same(2),
        Stroke::new(1.0, Color32::from_white_alpha(170)),
        StrokeKind::Inside,
    );
}

fn volume_line(
    (painter, boxes): (&Painter, &mut Boxes),
    band: Rect,
    scale: &Scale,
    c: &Clip,
    chosen: &[(String, i64)],
) {
    let Some(a) = c.audio.as_ref() else {
        return;
    };
    let shadow = Stroke::new(1.0, Color32::from_black_alpha(140));
    let line = Stroke::new(1.0, Color32::from_white_alpha(230));
    if !a.is_keyed() {
        if let Some(y) = volume_y(band, a.gain_db) {
            boxes.across(band.x_range(), y + 1.0, shadow.color);
            boxes.across(band.x_range(), y, line.color);
        }
        return;
    }
    let shown = band.intersect(painter.clip_rect());
    let (x0, x1) = (shown.left().floor(), shown.right().ceil());
    let mut points = Vec::new();
    let mut x = x0;
    while x <= x1 {
        if let Some(y) = curve_y(band, c, scale.frame(x)) {
            points.push(pos2(x, y));
        }
        x += 2.0;
    }
    if points.len() < 2 {
        return;
    }
    let lowered: Vec<Pos2> = points.iter().map(|p| *p + vec2(0.0, 1.0)).collect();
    painter.add(egui::Shape::line(lowered, shadow));
    painter.add(egui::Shape::line(points, line));
    let accent = theme::colors().accent;
    for (i, k) in a.gain_keys.iter().enumerate() {
        let Some(at) = key_point(band, scale, c, k) else {
            continue;
        };
        let picked = chosen_on(chosen, c, k.frame);
        if picked {
            for out in [false, true] {
                if let Some(h) = handle_point(band, scale, c, i, out) {
                    painter.line_segment([at, h], Stroke::new(1.0, accent));
                    painter.circle_filled(h, 2.5, accent);
                }
            }
        }
        let diamond = vec![
            at + vec2(0.0, -4.0),
            at + vec2(4.0, 0.0),
            at + vec2(0.0, 4.0),
            at + vec2(-4.0, 0.0),
        ];
        let fill = if picked { accent } else { Color32::WHITE };
        painter.add(egui::Shape::convex_polygon(
            diamond,
            fill,
            Stroke::new(1.0, Color32::from_black_alpha(180)),
        ));
    }
}

const FLAG: f32 = 9.0;

fn flag_colors(media: Option<&Media>, shown: u16) -> Vec<&'static str> {
    (ops::MARKER_COLORS.iter().enumerate())
        .filter(|(i, c)| {
            shown & (1 << i) != 0 && media.is_some_and(|m| m.flags.iter().any(|f| f == *c))
        })
        .map(|(_, c)| *c)
        .collect()
}

fn flags(painter: &Painter, colors: &[&str], at: Pos2, right: f32) -> Option<f32> {
    let fit = ((right - at.x - 2.0) / FLAG).max(0.0) as usize;
    let colors = &colors[..colors.len().min(fit)];
    if colors.is_empty() {
        return None;
    }
    let back = Rect::from_min_size(at, vec2(FLAG * colors.len() as f32 + 2.0, 13.0));
    painter.rect_filled(back, CornerRadius::same(2), Color32::from_black_alpha(110));
    for (i, c) in colors.iter().enumerate() {
        let pole = at + vec2(2.0 + FLAG * i as f32, 1.0);
        painter.line_segment(
            [pole, pole + vec2(0.0, 11.0)],
            Stroke::new(1.0, Color32::WHITE),
        );
        let cloth = Rect::from_min_size(pole + vec2(1.0, 0.0), vec2(6.0, 6.0));
        painter.rect_filled(cloth, CornerRadius::ZERO, marker_color(c));
    }
    Some(back.right())
}

fn sync_text(d: i64, fps: Rational) -> String {
    let base = fps.timecode_base().max(1);
    let n = d.abs();
    let sign = if d < 0 { '-' } else { '+' };
    format!(
        "{sign}{:02}:{:0w$}",
        n / base,
        n % base,
        w = fps.frame_digits()
    )
}

fn fade_ramps(painter: &Painter, band: Rect, scale: &Scale, c: &Clip) {
    let Some(a) = c.audio.as_ref() else {
        return;
    };
    for (falling, fade) in [(false, a.fade_in), (true, a.fade_out)] {
        let Some(f) = fade else {
            continue;
        };
        let (x0, x1) = fade_span(scale, c, falling);
        if x1 - x0 < 1.0 {
            continue;
        }
        let steps = ((x1 - x0) / 2.0).ceil().clamp(2.0, 400.0) as usize;
        let curve: Vec<Pos2> = (0..=steps)
            .map(|i| {
                let u = i as f64 / steps as f64;
                let x = (x0 + (x1 - x0) * u) as f32;
                pos2(x, fade_y(band, f.along(u, falling)))
            })
            .collect();
        let shade = Color32::from_black_alpha(110);
        for w in curve.windows(2) {
            let r = Rect::from_x_y_ranges(w[0].x..=w[1].x, band.top()..=w[0].y.min(w[1].y));
            painter.rect_filled(r, CornerRadius::ZERO, shade);
        }
        let lowered: Vec<Pos2> = curve.iter().map(|p| *p + vec2(0.0, 1.0)).collect();
        painter.add(egui::Shape::line(
            lowered,
            Stroke::new(1.0, Color32::from_black_alpha(140)),
        ));
        painter.add(egui::Shape::line(
            curve,
            Stroke::new(1.0, Color32::from_white_alpha(230)),
        ));
    }
}

fn fade_handles(painter: &Painter, band: Rect, scale: &Scale, c: &Clip) {
    if band.width() < 4.0 * FADE_HANDLE {
        return;
    }
    let edge = Stroke::new(1.0, Color32::from_black_alpha(180));
    for falling in [false, true] {
        let at = fade_handle(band, scale, c, falling);
        let r = Rect::from_center_size(at, vec2(FADE_HANDLE * 1.5, FADE_HANDLE * 1.5));
        painter.rect_filled(r, CornerRadius::same(1), Color32::WHITE);
        painter.rect_stroke(r, CornerRadius::same(1), edge, StrokeKind::Outside);
        if let Some(q) = fade_point(band, scale, c, falling) {
            painter.circle(q, 3.0, theme::colors().accent, edge);
        }
    }
}

fn picture_effects(c: &Clip) -> Vec<String> {
    let own = c.picture.iter().flat_map(|p| &p.effects);
    let kept = c.effects.iter().flat_map(|e| e.names());
    let mut names: Vec<String> = Vec::new();
    for n in own.map(|e| e.kind().name().to_string()).chain(kept) {
        if !names.contains(&n) {
            names.push(n);
        }
    }
    names
}

fn effects_badge(painter: &Painter, band: Rect, names: &[String]) {
    let right = band.right().min(painter.clip_rect().right());
    let room = right - band.left().max(painter.clip_rect().left()) - 40.0;
    if names.is_empty() || room < 16.0 || band.height() < 13.0 {
        return;
    }
    let names = format!("fx {}", names.join(", "));
    let fits = (room / 5.5) as usize;
    let text = if fits >= 6 {
        elide(&names, fits)
    } else {
        "fx".to_string()
    };
    tag(painter, text, |size| {
        pos2(right - size.x - 4.0, band.bottom() - size.y - 2.0)
    });
}

fn speed_badge(painter: &Painter, band: Rect, speed: &Speed) {
    let right = band.right().min(painter.clip_rect().right());
    if right - band.left().max(painter.clip_rect().left()) < 40.0 || band.height() < 17.0 {
        return;
    }
    let accent = theme::colors().accent;
    let ink = ink_on(accent);
    let galley = painter.layout_no_wrap(speed.label(), FontId::proportional(10.0), ink);
    let pill = Rect::from_min_max(
        pos2(right - 11.0 - galley.size().x, band.top() + 3.0),
        pos2(right - 3.0, band.top() + 16.0),
    );
    painter.rect_filled(
        pill.expand(1.0),
        CornerRadius::same(4),
        Color32::from_black_alpha(120),
    );
    painter.rect_filled(pill, CornerRadius::same(3), accent);
    painter.galley(pill.center() - galley.size() / 2.0, galley, ink);
}

fn speed_marks(
    painter: &Painter,
    tr: &TrackRect,
    scale: &Scale,
    c: &Clip,
    strip: Rect,
    bottom: f32,
) {
    painter.rect_filled(strip, CornerRadius::ZERO, Color32::BLACK);
    let line = Stroke::new(2.0, Color32::WHITE);
    for t in speed_keyframes(c) {
        let x = scale.xf(t);
        painter.line_segment([pos2(x, strip.top()), pos2(x, bottom)], line);
        painter.rect_filled(
            Rect::from_center_size(pos2(x, strip.top() + 4.0), vec2(9.0, 8.0)),
            CornerRadius::same(1),
            Color32::WHITE,
        );
    }
    for l in speed_labels(tr, scale, c) {
        let color = if l.speed > 0.0 {
            Color32::WHITE
        } else {
            theme::colors().text_dim
        };
        let text = format!("{}%", Speed::percent(l.speed));
        for dx in [0.0, 1.0] {
            painter.text(
                l.rect.center() + vec2(dx, 0.0),
                Align2::CENTER_CENTER,
                &text,
                FontId::proportional(12.0),
                color,
            );
        }
    }
}

fn tag(painter: &Painter, text: String, at: impl FnOnce(egui::Vec2) -> Pos2) {
    let galley = painter.layout_no_wrap(text, FontId::proportional(9.0), theme::colors().accent);
    let pos = at(galley.size());
    painter.rect_filled(
        Rect::from_min_size(pos - vec2(2.0, 0.0), galley.size() + vec2(4.0, 1.0)),
        CornerRadius::same(2),
        Color32::from_black_alpha(140),
    );
    painter.galley(pos, galley, theme::colors().accent);
}

struct Strip<'a> {
    media: &'a Media,
    tile_w: f32,
    height: u32,
    width: u32,
}

impl<'a> Strip<'a> {
    fn of(painter: &Painter, rect: Rect, c: &Clip, assets: &Assets<'a>) -> Option<Self> {
        let media = assets.pool.get(c.media.as_str())?;
        let aspect = tiles::media_aspect(media).unwrap_or(16.0 / 9.0);
        let height = tiles::tile_height(rect.height() * painter.ctx().pixels_per_point());
        Some(Self {
            media,
            tile_w: (rect.height() * aspect).max(8.0),
            height,
            width: (height as f32 * aspect).round().max(1.0) as u32,
        })
    }

    fn texture(
        &self,
        p: &Project,
        c: &Clip,
        assets: &Assets,
        frame: i64,
        span: i64,
    ) -> Option<egui::TextureId> {
        let key = TileKey {
            media: c.media.clone(),
            frame,
            height: self.height,
        };
        assets.tiles.and_then(|t| {
            t.want(&key, || t.job(p, self.media, &key, self.width))
                .or_else(|| t.nearest(&c.media, self.height, frame, span))
                .or_else(|| t.nearest_any_height(&c.media, frame))
        })
    }
}

fn thumbnails(painter: &Painter, rect: Rect, p: &Project, c: &Clip, assets: &Assets) {
    let Some(s) = Strip::of(painter, rect, c, assets) else {
        return;
    };
    let pace = c.pace();
    let last = (c.duration - 1).max(0) as f64;
    let both = rect.width() >= s.tile_w * 2.0;
    for (x, edge) in [(rect.left(), 0.0), (rect.right() - s.tile_w, last)] {
        if edge > 0.0 && !both {
            continue;
        }
        let frame = tiles::tile_frame(c.source_in, &pace, edge, c.duration);
        if let Some(texture) = s.texture(p, c, assets, frame, 1) {
            painter.image(
                texture,
                Rect::from_min_size(pos2(x, rect.top()), vec2(s.tile_w, rect.height())),
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::from_white_alpha(225),
            );
        }
    }
}

fn color_strip(
    painter: &Painter,
    rect: Rect,
    scale: &Scale,
    p: &Project,
    c: &Clip,
    assets: &Assets,
) {
    if let Some(tiles) = assets.tiles
        && let Some(media) = assets.pool.get(c.media.as_str())
        && let Some(strip) = tiles.color_strip(p, media)
    {
        let clip_rect = painter.clip_rect().intersect(rect);
        let step = 3.0f32;
        let mut x = rect.left().max(clip_rect.left());
        let right = rect.right().min(clip_rect.right());
        let pace = c.pace();
        while x < right {
            let x_end = (x + step).min(right);
            let t_frame = (scale.frame(0.5 * (x + x_end)).round() as i64)
                .clamp(c.start, (c.end() - 1).max(c.start));
            let src_frame = c.source_in + pace.offset(t_frame - c.start);
            if let Some([r, g, b]) = strip.sample_color(src_frame) {
                let band = Rect::from_x_y_ranges(x..=x_end, rect.y_range());
                painter.rect_filled(band, CornerRadius::ZERO, Color32::from_rgb(r, g, b));
            }
            x += step;
        }
    }
    let marker_h = (rect.height() * 0.25).clamp(2.0, 4.0);
    let draw_pip = |at_frame: i64, color_name: &str| {
        if at_frame >= c.start && at_frame < c.end() {
            let mx = scale.xf(at_frame);
            if mx >= rect.left() && mx <= rect.right() {
                let pip = Rect::from_min_size(pos2(mx - 1.0, rect.top()), vec2(2.0, marker_h));
                painter.rect_filled(pip, CornerRadius::ZERO, marker_color(color_name));
            }
        }
    };
    for mk in &p.markers {
        draw_pip(mk.at, &mk.color);
    }
    for (mk, tl_at, _, _) in vidcut_core::ops::index::clip_marker_instances(p, c) {
        draw_pip(tl_at, &mk.color);
    }
}

fn filmstrip(painter: &Painter, rect: Rect, scale: &Scale, p: &Project, c: &Clip, assets: &Assets) {
    let Some(s) = Strip::of(painter, rect, c, assets) else {
        return;
    };
    let tile_w = s.tile_w;
    let pace = c.pace();
    let fastest = pace.map.iter().map(|s| s.speed.abs()).fold(0.0, f64::max);
    let span = (f64::from(tile_w) / scale.ppf * fastest).ceil().max(1.0) as i64;
    let clip_rect = painter.clip_rect().intersect(rect);
    let mut x = rect.left();
    if clip_rect.left() > x {
        x += ((clip_rect.left() - x) / tile_w).floor() * tile_w;
    }
    while x < rect.right().min(clip_rect.right()) {
        let edge = if x <= rect.left() {
            0.0
        } else {
            scale.frame(x) - c.start as f64
        };
        let frame = tiles::tile_frame(c.source_in, &pace, edge, c.duration);
        if let Some(texture) = s.texture(p, c, assets, frame, span) {
            let tile = Rect::from_min_size(pos2(x, rect.top()), vec2(tile_w, rect.height()));
            painter.image(
                texture,
                tile,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::from_white_alpha(225),
            );
        }
        x += tile_w;
    }
}

fn held_channels(c: &Clip, media: Option<&Media>) -> Vec<u32> {
    match (c.audio.as_ref(), media) {
        (Some(a), Some(m)) => m.info.heard(a),
        _ => Vec::new(),
    }
}

fn lanes(
    (seen, boxes): (Rect, &mut Boxes),
    rect: Rect,
    scale: &Scale,
    (p, t, c): (&Project, TrackView<'_>, &Clip),
    assets: &Assets,
    fps: (Rational, Wave),
    held: &[u32],
) {
    let n = t.format.channels().max(1);
    let h = rect.height() / n as f32;
    for k in 0..n {
        let lane = Rect::from_x_y_ranges(
            rect.x_range(),
            rect.top() + h * k as f32..=rect.top() + h * (k + 1) as f32,
        );
        if k > 0 {
            boxes.across(rect.x_range(), lane.top(), theme::LANE_LINE);
        }
        let one = match held {
            [only] => Some(*only),
            _ => held.get(k).copied(),
        };
        if let Some(ch) = one.filter(|_| h >= 4.0) {
            let on = (seen, &mut *boxes);
            waveform(on, lane, scale, (p, c), assets, fps, &[ch]);
        }
    }
}

fn waveform(
    (seen, boxes): (Rect, &mut Boxes),
    rect: Rect,
    scale: &Scale,
    (p, c): (&Project, &Clip),
    assets: &Assets,
    (fps, wave): (Rational, Wave),
    held: &[u32],
) {
    let Some(w) = assets.waveforms.get(&c.media) else {
        return;
    };
    if c.is_frozen() {
        return;
    }
    let stream = c.audio.as_ref().map_or(0, |a| a.stream) as usize;
    let Some(w) = w.sources.get(stream) else {
        return;
    };
    let heard = c.heard();
    let c = &*heard;
    let source = c.sounds();
    let origin = p.media(&c.media).map_or(0.0, |m| m.origin());
    let f = fps.as_f64();
    let on = boxes.scale;
    wave_columns_as((boxes.mesh(), on, seen), rect, wave, |x| {
        let (a, b) = (source(scale.frame(x)), source(scale.frame(x + 1.0)));
        let (t0, t1) = (a.min(b), a.max(b));
        if c.speed_at(scale.frame(x).floor() as i64) == 0.0 {
            return None;
        }
        held.iter()
            .filter_map(|&ch| w.channel_column(ch as usize, origin + t0 / f, origin + t1 / f))
            .reduce(vidcut_av::waveform::Column::merge)
    });
}

pub fn wave_columns(
    painter: &Painter,
    rect: Rect,
    style: vidcut_core::request::WaveformStyle,
    column_at: impl Fn(f32) -> Option<vidcut_av::waveform::Column>,
) {
    let mut mesh = Mesh::default();
    let on = (&mut mesh, painter.pixels_per_point(), painter.clip_rect());
    let wave = Wave {
        style,
        ..Wave::default()
    };
    wave_columns_as(on, rect, wave, column_at);
    painter.add(Shape::mesh(mesh));
}

pub(crate) fn band_fractions(bands: [f32; 3]) -> Option<(f32, f32)> {
    let low = bands[0].max(0.0);
    let mid = bands[1].max(0.0) * 1.25;
    let high = bands[2].max(0.0) * 1.8;
    let total = low + mid + high;
    if total <= 0.0 {
        return None;
    }
    let f_low = low / total;
    let f_mid = (low + mid) / total;
    Some((f_low, f_mid))
}

pub fn wave_column(
    (mesh, scale, rows): (&mut Mesh, f32, Rangef),
    x: f32,
    (top, bottom, anchor): (f32, f32, f32),
    bands: [f32; 3],
    colors: Option<[Color32; 3]>,
    fallback: Color32,
) {
    let Some(([low_c, mid_c, high_c], (f_low, f_mid))) = colors.zip(band_fractions(bands)) else {
        upright((mesh, scale, rows), x, (top, bottom), fallback);
        return;
    };
    let span = |frac: f32| {
        (
            anchor + (top - anchor) * frac,
            anchor + (bottom - anchor) * frac,
        )
    };
    if f_mid < 1.0 {
        upright((mesh, scale, rows), x, (top, bottom), high_c);
    }
    if f_mid > f_low {
        upright((mesh, scale, rows), x, span(f_mid), mid_c);
    }
    if f_low > 0.0 {
        upright((mesh, scale, rows), x, span(f_low), low_c);
    }
}

pub(crate) fn column_bounds(rect: Rect, centered: bool, (lo, hi): (f32, f32)) -> (f32, f32, f32) {
    match centered {
        true => {
            let (mid, half) = (rect.center().y, (rect.height() / 2.0 - 1.0).max(0.0));
            let (top, bottom) = (mid - hi * half, mid - lo * half + 0.5);
            (top, bottom, mid.clamp(top.min(bottom), top.max(bottom)))
        }
        false => {
            let peak = hi.abs().max(lo.abs());
            let top = rect.bottom() - peak * (rect.height() - 1.0).max(0.0);
            (top, rect.bottom(), rect.bottom())
        }
    }
}

fn wave_columns_as(
    (mesh, scale, seen): (&mut Mesh, f32, Rect),
    rect: Rect,
    wave: Wave,
    column_at: impl Fn(f32) -> Option<vidcut_av::waveform::Column>,
) {
    let pixel = 1.0 / scale;
    let visible = seen.intersect(rect);
    if visible.width() <= 0.0 {
        return;
    }
    let edge = Color32::from_black_alpha(170);
    let bg = wave.bg.unwrap_or_else(|| theme::colors().audio);
    let band_colors = theme::waveform_bands(wave.style, bg);
    let fallback = theme::colors().waveform;
    let mut x = visible.left().floor();
    while x < visible.right() {
        if let Some(col) = column_at(x) {
            let (lo, hi) = (
                (col.lo * wave.zoom).clamp(-1.0, 1.0),
                (col.hi * wave.zoom).clamp(-1.0, 1.0),
            );
            let (top, bottom, anchor) = column_bounds(rect, wave.centered, (lo, hi));
            wave_column(
                (&mut *mesh, scale, rect.y_range()),
                x,
                (top, bottom, anchor),
                col.bands,
                band_colors,
                fallback,
            );
            if wave.borders {
                let column = Rangef::new(x, x + 1.0);
                let drawn = pixels(scale, (top, bottom));
                let (first, last) = drawn.map_or((top, top), |(a, b)| (a - pixel, b + pixel));
                across(mesh, scale, column, first, edge);
                if last != first && rect.y_range().contains(last) {
                    across(mesh, scale, column, last, edge);
                }
            }
        }
        x += 1.0;
    }
}

pub fn playhead_shadow_span(at: f64, pre: u32, post: u32) -> Option<(f64, f64)> {
    let (pre, post) = (f64::from(pre), f64::from(post));
    (pre + post > 0.0).then_some((at - pre, at + post))
}

pub fn playhead_shadow(painter: &Painter, left: f32, right: f32, ruler: Rect, bottom: f32) {
    let a = left.clamp(ruler.left(), ruler.right());
    let b = right.clamp(ruler.left(), ruler.right());
    if b <= a {
        return;
    }
    painter.rect_filled(
        Rect::from_min_max(pos2(a, ruler.top()), pos2(b, bottom)),
        0.0,
        Color32::from_rgba_unmultiplied(235, 130, 50, 48),
    );
}

pub fn playhead(painter: &Painter, x: f32, ruler: Rect, bottom: f32, color: Color32) {
    theme::playhead_glow(painter, [pos2(x, ruler.top()), pos2(x, bottom)], color);
    painter.line_segment(
        [pos2(x, ruler.top()), pos2(x, bottom)],
        Stroke::new(1.5, color),
    );
    painter.add(egui::Shape::convex_polygon(
        vec![
            pos2(x - 5.0, ruler.top()),
            pos2(x + 5.0, ruler.top()),
            pos2(x, ruler.top() + 7.0),
        ],
        color,
        Stroke::NONE,
    ));
}

pub fn preview(painter: &Painter, rows: &Rows, scale: &Scale, p: &Project, pv: &Preview) {
    let track = pv.row.as_deref().unwrap_or(ops::MAIN);
    let tr = rows.rect_of(track);
    let rect = tr.rect;
    let new_track = rows.get(track).is_none();
    let mut painter = painter.clone();
    if new_track {
        painter.set_clip_rect(painter.clip_rect().union(rect));
    }
    let painter = &painter;
    if new_track && (pv.ghost.is_some() || pv.request.is_some()) {
        painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_white_alpha(18));
        painter.text(
            pos2(rows.area.left() + 4.0, rect.center().y),
            Align2::LEFT_CENTER,
            format!("new track {track}"),
            FontId::proportional(10.0),
            theme::colors().text_dim,
        );
    }
    let span = |a: i64, b: i64| Rect::from_x_y_ranges(scale.xf(a)..=scale.xf(b), rect.y_range());
    match &pv.target {
        Target::Insert(e) => {
            let x = scale.xf(*e);
            painter.line_segment(
                [pos2(x, rect.top() - 4.0), pos2(x, rect.bottom() + 4.0)],
                Stroke::new(3.0, Color32::from_rgb(170, 90, 230)),
            );
        }
        Target::Replace(id) => {
            if let Some(c) = p.clip(id) {
                painter.rect_stroke(
                    span(c.start, c.end()),
                    CornerRadius::same(2),
                    Stroke::new(2.5, Color32::WHITE),
                    StrokeKind::Inside,
                );
            }
        }
        Target::Overwrite(a, b) => {
            painter.rect_filled(
                span(*a, *b),
                CornerRadius::ZERO,
                Color32::from_white_alpha(40),
            );
            painter.rect_stroke(
                span(*a, *b),
                CornerRadius::ZERO,
                Stroke::new(1.5, Color32::from_rgb(230, 120, 60)),
                StrokeKind::Inside,
            );
        }
        Target::Append | Target::None => {}
    }
    for &(a, b) in &pv.cues {
        painter.rect_filled(
            span(a, b).shrink2(vec2(0.5, rect.height() * 0.2)),
            CornerRadius::same(2),
            theme::colors().accent.gamma_multiply(0.7),
        );
    }
    if let Some((a, b)) = pv.ghost {
        painter.rect_stroke(
            span(a, b).shrink(1.0),
            CornerRadius::same(2),
            Stroke::new(1.0, Color32::from_white_alpha(200)),
            StrokeKind::Inside,
        );
    }
    if let Some(s) = pv.snapped {
        let x = scale.xf(s);
        painter.line_segment(
            [pos2(x, rect.top() - 18.0), pos2(x, rect.bottom())],
            Stroke::new(1.0, Color32::WHITE),
        );
    }
    if let Some(m) = pv.marquee {
        marquee(painter, m);
    }
}

pub fn marquee(painter: &Painter, rect: Rect) {
    painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_white_alpha(20));
    painter.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, Color32::from_white_alpha(120)),
        StrokeKind::Inside,
    );
}

pub fn selection_ranges(
    painter: &Painter,
    rows: &Rows,
    scale: &Scale,
    ranges: &[vidcut_core::request::FrameRange],
    live: Option<(i64, i64)>,
) {
    let accent = theme::colors().accent;
    let fill = accent.gamma_multiply(0.18);
    let edge = accent.gamma_multiply(0.75);
    let rect = rows.area;
    for &(a, b) in ranges
        .iter()
        .map(|r| (r.start, r.end))
        .chain(live)
        .filter(|(a, b)| a < b)
        .collect::<Vec<_>>()
        .iter()
    {
        let r = Rect::from_x_y_ranges(scale.xf(a)..=scale.xf(b), rect.top()..=rect.bottom());
        if !r.intersects(rect) {
            continue;
        }
        painter.rect_filled(r, CornerRadius::ZERO, fill);
        painter.rect_stroke(
            r,
            CornerRadius::ZERO,
            Stroke::new(1.0, edge),
            StrokeKind::Inside,
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimPointer {
    End,
    Start,
    Roll,
}

pub fn trim_pointer(painter: &Painter, at: Pos2, kind: TrimPointer) {
    let (h, serif, reach, head) = (9.0, 4.0, 11.0, 4.0);
    let bracket = |x: f32, side: f32| {
        vec![
            pos2(x + side * serif, at.y - h),
            pos2(x, at.y - h),
            pos2(x, at.y + h),
            pos2(x + side * serif, at.y + h),
        ]
    };
    let arrow = |x: f32, side: f32| {
        let tip = x + side * reach;
        vec![
            vec![pos2(x, at.y), pos2(tip, at.y)],
            vec![
                pos2(tip - side * head, at.y - head),
                pos2(tip, at.y),
                pos2(tip - side * head, at.y + head),
            ],
        ]
    };
    let mut lines: Vec<Vec<Pos2>> = Vec::new();
    match kind {
        TrimPointer::End => {
            lines.push(bracket(at.x + 1.0, -1.0));
            lines.extend(arrow(at.x - 2.0, -1.0));
        }
        TrimPointer::Start => {
            lines.push(bracket(at.x - 1.0, 1.0));
            lines.extend(arrow(at.x + 2.0, 1.0));
        }
        TrimPointer::Roll => {
            lines.push(bracket(at.x - 2.0, -1.0));
            lines.push(bracket(at.x + 2.0, 1.0));
            lines.extend(arrow(at.x - 5.0, -1.0));
            lines.extend(arrow(at.x + 5.0, 1.0));
        }
    }
    for (width, color) in [(4.0, Color32::BLACK), (2.0, Color32::WHITE)] {
        for l in &lines {
            painter.add(egui::Shape::line(l.clone(), Stroke::new(width, color)));
        }
    }
}

pub(crate) fn marks(
    painter: &Painter,
    rows: &Rows,
    scale: &Scale,
    p: &Project,
    m: &crate::gui::history::Marks,
) {
    let accent = theme::colors().accent;
    let fill = accent.gamma_multiply(0.22 * m.strength);
    let edge = Stroke::new(1.5, accent.gamma_multiply(m.strength));
    for row in &rows.rows {
        let r = row.rect.rect;
        for s in &m.spans {
            if s.track.as_deref().is_some_and(|t| t != row.track) {
                continue;
            }
            let x = scale.xf(s.from)..=scale.xf(s.to).max(scale.xf(s.from) + 2.0);
            let band = Rect::from_x_y_ranges(x, r.y_range());
            painter.rect_filled(band, CornerRadius::ZERO, fill);
        }
        let Some(t) = p.track(&row.track) else {
            continue;
        };
        let (a, b) = scale.visible(r.left(), r.right());
        let shown = t.clips.within(a - 1, b + 1);
        for c in shown.iter().filter(|c| m.clips.contains(&c.id)) {
            let clip = Rect::from_x_y_ranges(scale.xf(c.start)..=scale.xf(c.end()), r.y_range());
            painter.rect_stroke(
                clip.shrink(1.0),
                3.0,
                Stroke::new(2.0, accent.gamma_multiply(m.strength)),
                StrokeKind::Inside,
            );
        }
        for s in m
            .spans
            .iter()
            .filter(|s| s.track.as_deref() == Some(row.track.as_str()))
        {
            let x = scale.xf(s.from)..=scale.xf(s.to).max(scale.xf(s.from) + 2.0);
            painter.rect_stroke(
                Rect::from_x_y_ranges(x, r.y_range()),
                0.0,
                edge,
                StrokeKind::Inside,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selected_edits_glow_is_strongest_at_the_start_of_each_pulse() {
        assert_eq!((super::pulse(super::PULSE) * 100.0).round(), 72.0);
    }

    #[test]
    fn hatch_mesh_batches_every_stripe_into_one_quad_mesh() {
        let r = Rect::from_min_max(pos2(0.0, 10.0), pos2(12.0, 13.0));
        let mesh = hatch_mesh(r, 0.0);
        assert_eq!((mesh.vertices.len(), mesh.indices.len()), (16, 24));
        assert_eq!(
            [
                mesh.vertices[0].pos,
                mesh.vertices[1].pos,
                mesh.vertices[2].pos,
                mesh.vertices[3].pos,
            ],
            [
                pos2(-2.0, 10.0),
                pos2(0.0, 10.0),
                pos2(-3.0, 13.0),
                pos2(-5.0, 13.0),
            ]
        );
        assert_eq!(&mesh.indices[..6], &[0, 1, 2, 0, 2, 3]);
    }

    #[test]
    fn hatch_mesh_is_empty_for_zero_width_rect() {
        let r = Rect::from_min_max(pos2(10.0, 0.0), pos2(10.0, 3.0));
        assert!(hatch_mesh(r, 10.0).is_empty());
    }

    #[test]
    fn playhead_shadow_span_computes_default_single_frame_and_empty() {
        assert_eq!(playhead_shadow_span(10.0, 5, 5), Some((5.0, 15.0)));
        assert_eq!(playhead_shadow_span(10.0, 0, 1), Some((10.0, 11.0)));
        assert_eq!(playhead_shadow_span(10.0, 0, 0), None);
    }
}
