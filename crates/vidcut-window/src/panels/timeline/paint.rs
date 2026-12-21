use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use vidcut_project::model::{SheetId, SheetKey, Timed};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Stroke, StrokeKind, pos2,
    vec2,
};
use vidcut_commands::ClipView;
use vidcut_project::model::{
    Clip, ClipId, ClipNo, Clips, Marker, Media, MediaId, MediaPool, Order, Project, RowNo, TrackId,
    TrackKind, TrackSlot, TrackView, Transition, Transitions,
};
use vidcut_project::render_cache::Part;
use vidcut_project::shared::SharedVec;
use vidcut_project::transitions::placed_in;

use super::board::{self, How, Item, Keyed, Kind, Of, Pen, Place, Spot, Spread, Stage};
use super::details::{Detail, Placed, is_keyed};
use super::geometry::{
    ALL, Bands, DropTarget, PreviewRow, Rows, Scale, TrackRect, chosen_on, elastic, handle_point,
    heard_on, in_band, key_point, layer_row, sound_band, sound_of, volume_level,
};
use super::gesture::{Preview, Target};
use crate::bridge::{Picture, Strips, TileKey, Tiled};
use crate::controls::theme;
use crate::controls::tiles;
use crate::panels::library::title_browser::Thumbs;
use vidcut_project::lookup;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Look {
    pub(super) names: bool,
    pub(super) durations: bool,
    pub(super) status: bool,
    pub(super) speed_keyframes: bool,
    pub(super) clip_view: ClipView,
    pub(super) waveforms: bool,
    pub(super) wave: Wave,
    pub(super) below: bool,
    pub(super) target: bool,
    pub(super) fades: bool,
    pub(super) lanes: bool,
    pub(super) layers: bool,
    pub(super) volume: bool,
    pub(super) elastic: bool,
    pub(super) flags: u16,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Wave {
    pub(super) centered: bool,
    pub(super) full: bool,
    pub(super) borders: bool,
    pub(super) zoom: f32,
    pub(super) style: vidcut_commands::WaveformStyle,
}

impl Default for Wave {
    fn default() -> Self {
        Self {
            centered: true,
            full: true,
            borders: false,
            zoom: 1.0,
            style: vidcut_commands::WaveformStyle::Spectral,
        }
    }
}

pub(super) struct Assets<'a> {
    pub(super) tiles: Option<&'a dyn Strips>,
    pub(super) missing: &'a HashSet<MediaId>,
    pub(super) transcribed: &'a HashSet<MediaId>,
    pub(super) pool: &'a MediaPool,
    pub(super) titles: &'a Thumbs,
    pub(super) sheet: Option<&'a SheetKey>,
    pub(super) keys: &'a [(ClipId, i64)],
    pub(super) audio_trim: Option<&'a HashSet<ClipId>>,
    pub(super) sync: bool,
    pub(super) pointer: Option<Pos2>,
    pub(super) fading: Option<ClipId>,
    pub(super) elastic_view: Option<ClipId>,
    pub(super) hovered_media: Option<MediaId>,
}

impl Assets<'_> {
    fn trims_sound(&self, c: &Clip) -> bool {
        self.audio_trim.is_some_and(|ids| ids.contains(&c.id))
    }
}

pub(super) const PULSE: f64 = 1.0;
pub(super) const PULSE_STEP: std::time::Duration = std::time::Duration::from_millis(40);

pub(super) fn pulse(time: f64) -> f32 {
    (0.66 + 0.06 * (time * std::f64::consts::TAU / PULSE).cos()) as f32
}

pub(crate) fn marker_color(name: &str) -> Color32 {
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

pub(super) fn ink_on(fill: Color32) -> Color32 {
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

pub(super) fn cache_line(
    painter: &Painter,
    rect: Rect,
    scale: &Scale,
    line: &Arc<Vec<Part>>,
    stage: &mut Stage<'_>,
) {
    if line.is_empty() {
        return;
    }
    let band = TrackRect::new(rect.with_min_y(rect.bottom() - CACHE_LINE), 1.0);
    let spot = Spot {
        painter: &painter.with_clip_rect(rect.intersect(painter.clip_rect())),
        tr: &band,
        scale,
        trims: false,
        flags: 0,
    };
    let same = |was: &Arc<Vec<Part>>| Arc::ptr_eq(was, line);
    stage.items(spot, Of::CacheLine, same, || {
        let items = line.iter().flat_map(|p| {
            let cached = (p.cached.iter()).map(|&span| Item::filled(span, 0.0, CACHED));
            std::iter::once(Item::hatched((p.start, p.start + p.frames), TO_CACHE)).chain(cached)
        });
        (line.clone(), items.collect())
    });
}

pub(super) fn export_bar(
    painter: &Painter,
    rect: Rect,
    scale: &Scale,
    a: i64,
    done: i64,
    paused: bool,
) {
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

pub(super) fn cache_reasons(rect: Rect, scale: &Scale, line: &[Part], pos: Pos2) -> Option<String> {
    let near = (rect.bottom() - 2.0 * CACHE_LINE..=rect.bottom() + 1.0).contains(&pos.y);
    if !near || !rect.x_range().contains(pos.x) {
        return None;
    }
    let frame = scale.under(pos.x);
    let p = line.iter().find(|p| p.holds(frame))?;
    let why = crate::bridge::reason_names(&p.reasons);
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
pub(super) fn ruler(
    painter: &Painter,
    rect: Rect,
    scale: &Scale,
    p: &Project,
    sheet_id: &SheetId,
    smart: Option<&super::smart::Smart>,
    preview: Option<i64>,
    compact: bool,
    stage: Option<&mut Stage<'_>>,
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
    if p.marks(sheet_id).audio.is_some() {
        for (pair, color, y) in [
            (
                p.marks(sheet_id).video(),
                marker_color("blue"),
                rect.center().y,
            ),
            (
                p.marks(sheet_id).audio(),
                marker_color("green"),
                rect.bottom(),
            ),
        ] {
            if pair.mark_in.is_none() && pair.mark_out.is_none() {
                continue;
            }
            let x0 = scale.xf(pair.mark_in.unwrap_or(0));
            let x1 = scale.xf(pair.mark_out.unwrap_or(p.end(sheet_id)));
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
    } else if p.marks(sheet_id).mark_in.is_some() || p.marks(sheet_id).mark_out.is_some() {
        let x0 = scale.xf(p.marks(sheet_id).mark_in.unwrap_or(0));
        let x1 = scale.xf(p.marks(sheet_id).mark_out.unwrap_or(p.end(sheet_id)));
        painter.rect_filled(
            Rect::from_x_y_ranges(x0..=x1, (rect.bottom() - 6.0)..=rect.bottom()),
            CornerRadius::ZERO,
            colors.text_dim.gamma_multiply(0.8),
        );
        for (x, left) in [
            (p.marks(sheet_id).mark_in.map(|_| x0), true),
            (p.marks(sheet_id).mark_out.map(|_| x1), false),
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
    if let Some(stage) = stage.filter(|_| !p.markers(sheet_id).is_empty()) {
        let spot = Spot {
            painter,
            tr: &TrackRect::new(rect, 1.0),
            scale,
            trims: false,
            flags: if compact { board::COMPACT } else { 0 },
        };
        let same = |was: &SharedVec<Marker>| SharedVec::ptr_eq(was, p.markers(sheet_id));
        stage.items(spot, Of::Markers, same, || {
            let items = (p.markers(sheet_id).iter())
                .map(|k| Item::marker(k.at, marker_color(&k.color), !k.note.is_empty()));
            (p.markers(sheet_id).clone(), items.collect())
        });
    }
    if let Some(s) = smart {
        super::smart::mark(painter, scale.xf(s.at), rect.bottom(), s);
    }
}

const LEAST_DETAIL: f64 = 12.0;
const LEAST_NARROW: f64 = 3.0;
const CUT_LEAST: f32 = 4.0;

type CutsFrom = (u64, Transitions);

struct KeysFrom {
    rows: Vec<RowNo>,
    edition: u64,
    bent: Option<ClipId>,
}

struct SoundCutsFrom {
    edition: u64,
    under: Option<TrackId>,
    cuts: Vec<Transitions>,
}

fn cut((at, x): (i64, &Transition)) -> Item {
    Item::cut((at - x.before, at + x.after), at)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn track(
    painter: &Painter,
    tr: &TrackRect,
    scale: &Scale,
    p: &Project,
    sheet_id: &SheetId,
    t: TrackView<'_>,
    assets: &Assets,
    look: Look,
    bands: &Bands,
    stage: &mut Stage<'_>,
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
    let drawn = Drawn {
        painter,
        tr,
        scale,
        p,
        t,
        assets,
        look,
        heard: bands.paired && t.kind == TrackKind::Video,
    };
    let spread = Spread {
        painter,
        tr,
        scale,
        look: &look,
        trims: assets.audio_trim.is_some(),
        hovered: assets.hovered_media,
    };
    let least = least(scale, look);
    if look.layers && t.kind == TrackKind::Audio {
        let drop = layer_row(t, tr, 0).rect;
        painter.rect_filled(drop, CornerRadius::ZERO, darker(fill, 0.85));
        for (k, list) in t.rows().enumerate() {
            let row = &layer_row(t, tr, t.layers.len() + 1 - k);
            let spread = Spread {
                painter: &painter.with_clip_rect(row.rect.intersect(seen)),
                tr: row,
                ..spread
            };
            let how = How {
                merged: false,
                linked: k == 0,
            };
            stage.clips(spread, t, list, how);
            let drawn = Drawn {
                tr: row,
                heard: false,
                ..drawn
            };
            let seen = wide(stage.clips_in(list, (a, b)), least);
            let laid = drawn.lay(sheet_id, stage, seen);
            drawn.pictures(sheet_id, stage, &laid);
            drawn.keys(sheet_id, stage, list);
            drawn.chosen(sheet_id, stage.clips_in(list, (a, b)));
            drawn.details(stage, &laid);
            stage.outlines(spread, t, list, how);
        }
        return;
    }
    if tr.audio_top > rect.top() && bands.paired {
        let under = bands.alone_under(t.id);
        stage.sounds(spread, t, t, Kind::Sounds);
        let sounds = heard(stage.sounds_in(t, Kind::Sounds, (a, b)), least);
        drawn.sounds(sheet_id, stage, &sounds);
        if let Some(under) = under.and_then(|id| p.tracks(sheet_id).by_id(id)) {
            stage.sounds(spread, t, under, Kind::Alone);
            let alone = heard(stage.sounds_in(under, Kind::Alone, (a, b)), least);
            drawn.sounds(sheet_id, stage, &alone);
        }
        sound_cuts(sheet_id, &drawn, under, stage);
    }
    let how = How {
        merged: true,
        linked: true,
    };
    stage.clips(spread, t, t.clips, how);
    let seen = wide(stage.clips_in(t.clips, (a, b)), least);
    let laid = drawn.lay(sheet_id, stage, seen);
    drawn.pictures(sheet_id, stage, &laid);
    drawn.keys(sheet_id, stage, t.clips);
    drawn.chosen(sheet_id, stage.clips_in(t.clips, (a, b)));
    drawn.details(stage, &laid);
    stage.outlines(spread, t, t.clips, how);
    if !t.transitions.is_empty() && rect.height() >= CUT_LEAST {
        let spot = drawn.spot();
        let edition = stage.edition(t.clips.order());
        let same = |was: &CutsFrom| was.0 == edition && was.1 == t.transitions;
        stage.items(spot, Of::Cuts(t.clips.order().row()), same, || {
            let cuts = placed_in(p, t, ALL).into_iter().map(cut);
            ((edition, t.transitions.clone()), cuts.collect())
        });
    }
    if !t.layers.is_empty() {
        stage.parts(spread, t);
        let parts = stage.parts_in(t, (a, b)).iter().map(|[_, part]| part);
        let cut: Vec<(Painter, usize)> = (parts.filter(|x| x.end - x.start >= least))
            .map(|part| {
                let ends = [part.start, part.end].map(|at| scale.xf(i64::from(at)));
                let seen = Rect::from_x_y_ranges(ends[0]..=ends[1], rect.y_range());
                (painter.with_clip_rect(seen), part.clip())
            })
            .collect();
        let laid: Vec<(Drawn<'_>, Vec<Laid<'_>>)> = (cut.iter())
            .map(|(painter, clip)| {
                let shown = Drawn {
                    painter,
                    heard: false,
                    ..drawn
                };
                (shown, shown.lay(sheet_id, stage, vec![*clip]))
            })
            .collect();
        for (shown, laid) in &laid {
            shown.pictures(sheet_id, stage, laid);
        }
        drawn.part_keys(sheet_id, stage);
        drawn.chosen(
            sheet_id,
            stage.parts_in(t, (a, b)).iter().map(|[_, part]| part),
        );
        for (shown, laid) in &laid {
            shown.details(stage, laid);
        }
        stage.part_outlines(spread, t);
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

fn least(scale: &Scale, look: Look) -> i32 {
    let strips = look.speed_keyframes || look.clip_view == ClipView::ColorStrip;
    let least = if strips { LEAST_NARROW } else { LEAST_DETAIL };
    (least / scale.ppf).ceil() as i32
}

fn wide(places: &[Place], least: i32) -> Vec<usize> {
    let wide = places.iter().filter(|x| x.end - x.start >= least);
    wide.map(Place::clip).collect()
}

fn heard(places: &[Place], least: i32) -> Vec<(usize, bool)> {
    let wide = places.iter().filter(|x| x.end - x.start >= least);
    wide.map(|x| (x.clip(), x.silent())).collect()
}

fn sound_cuts(
    sheet_id: &SheetId,
    drawn: &Drawn<'_>,
    under: Option<TrackId>,
    stage: &mut Stage<'_>,
) {
    let Drawn { tr, p, t, .. } = *drawn;
    let strip = TrackRect::new(tr.rect.with_min_y(tr.audio_top), 1.0);
    if strip.rect.height() < CUT_LEAST {
        return;
    }
    let mut tracks = heard_on(p, sheet_id, t);
    let below = under.and_then(|id| p.tracks(sheet_id).by_id(id));
    if let Some(below) = below.filter(|x| tracks.iter().all(|t| t.id != x.id)) {
        tracks.push(below);
    }
    let rows = tracks.iter().chain([&t]);
    let edition = rows.map(|on| stage.edition(on.clips.order())).max();
    let edition = edition.unwrap_or(0);
    tracks.retain(|on| !on.transitions.is_empty());
    if tracks.is_empty() {
        return;
    }
    tracks.sort_by_key(|on| on.id);
    let same = |was: &SoundCutsFrom| {
        was.edition == edition
            && was.under == under
            && was.cuts.iter().eq(tracks.iter().map(|on| &on.transitions))
    };
    let spot = Spot {
        tr: &strip,
        ..drawn.spot()
    };
    stage.items(spot, Of::SoundCuts(t.clips.order().row()), same, || {
        let cuts = tracks.iter().flat_map(|&on| {
            let heard = move |id: Option<ClipId>| {
                let sound = id.and_then(|id| on.clip(id));
                sound.is_some_and(|c| in_band(p, sheet_id, t, under, on, &c))
            };
            let all = placed_in(p, on, ALL).into_iter();
            all.filter(move |(_, x)| heard(x.from) || heard(x.to))
                .map(cut)
        });
        let from = SoundCutsFrom {
            edition,
            under,
            cuts: tracks.iter().map(|on| on.transitions.clone()).collect(),
        };
        (from, cuts.collect())
    });
}

struct Laid<'a> {
    c: Timed<&'a Clip>,
    detail: Rc<Detail>,
    tr: TrackRect,
    video: Rect,
    own: Rect,
}

#[derive(Clone, Copy)]
struct Drawn<'a> {
    painter: &'a Painter,
    tr: &'a TrackRect,
    scale: &'a Scale,
    p: &'a Project,
    t: TrackView<'a>,
    assets: &'a Assets<'a>,
    look: Look,
    heard: bool,
}

impl<'a> Drawn<'a> {
    fn lay(&self, sheet_id: &SheetId, stage: &mut Stage<'_>, clips: Vec<usize>) -> Vec<Laid<'a>> {
        let found = |no| Some((no, self.p.tracks(sheet_id).numbered(no)?));
        let clips = clips.into_iter().filter_map(found);
        clips
            .map(|(no, c)| self.laid(sheet_id, stage, no, c))
            .collect()
    }

    fn detail(
        &self,
        sheet_id: &SheetId,
        stage: &mut Stage<'_>,
        no: usize,
        c: Timed<&Clip>,
    ) -> Rc<Detail> {
        stage.detail(no, |texts| {
            Detail::of(self.p, sheet_id, c, self.assets, texts)
        })
    }

    fn pictures(&self, sheet_id: &SheetId, stage: &mut Stage<'_>, laid: &[Laid<'_>]) {
        profiling::function_scope!();
        let view = self.look.clip_view;
        if view == ClipView::None || !self.t.video_enabled {
            return;
        }
        let enough = |video: Rect| match view {
            ClipView::ColorStrip => video.height() >= 6.0 && video.width() >= 4.0,
            _ => video.height() >= 24.0 && video.width() > 24.0,
        };
        let shown =
            |x: &&Laid<'_>| x.c.enabled && x.c.video && !x.detail.offline && enough(x.video);
        let laid: Vec<_> = laid.iter().filter(shown).collect();
        let (a, b) = self.scale.visible(
            self.painter.clip_rect().left(),
            self.painter.clip_rect().right(),
        );
        let near = |k: &&Marker| (a..=b).contains(&k.at);
        let markers: Vec<&Marker> = match view {
            ClipView::ColorStrip => self.p.markers(sheet_id).iter().filter(near).collect(),
            _ => Vec::new(),
        };
        stage.written(self.painter, |pen| {
            laid.iter().for_each(|x| self.picture(x, &markers, pen));
        });
        if view != ClipView::ColorStrip {
            laid.iter().for_each(|x| self.title(x));
        }
    }

    fn placed<'b>(&'b self, tr: &'b TrackRect, locked: Option<bool>, silent: bool) -> Placed<'b> {
        Placed {
            painter: self.painter,
            tr,
            scale: self.scale,
            assets: self.assets,
            look: self.look,
            locked,
            silent,
        }
    }

    fn details(&self, stage: &mut Stage<'_>, laid: &[Laid<'_>]) {
        profiling::function_scope!();
        stage.written(self.painter, |pen| {
            for x in laid {
                let at = self.placed(&x.tr, Some(self.t.locked), self.t.muted);
                x.detail.written(&at, x.c, x.video, x.own, pen);
            }
        });
    }

    fn sounds(&self, sheet_id: &SheetId, stage: &mut Stage<'_>, sounds: &[(usize, bool)]) {
        if !self.look.status {
            return;
        }
        let found = |&(no, silent)| Some((no, silent, self.p.tracks(sheet_id).numbered(no)?));
        let sounds: Vec<_> = (sounds.iter().filter_map(found))
            .map(|(no, silent, c)| (self.detail(sheet_id, stage, no, c), silent, c))
            .collect();
        stage.written(self.painter, |pen| {
            for (detail, silent, c) in &sounds {
                detail.heard(&self.placed(self.tr, None, *silent), *c, pen);
            }
        });
    }

    fn spot(&self) -> Spot<'_> {
        let flags = [
            (self.look.speed_keyframes, board::SPEEDS),
            (self.look.elastic, board::ELASTIC),
            (self.look.volume, board::VOLUMES),
        ];
        Spot {
            painter: self.painter,
            tr: self.tr,
            scale: self.scale,
            trims: self.assets.audio_trim.is_some(),
            flags: flags.iter().filter(|f| f.0).fold(0, |all, f| all | f.1),
        }
    }

    fn keys(&self, sheet_id: &SheetId, stage: &mut Stage<'_>, row: Clips<'_>) {
        let spans = || (row.placed()).map(|c| (c, (c.start, c.end()))).collect();
        self.keys_of(
            sheet_id,
            stage,
            Of::Keys(row.order().row()),
            vec![row.order()],
            spans,
        );
    }

    fn part_keys(&self, sheet_id: &SheetId, stage: &mut Stage<'_>) {
        let rows: Vec<&Order> = self.t.rows().map(|r| r.order()).collect();
        let spans = || {
            let parts = vidcut_project::layers::raised(self.t, i64::MIN, i64::MAX);
            parts.into_iter().map(|(c, a, b)| (c, (a, b))).collect()
        };
        let of = Of::PartKeys(self.t.clips.order().row());
        self.keys_of(sheet_id, stage, of, rows, spans);
    }

    fn keys_of(
        &self,
        sheet_id: &SheetId,
        stage: &mut Stage<'_>,
        of: Of,
        rows: Vec<&Order>,
        spans: impl FnOnce() -> Vec<(vidcut_project::model::Placed, (i64, i64))>,
    ) {
        let edition = rows.iter().map(|o| stage.edition(o)).max().unwrap_or(0);
        let rows: Vec<RowNo> = rows.iter().map(|o| o.row()).collect();
        let bent = self.assets.elastic_view;
        let same = |was: &KeysFrom| was.edition == edition && was.bent == bent && was.rows == rows;
        stage.items(self.spot(), of, same, || {
            let clips = spans().into_iter();
            let items = clips
                .flat_map(|(c, span)| {
                    key_items(self.p.tracks(sheet_id).at_place(c), c.no(), span, bent)
                })
                .collect();
            let from = KeysFrom {
                rows: rows.clone(),
                edition,
                bent,
            };
            (from, items)
        });
    }

    fn chosen<'b>(&self, sheet_id: &SheetId, places: impl IntoIterator<Item = &'b Place>) {
        let (keys, scale) = (self.assets.keys, self.scale);
        if !self.look.volume || keys.is_empty() {
            return;
        }
        let least = (LEAST_NARROW / scale.ppf).ceil() as i32;
        for x in places.into_iter().filter(|x| x.end - x.start >= least) {
            let keyed = |c: &Timed<&Clip>| c.audio.as_ref().is_some_and(|a| a.is_keyed());
            let Some(c) = self.p.tracks(sheet_id).numbered(x.clip()).filter(keyed) else {
                continue;
            };
            let Some(band) = sound_band(&self.room(sheet_id, &c), scale, c) else {
                continue;
            };
            let [left, right] = [x.start, x.end].map(|at| scale.xf(i64::from(at)));
            let shown = Rect::from_x_y_ranges(left..=right, band.y_range()).expand(1.0);
            let shown = shown.intersect(self.tr.rect);
            let painter = (self.painter).with_clip_rect(shown.intersect(self.painter.clip_rect()));
            chosen_keys(&painter, band, scale, c, keys);
        }
    }

    fn room(&self, sheet_id: &SheetId, c: &Clip) -> TrackRect {
        let rect = self.tr.rect;
        let heard = || c.audio.is_some() || self.heard && sound_of(self.p, sheet_id, c).is_some();
        let sound_only = self.assets.trims_sound(c) && heard();
        let audio_top = match sound_only {
            true => rect.top(),
            false => self.tr.audio_top,
        };
        TrackRect { rect, audio_top }
    }

    fn laid(
        &self,
        sheet_id: &SheetId,
        stage: &mut Stage<'_>,
        no: usize,
        c: Timed<&'a Clip>,
    ) -> Laid<'a> {
        let (tr, scale) = (self.room(sheet_id, &c), self.scale);
        let TrackRect { rect, audio_top } = tr;
        let x0 = scale.xf(c.start);
        let x1 = scale.xf(c.end()).max(x0 + 1.0);
        let seen = Rect::from_x_y_ranges((x0 - 1.0)..=(x1 + 1.0), rect.y_range());
        Laid {
            c,
            detail: self.detail(sheet_id, stage, no, c),
            tr,
            video: Rect::from_x_y_ranges(x0..=x1, rect.top()..=audio_top - 1.0),
            own: self.painter.clip_rect().intersect(rect).intersect(seen),
        }
    }

    fn picture(&self, x: &Laid<'_>, markers: &[&Marker], pen: &mut Pen<'_>) {
        let Self {
            p, assets, scale, ..
        } = *self;
        let (c, own) = (x.c, x.own);
        let inner = x.video.shrink2(vec2(1.0, 1.0));
        match self.look.clip_view {
            ClipView::Thumbnail => thumbnails(pen, own, inner, p, &c, assets),
            ClipView::ColorStrip => {
                color_strip(pen, own, inner, scale, p, c, assets);
                marker_pips(pen, own, inner, scale, p, c, markers);
            }
            _ => filmstrip(pen, own, inner, scale, p, c, assets),
        }
        let media = c.media().and_then(|m| assets.pool.get(m));
        if let Some(tint) = c.shown_color(media).and_then(theme::clip_color) {
            let round = f32::from(theme::clip_corners().nw);
            pen.fill(own, parted(x.video), round, tint.gamma_multiply(0.35));
        }
    }

    fn title(&self, x: &Laid<'_>) {
        let (ctx, sheet) = (self.painter.ctx(), self.assets.sheet);
        let Some(texture) = self.assets.titles.of(ctx, self.p, sheet, &x.c) else {
            return;
        };
        let inner = x.video.shrink2(vec2(1.0, 1.0));
        let aspect = self.p.width() as f32 / self.p.height().max(1) as f32;
        let w = (inner.height() * aspect).min(inner.width());
        self.painter.with_clip_rect(x.own.intersect(inner)).image(
            texture,
            Rect::from_min_size(inner.min, vec2(w, inner.height())),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }
}

fn parted(r: Rect) -> Rect {
    if r.width() >= 2.0 {
        r.shrink2(vec2(0.5, 0.0))
    } else {
        r
    }
}

fn key_items<'a>(
    c: Timed<&'a Clip>,
    no: ClipNo,
    span: (i64, i64),
    bent: Option<ClipId>,
) -> impl Iterator<Item = Item> + 'a {
    let how = Keyed {
        pictured: c.video,
        retimed: c.speed.as_ref().is_some_and(|s| s.sections.len() > 1),
        bent: bent == Some(c.id) && elastic(&c),
    };
    let clip = is_keyed(&c).then(|| Item::keyed(span, no, how, theme::KEY_ON));
    let keys = c.clip.audio.iter().flat_map(|a| a.gain_keys.iter());
    let keys =
        keys.map(move |k| Item::volume_key(span, no, c.key_time(k.frame), volume_level(k.value)));
    clip.into_iter().chain(keys)
}

fn chosen_keys(
    painter: &Painter,
    band: Rect,
    scale: &Scale,
    c: Timed<&Clip>,
    chosen: &[(ClipId, i64)],
) {
    let Some(a) = c.audio.as_ref().filter(|a| a.is_keyed()) else {
        return;
    };
    let accent = theme::colors().accent;
    for (i, k) in a.gain_keys.iter().enumerate() {
        let Some(at) = key_point(band, scale, c, k).filter(|_| chosen_on(chosen, &c, k.frame))
        else {
            continue;
        };
        for out in [false, true] {
            if let Some(h) = handle_point(band, scale, c, i, out) {
                painter.line_segment([at, h], Stroke::new(1.0, accent));
                painter.circle_filled(h, 2.5, accent);
            }
        }
        let diamond = vec![
            at + vec2(0.0, -4.0),
            at + vec2(4.0, 0.0),
            at + vec2(0.0, 4.0),
            at + vec2(-4.0, 0.0),
        ];
        painter.add(egui::Shape::convex_polygon(
            diamond,
            accent,
            Stroke::new(1.0, Color32::from_black_alpha(180)),
        ));
    }
}

struct Strip<'a> {
    media: &'a Media,
    tile_w: f32,
    height: u32,
    width: u32,
}

impl<'a> Strip<'a> {
    fn of(ppp: f32, rect: Rect, c: &Clip, assets: &Assets<'a>) -> Option<Self> {
        let media = c.media().and_then(|m| assets.pool.get(m))?;
        let aspect = media.aspect().unwrap_or(16.0 / 9.0);
        let height = tiles::tile_height(rect.height() * ppp);
        Some(Self {
            media,
            tile_w: (rect.height() * aspect).max(8.0),
            height,
            width: (height as f32 * aspect).round().max(1.0) as u32,
        })
    }

    fn picture(&self, p: &Project, assets: &Assets, frame: i64, span: i64) -> Option<Picture> {
        let (tiles, height) = (assets.tiles?, self.height);
        let media = self.media.id;
        tiles.held(media, height, frame).or_else(|| {
            let key = TileKey {
                of: Tiled::Media(media),
                frame,
                height,
            };
            tiles
                .want(p, self.media, &key, self.width)
                .or_else(|| tiles.nearest(media, height, frame, span))
                .or_else(|| tiles.nearest_any_height(media, frame))
        })
    }
}

fn thumbnails(pen: &mut Pen<'_>, own: Rect, rect: Rect, p: &Project, c: &Clip, assets: &Assets) {
    let Some(s) = Strip::of(pen.ppp, rect, c, assets) else {
        return;
    };
    let pace = c.pace();
    let last = (c.duration - 1).max(0) as f64;
    let both = rect.width() >= s.tile_w * 2.0;
    for (x, edge) in [(rect.left(), 0.0), (rect.right() - s.tile_w, last)] {
        if edge > 0.0 && !both {
            continue;
        }
        let frame = tiles::tile_frame(c.source_in, c.phase, &pace, edge, c.duration);
        if let Some(picture) = s.picture(p, assets, frame, 1) {
            let tile = Rect::from_min_size(pos2(x, rect.top()), vec2(s.tile_w, rect.height()));
            pen.picture(own, tile, &picture, Color32::from_white_alpha(225));
        }
    }
}

fn color_strip(
    pen: &mut Pen<'_>,
    own: Rect,
    rect: Rect,
    scale: &Scale,
    p: &Project,
    c: Timed<&Clip>,
    assets: &Assets,
) {
    if let Some(tiles) = assets.tiles
        && let Some(media) = c.media().and_then(|m| assets.pool.get(m))
        && let Some(strip) = tiles.color_strip(p, media)
    {
        let clip_rect = own.intersect(rect);
        let step = 3.0f32;
        let mut x = rect.left().max(clip_rect.left());
        let right = rect.right().min(clip_rect.right());
        while x < right {
            let x_end = (x + step).min(right);
            let t_frame = (scale.frame(0.5 * (x + x_end)).round() as i64)
                .clamp(c.start, (c.end() - 1).max(c.start));
            let src_frame = c.source_at(t_frame).max(0);
            if let Some([r, g, b]) = strip.sample_color(src_frame) {
                let band = Rect::from_x_y_ranges(x..=x_end, rect.y_range());
                pen.fill(own, band, 0.0, Color32::from_rgb(r, g, b));
            }
            x += step;
        }
    }
}

fn marker_pips(
    pen: &mut Pen<'_>,
    own: Rect,
    rect: Rect,
    scale: &Scale,
    p: &Project,
    c: Timed<&Clip>,
    markers: &[&Marker],
) {
    let marker_h = (rect.height() * 0.25).clamp(2.0, 4.0);
    let mut draw_pip = |at_frame: i64, color_name: &str| {
        if at_frame >= c.start && at_frame < c.end() {
            let mx = scale.xf(at_frame);
            if mx >= rect.left() && mx <= rect.right() {
                let pip = Rect::from_min_size(pos2(mx - 1.0, rect.top()), vec2(2.0, marker_h));
                pen.fill(own, pip, 0.0, marker_color(color_name));
            }
        }
    };
    for mk in markers {
        draw_pip(mk.at, &mk.color);
    }
    for (mk, on) in lookup::clip_markers::placed(p, c) {
        draw_pip(on.start, &mk.color);
    }
}

fn filmstrip(
    pen: &mut Pen<'_>,
    own: Rect,
    rect: Rect,
    scale: &Scale,
    p: &Project,
    c: Timed<&Clip>,
    assets: &Assets,
) {
    let Some(s) = Strip::of(pen.ppp, rect, &c, assets) else {
        return;
    };
    let tile_w = s.tile_w;
    let pace = c.pace();
    let fastest = pace.map.iter().map(|s| s.speed.abs()).fold(0.0, f64::max);
    let span = (f64::from(tile_w) / scale.ppf * fastest).ceil().max(1.0) as i64;
    let clip_rect = own.intersect(rect);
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
        let frame = tiles::tile_frame(c.source_in, c.phase, &pace, edge, c.duration);
        if let Some(picture) = s.picture(p, assets, frame, span) {
            let tile = Rect::from_min_size(pos2(x, rect.top()), vec2(tile_w, rect.height()));
            pen.picture(own, tile, &picture, Color32::from_white_alpha(225));
        }
        x += tile_w;
    }
}

pub(crate) fn wave_columns(
    painter: &Painter,
    rect: Rect,
    style: vidcut_commands::WaveformStyle,
    column_at: impl Fn(f32) -> Option<vidcut_project::waveform::Column>,
) {
    let visible = painter.clip_rect().intersect(rect);
    if visible.width() <= 0.0 {
        return;
    }
    let colors = theme::colors();
    let band_colors = theme::waveform_bands(style, colors.audio);
    let mut x = visible.left().floor();
    while x < visible.right() {
        if let Some(col) = column_at(x) {
            paint_wave_column(
                painter,
                x + 0.5,
                column_bounds(rect, true, (col.lo, col.hi)),
                col.bands,
                band_colors,
                colors.waveform,
            );
        }
        x += 1.0;
    }
}

pub(super) fn band_fractions(bands: [f32; 3]) -> Option<(f32, f32)> {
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

pub(crate) fn paint_wave_column(
    painter: &Painter,
    x: f32,
    (top, bottom, anchor): (f32, f32, f32),
    bands: [f32; 3],
    colors: Option<[Color32; 3]>,
    fallback: Color32,
) {
    let Some(([low_c, mid_c, high_c], (f_low, f_mid))) = colors.zip(band_fractions(bands)) else {
        painter.line_segment([pos2(x, top), pos2(x, bottom)], Stroke::new(1.0, fallback));
        return;
    };
    let span = |frac: f32| {
        [
            pos2(x, anchor + (top - anchor) * frac),
            pos2(x, anchor + (bottom - anchor) * frac),
        ]
    };
    if f_mid < 1.0 {
        painter.line_segment([pos2(x, top), pos2(x, bottom)], Stroke::new(1.0, high_c));
    }
    if f_mid > f_low {
        painter.line_segment(span(f_mid), Stroke::new(1.0, mid_c));
    }
    if f_low > 0.0 {
        painter.line_segment(span(f_low), Stroke::new(1.0, low_c));
    }
}

pub(super) fn column_bounds(rect: Rect, centered: bool, (lo, hi): (f32, f32)) -> (f32, f32, f32) {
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

pub(super) fn playhead_shadow_span(at: f64, pre: u32, post: u32) -> Option<(f64, f64)> {
    let (pre, post) = (f64::from(pre), f64::from(post));
    (pre + post > 0.0).then_some((at - pre, at + post))
}

pub(super) fn playhead_shadow(painter: &Painter, left: f32, right: f32, ruler: Rect, bottom: f32) {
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

pub(crate) fn playhead(painter: &Painter, x: f32, ruler: Rect, bottom: f32, color: Color32) {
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

pub(super) fn preview(
    painter: &Painter,
    rows: &Rows,
    scale: &Scale,
    p: &Project,
    sheet_id: &SheetId,
    pv: &Preview,
) {
    let row = pv.row.unwrap_or_else(|| {
        p.tracks(sheet_id).id_of_slot(TrackSlot::MAIN).map_or(
            PreviewRow::Track(DropTarget::New(TrackKind::Video)),
            PreviewRow::from,
        )
    });
    let (tr, new_label) = rows.rect_of_preview(p, sheet_id, row);
    let rect = tr.rect;
    let new_track = new_label.is_some();
    let mut painter = painter.clone();
    if new_track {
        painter.set_clip_rect(painter.clip_rect().union(rect));
    }
    let painter = &painter;
    if let Some(label) = new_label.filter(|_| pv.ghost.is_some() || pv.request.is_some()) {
        painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_white_alpha(18));
        painter.text(
            pos2(rows.area.left() + 4.0, rect.center().y),
            Align2::LEFT_CENTER,
            format!("new track {label}"),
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
            if let Some(c) = p.clip(sheet_id, *id) {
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

pub(crate) fn marquee(painter: &Painter, rect: Rect) {
    painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_white_alpha(20));
    painter.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, Color32::from_white_alpha(120)),
        StrokeKind::Inside,
    );
}

pub(super) fn selection_ranges(
    painter: &Painter,
    rows: &Rows,
    scale: &Scale,
    ranges: &[vidcut_commands::FrameRange],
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
pub(super) enum TrimPointer {
    End,
    Start,
    Roll,
}

pub(super) fn trim_pointer(painter: &Painter, at: Pos2, kind: TrimPointer) {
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

pub(super) fn marks(
    painter: &Painter,
    rows: &Rows,
    scale: &Scale,
    p: &Project,
    sheet_id: &SheetId,
    m: &crate::frame::dialogs::history::Marks,
) {
    let accent = theme::colors().accent;
    let fill = accent.gamma_multiply(0.22 * m.strength);
    let edge = Stroke::new(1.5, accent.gamma_multiply(m.strength));
    for row in &rows.rows {
        let r = row.rect.rect;
        let (a, b) = scale.visible(r.left() - 2.0, r.right());
        let band = |(from, to): (i64, i64)| {
            let x = scale.xf(from)..=scale.xf(to).max(scale.xf(from) + 2.0);
            Rect::from_x_y_ranges(x, r.y_range())
        };
        let track_id = match row.track {
            crate::panels::timeline::RowTrack::Track(id) => {
                vidcut_project::model::AnyTrackId::Track(id)
            }
            crate::panels::timeline::RowTrack::Subtitle(id) => {
                vidcut_project::model::AnyTrackId::Subtitle(id)
            }
        };
        let own = m.lit.on(track_id, a - 1, b + 1);
        for span in m.lit.everywhere(a - 1, b + 1).chain(own) {
            painter.rect_filled(band(span), CornerRadius::ZERO, fill);
        }
        let Some(t) = row
            .track
            .track()
            .and_then(|id| p.tracks(sheet_id).by_id(id))
        else {
            continue;
        };
        let shown = t.clips.within(a - 1, b + 1);
        for c in shown.iter().filter(|c| m.lit.clips.contains(&c.id)) {
            let clip = Rect::from_x_y_ranges(scale.xf(c.start)..=scale.xf(c.end()), r.y_range());
            painter.rect_stroke(
                clip.shrink(1.0),
                3.0,
                Stroke::new(2.0, accent.gamma_multiply(m.strength)),
                StrokeKind::Inside,
            );
        }
        for span in m.lit.on(track_id, a - 1, b + 1) {
            painter.rect_stroke(band(span), 0.0, edge, StrokeKind::Inside);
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
    fn playhead_shadow_span_computes_default_single_frame_and_empty() {
        assert_eq!(playhead_shadow_span(10.0, 5, 5), Some((5.0, 15.0)));
        assert_eq!(playhead_shadow_span(10.0, 0, 1), Some((10.0, 11.0)));
        assert_eq!(playhead_shadow_span(10.0, 0, 0), None);
    }
}
