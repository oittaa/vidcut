use std::collections::{HashMap, HashSet};

use eframe::egui::{Pos2, Rect, pos2, vec2};
use vidcut_core::model::{Clip, Keyframe, Project, Track, TrackKind, Transition};
use vidcut_core::ops::{Edge, MAIN};
use vidcut_core::otio::transitions::Cuts;
use vidcut_core::validate::GAIN;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    pub origin: f64,
    pub ppf: f64,
}

impl Scale {
    pub fn fit(left: f32, width: f32, span: i64) -> Self {
        Self {
            origin: f64::from(left),
            ppf: f64::from(width.max(1.0)) / span.max(1) as f64,
        }
    }

    pub fn anchored(x: f32, frame: f64, ppf: f64) -> Self {
        Self {
            origin: f64::from(x) - frame * ppf,
            ppf,
        }
    }

    pub fn x(&self, frame: f64) -> f32 {
        (self.origin + frame * self.ppf) as f32
    }

    pub fn xf(&self, frame: i64) -> f32 {
        self.x(frame as f64)
    }

    pub fn frame(&self, x: f32) -> f64 {
        (f64::from(x) - self.origin) / self.ppf
    }

    pub fn boundary(&self, x: f32) -> i64 {
        self.frame(x).round() as i64
    }

    pub fn under(&self, x: f32) -> i64 {
        self.frame(x).floor() as i64
    }

    pub fn visible(&self, left: f32, right: f32) -> (i64, i64) {
        (
            self.frame(left).floor() as i64,
            self.frame(right).ceil() as i64,
        )
    }
}

pub fn covered(scale: &Scale, span: (i64, i64), next: Option<(i64, i64)>) -> bool {
    let thin = |(a, b): (i64, i64)| scale.xf(b) - scale.xf(a) < 1.0;
    let column = |(a, _): (i64, i64)| scale.xf(a).floor();
    thin(span) && next.is_some_and(|n| thin(n) && column(n) == column(span))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackRect {
    pub rect: Rect,
    pub audio_top: f32,
}

impl TrackRect {
    pub fn new(rect: Rect, audio_share: f32) -> Self {
        Self {
            rect,
            audio_top: rect.bottom() - (rect.height() * audio_share).round(),
        }
    }

    pub fn in_audio(&self, y: f32) -> bool {
        y >= self.audio_top
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub track: String,
    pub rect: TrackRect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rows {
    pub rows: Vec<Row>,
    pub area: Rect,
    pub bands: Bands,
    pub audio_page: bool,
    pub layers: bool,
    pub layered: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Bands {
    sounds: HashMap<String, String>,
}

impl Bands {
    pub fn of(p: &Project) -> Self {
        profiling::scope!("Bands::of");
        let videos: Vec<&Track> = p
            .tracks_of(TrackKind::Video)
            .into_iter()
            .map(|i| &p.tracks[i])
            .collect();
        let pictures = pictures(p);
        let mut sounds: HashMap<String, String> = HashMap::new();
        for t in &videos {
            for b in band(p, t) {
                sounds
                    .entry(b.sound.id.clone())
                    .or_insert_with(|| t.id.clone());
            }
        }
        for t in &videos {
            let Some(a) = over(p, t).and_then(|a| p.track(&a)) else {
                continue;
            };
            for c in a.clips.iter().filter(|c| sound_only(c, &pictures)) {
                sounds.entry(c.id.clone()).or_insert_with(|| t.id.clone());
            }
        }
        Self { sounds }
    }

    pub fn has(&self, id: &str) -> bool {
        self.sounds.contains_key(id)
    }

    pub fn row(&self, id: &str) -> Option<&str> {
        self.sounds.get(id).map(String::as_str)
    }
}

pub struct Banded<'a> {
    pub track: &'a Track,
    pub sound: &'a Clip,
    pub picture: &'a Clip,
}

pub fn band<'a>(p: &'a Project, t: &'a Track) -> Vec<Banded<'a>> {
    profiling::function_scope!();
    if t.kind != TrackKind::Video {
        return Vec::new();
    }
    let mut top: HashMap<u32, (&Track, &Clip)> = HashMap::new();
    for i in p.tracks_of(TrackKind::Audio) {
        let a = &p.tracks[i];
        for s in &a.clips {
            if let Some(l) = s.link {
                top.entry(l)
                    .and_modify(|e| {
                        if a.number() > e.0.number() {
                            *e = (a, s);
                        }
                    })
                    .or_insert((a, s));
            }
        }
    }
    t.clips
        .iter()
        .filter_map(|c| {
            let &(track, sound) = top.get(&c.link?)?;
            Some(Banded {
                track,
                sound,
                picture: c,
            })
        })
        .collect()
}

pub fn sounds(c: &Clip) -> bool {
    c.audio.is_some() || c.is_sound_block()
}

pub fn heard_on(p: &Project, t: &Track) -> Vec<String> {
    if t.kind != TrackKind::Video {
        return Vec::new();
    }
    let links: HashSet<u32> = t.clips.iter().filter_map(|c| c.link).collect();
    p.tracks_of(TrackKind::Audio)
        .into_iter()
        .map(|i| &p.tracks[i])
        .filter(|a| {
            a.clips
                .iter()
                .any(|c| c.link.is_some_and(|l| links.contains(&l)))
        })
        .map(|a| a.id.clone())
        .collect()
}

pub fn over(p: &Project, t: &Track) -> Option<String> {
    profiling::function_scope!();
    let lowest = heard_on(p, t)
        .into_iter()
        .min_by_key(|id| p.track(id).map_or(usize::MAX, Track::number));
    lowest.or_else(|| {
        p.tracks_of(TrackKind::Audio)
            .into_iter()
            .map(|i| &p.tracks[i])
            .filter(|_| t.id == MAIN)
            .min_by_key(|a| a.number())
            .map(|a| a.id.clone())
    })
}

fn pictures(p: &Project) -> HashSet<u32> {
    p.tracks_of(TrackKind::Video)
        .into_iter()
        .flat_map(|i| p.tracks[i].clips.iter().filter_map(|c| c.link))
        .collect()
}

fn sound_only(c: &Clip, pictures: &HashSet<u32>) -> bool {
    c.link.is_none_or(|l| !pictures.contains(&l))
}

fn own_rows(p: &Project) -> HashSet<&str> {
    let label = p
        .track(MAIN)
        .and_then(|v| over(p, v))
        .and_then(|a| p.track(&a))
        .map_or(0, Track::number);
    let pictures = pictures(p);
    p.tracks_of(TrackKind::Audio)
        .into_iter()
        .map(|i| &p.tracks[i])
        .filter(|t| t.number() > label && !t.clips.is_empty())
        .filter(|t| t.clips.iter().all(|c| sound_only(c, &pictures)))
        .map(|t| t.id.as_str())
        .collect()
}

pub fn band_hit(
    p: &Project,
    rows: &Rows,
    t: &Track,
    scale: &Scale,
    tr: &TrackRect,
    pos: Pos2,
) -> Option<Hit> {
    if !tr.rect.contains(pos) || tr.audio_top <= tr.rect.top() || !tr.in_audio(pos.y) {
        return None;
    }
    band(p, t)
        .into_iter()
        .filter(|b| rows.bands.has(&b.sound.id))
        .flat_map(|b| {
            [
                (b.picture, Edge::Tail, b.sound.end()),
                (b.picture, Edge::Head, b.sound.start),
            ]
        })
        .map(|(c, edge, at)| (c, edge, (pos.x - scale.xf(at)).abs()))
        .filter(|&(.., away)| away <= AUDIO_EDIT)
        .min_by(|x, y| x.2.total_cmp(&y.2))
        .map(|(c, edge, _)| Hit::AudioEdit {
            clip: c.id.clone(),
            edge,
        })
}

pub const NEW_TRACK_STRIP: f32 = 14.0;

pub const MARK_BAND: f32 = 12.0;

pub fn is_subtitle(track: &str) -> bool {
    track.starts_with('S')
}

const ENLARGE: f32 = 3.0;
const ENLARGED_MIN: f32 = 180.0;

pub struct Heights<'a> {
    pub of: &'a dyn Fn(&Track) -> f32,
    pub subtitle: Option<f32>,
    pub fit: bool,
}

impl Rows {
    #[allow(clippy::too_many_arguments)]
    pub fn layout(
        p: &Project,
        area: Rect,
        heights: Heights,
        min: f32,
        strip: f32,
        enlarged: Option<&str>,
        lift: f32,
        linked: bool,
    ) -> Self {
        profiling::function_scope!();
        let mut order: Vec<(&str, f32, f32)> = match heights.subtitle {
            Some(h) => p
                .subtitles
                .iter()
                .rev()
                .map(|t| (t.id.as_str(), h, 0.0))
                .collect(),
            None => Vec::new(),
        };
        let share = |t: &'_ Track| match t.kind {
            TrackKind::Audio => 1.0,
            TrackKind::Video if !linked => 0.0,
            TrackKind::Video if t.id == MAIN => 0.32,
            TrackKind::Video => 0.3,
        };
        let (bands, rowed) = if linked {
            (Bands::of(p), own_rows(p))
        } else {
            (Bands::default(), HashSet::new())
        };
        order.extend(
            p.tracks_of(TrackKind::Video)
                .into_iter()
                .rev()
                .chain(p.tracks_of(TrackKind::Audio))
                .map(|i| &p.tracks[i])
                .filter(|t| !linked || t.kind != TrackKind::Audio || rowed.contains(t.id.as_str()))
                .map(|t| (t.id.as_str(), (heights.of)(t), share(t))),
        );
        let mut rows = Self::stack(&order, area, min, strip, enlarged, heights.fit);
        let over = (rows.used() - (area.height() - strip).max(1.0)).max(0.0);
        rows.lift(area.bottom() + 1.0 - rows.used() + lift.clamp(0.0, over));
        Self { bands, ..rows }
    }

    pub fn audio_page(p: &Project, area: Rect, height: f32, strip: f32, lift: f32) -> Self {
        let order: Vec<(&str, f32, f32)> = p
            .tracks_of(TrackKind::Audio)
            .into_iter()
            .map(|i| (p.tracks[i].id.as_str(), height, 1.0))
            .collect();
        let mut rows = Self::stack(&order, area, height, strip, None, true);
        let over = (rows.used() - (area.height() - strip).max(1.0)).max(0.0);
        rows.lift(area.top() - over + lift.clamp(0.0, over));
        Self {
            audio_page: true,
            ..rows
        }
    }

    pub fn none(area: Rect) -> Self {
        Self {
            rows: Vec::new(),
            area,
            bands: Bands::default(),
            audio_page: false,
            layers: false,
            layered: false,
        }
    }

    fn lift(&mut self, top: f32) {
        let dy = top - self.rows.first().map_or(top, |r| r.rect.rect.top());
        for r in &mut self.rows {
            r.rect.rect = r.rect.rect.translate(vec2(0.0, dy));
            r.rect.audio_top += dy;
        }
    }

    fn stack(
        order: &[(&str, f32, f32)],
        area: Rect,
        min: f32,
        strip: f32,
        enlarged: Option<&str>,
        fit: bool,
    ) -> Self {
        let big = order.iter().position(|t| Some(t.0) == enlarged);
        let want: Vec<f32> = order
            .iter()
            .enumerate()
            .map(|(i, &(_, h, _))| {
                if Some(i) == big {
                    (h * ENLARGE).max(ENLARGED_MIN)
                } else {
                    h
                }
            })
            .collect();
        let room = (area.height() - strip).max(1.0);
        let total: f32 = want.iter().sum();
        let kept = big.map_or(0.0, |b| want[b]);
        let factor = if fit && total > room {
            ((room - kept) / (total - kept)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let mut heights: Vec<f32> = want.iter().map(|h| (h * factor).floor().max(min)).collect();
        if let Some(b) = big {
            let others: f32 = heights.iter().sum::<f32>() - heights[b];
            heights[b] = if fit && total > room {
                (room - others).floor().max(min)
            } else if !fit {
                want[b].min(room.max(min))
            } else {
                want[b]
            };
        }
        let mut y = area.top();
        let rows = order
            .iter()
            .zip(heights)
            .map(|(&(id, _, share), h)| {
                let rect =
                    Rect::from_min_max(pos2(area.left(), y), pos2(area.right(), y + h - 1.0));
                y += h;
                Row {
                    track: id.to_string(),
                    rect: TrackRect::new(rect, share),
                }
            })
            .collect();
        Self {
            rows,
            ..Self::none(area)
        }
    }

    pub fn get(&self, track: &str) -> Option<&Row> {
        self.rows.iter().find(|r| r.track == track)
    }

    pub fn at(&self, y: f32) -> Option<&Row> {
        if y < self.area.top() || y > self.area.bottom() {
            return None;
        }
        self.rows
            .iter()
            .find(|r| r.rect.rect.top() <= y && y <= r.rect.rect.bottom())
    }

    pub fn used(&self) -> f32 {
        match (self.rows.first(), self.rows.last()) {
            (Some(a), Some(b)) => b.rect.rect.bottom() + 1.0 - a.rect.rect.top(),
            _ => 0.0,
        }
    }

    pub fn overflow(&self, strip: f32) -> f32 {
        (self.used() - (self.area.height() - strip).max(1.0)).max(0.0)
    }

    pub fn span(&self) -> (f32, f32) {
        (
            self.rows
                .first()
                .map_or(self.area.top(), |r| r.rect.rect.top()),
            self.rows
                .last()
                .map_or(self.area.top(), |r| r.rect.rect.bottom()),
        )
    }

    pub fn reaches(&self, pos: Pos2) -> bool {
        Rect::from_min_max(
            self.area.min - vec2(24.0, 0.0),
            self.area.max + vec2(24.0, 24.0),
        )
        .contains(pos)
    }

    pub fn target(&self, p: &Project, y: f32) -> Option<String> {
        if let Some(r) = self.at(y) {
            return (!is_subtitle(&r.track)).then(|| r.track.clone());
        }
        let (top, bottom) = self.span();
        let count = |k| p.tracks_of(k).len() + 1;
        if y < top && y >= self.area.top() - 4.0 && !self.audio_page {
            Some(format!("V{}", count(TrackKind::Video)))
        } else if y > bottom && y <= self.area.bottom() + 24.0 {
            Some(format!("A{}", count(TrackKind::Audio)))
        } else {
            None
        }
    }

    pub fn subtitle_target(&self, p: &Project, y: f32) -> Option<String> {
        let next = format!("S{}", p.subtitles.len() + 1);
        if let Some(r) = self.at(y) {
            return Some(if is_subtitle(&r.track) {
                r.track.clone()
            } else {
                p.subtitles.first().map_or(next, |t| t.id.clone())
            });
        }
        let (top, _) = self.span();
        (y < top && y >= self.area.top() - 4.0 && !self.audio_page).then_some(next)
    }

    pub fn phantom(&self, track: &str) -> TrackRect {
        let (top, bottom) = self.span();
        let rect = if track.starts_with('V') || is_subtitle(track) {
            Rect::from_min_max(
                pos2(
                    self.area.left(),
                    (top - NEW_TRACK_STRIP).max(self.area.top()),
                ),
                pos2(self.area.right(), top - 1.0),
            )
        } else {
            Rect::from_min_max(
                pos2(self.area.left(), bottom + 1.0),
                pos2(self.area.right(), bottom + NEW_TRACK_STRIP),
            )
        };
        TrackRect::new(rect, if track.starts_with('A') { 1.0 } else { 0.3 })
    }

    pub fn rect_of(&self, track: &str) -> TrackRect {
        self.get(track)
            .map_or_else(|| self.phantom(track), |r| r.rect)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    Clip(String),
    Edge(String, Edge),
    Roll { outgoing: String, incoming: String },
    Slip(String),
    AudioEdit { clip: String, edge: Edge },
    Empty,
}

const ROLL: f32 = 3.0;
const EDGE: f32 = 10.0;
const AUDIO_EDIT: f32 = 12.0;
const SLIP: f32 = 9.0;
const FADE_EDGE: f32 = 5.0;
pub const VOLUME_BAND: f32 = 20.0;
const VOLUME_INSET: f32 = 2.0;
const VOLUME_GRAB: f32 = 4.0;
pub const KEY_GRAB: f32 = 5.0;
pub const FADE_HANDLE: f32 = 4.0;

pub fn clips_in(track: &Track, a: i64, b: i64) -> std::ops::Range<usize> {
    let first = track.clips.partition_point(|c| c.end() <= a);
    let last = track.clips.partition_point(|c| c.start < b);
    first..last.max(first)
}

fn adjacent(a: &Clip, b: &Clip) -> bool {
    a.end() == b.start
}

pub fn slip_handle(tr: &TrackRect, scale: &Scale, c: &Clip) -> Option<Rect> {
    let (x0, x1) = (scale.xf(c.start), scale.xf(c.end()));
    if x1 - x0 < 48.0 {
        return None;
    }
    let banded = tr.audio_top > tr.rect.top();
    let band_bottom = if banded {
        tr.audio_top
    } else {
        tr.rect.bottom()
    };
    let top = speed_strip(tr, scale, c).map_or(tr.rect.top(), |s| s.bottom());
    let bottom = (tr.rect.top() + (band_bottom - tr.rect.top()) * 0.45).max(top + 12.0);
    let center = (x0 + x1) / 2.0;
    Some(Rect::from_x_y_ranges(
        center - SLIP..=center + SLIP,
        top..=bottom,
    ))
}

fn near_clips<'a>(track: &'a Track, scale: &Scale, pos: Pos2) -> &'a [Clip] {
    let frame = scale.frame(pos.x);
    let slack = (f64::from(EDGE) / scale.ppf).ceil() as i64 + 1;
    let range = clips_in(
        track,
        frame.floor() as i64 - slack,
        frame.ceil() as i64 + slack,
    );
    let range = range.start.saturating_sub(1)..(range.end + 1).min(track.clips.len());
    &track.clips[range]
}

pub fn hit(track: &Track, scale: &Scale, tr: &TrackRect, pos: Pos2) -> Hit {
    if !tr.rect.contains(pos) {
        return Hit::Empty;
    }
    if track.kind == TrackKind::Audio {
        let near = near_clips(track, scale, pos)
            .iter()
            .filter(|c| sounds(c) && c.link.is_some())
            .flat_map(|c| [(c, Edge::Tail, c.end()), (c, Edge::Head, c.start)])
            .map(|(c, edge, at)| (c, edge, (pos.x - scale.xf(at)).abs()))
            .filter(|&(.., away)| away <= AUDIO_EDIT)
            .min_by(|x, y| x.2.total_cmp(&y.2));
        if let Some((c, edge, _)) = near {
            return Hit::AudioEdit {
                clip: c.id.clone(),
                edge,
            };
        }
    }
    hit_clips(track, scale, tr, pos)
}

pub fn hit_clips(track: &Track, scale: &Scale, tr: &TrackRect, pos: Pos2) -> Hit {
    if !tr.rect.contains(pos) {
        return Hit::Empty;
    }
    let clips = near_clips(track, scale, pos);
    for w in clips.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if !adjacent(a, b) {
            continue;
        }
        let x = scale.xf(a.end());
        let edge = EDGE
            .min((scale.xf(a.end()) - scale.xf(a.start)) / 3.0)
            .max(ROLL + 1.0);
        let d = pos.x - x;
        if d.abs() <= ROLL {
            return Hit::Roll {
                outgoing: a.id.clone(),
                incoming: b.id.clone(),
            };
        }
        if -edge <= d && d < -ROLL {
            return Hit::Edge(a.id.clone(), Edge::Tail);
        }
        let edge_b = EDGE
            .min((scale.xf(b.end()) - scale.xf(b.start)) / 3.0)
            .max(ROLL + 1.0);
        if ROLL < d && d <= edge_b {
            return Hit::Edge(b.id.clone(), Edge::Head);
        }
    }
    for c in clips {
        let (x0, x1) = (scale.xf(c.start), scale.xf(c.end()));
        if pos.x < x0 - ROLL || pos.x > x1 + ROLL {
            continue;
        }
        let edge = EDGE.min((x1 - x0) / 3.0);
        if pos.x - x0 <= edge && pos.x >= x0 - ROLL {
            return Hit::Edge(c.id.clone(), Edge::Head);
        }
        if x1 - pos.x <= edge && pos.x <= x1 + ROLL {
            return Hit::Edge(c.id.clone(), Edge::Tail);
        }
        if pos.x < x0 || pos.x >= x1 {
            continue;
        }
        if speed_labels(tr, scale, c)
            .iter()
            .any(|l| l.rect.contains(pos))
        {
            return Hit::Clip(c.id.clone());
        }
        if slip_handle(tr, scale, c).is_some_and(|h| h.contains(pos)) {
            return Hit::Slip(c.id.clone());
        }
        return Hit::Clip(c.id.clone());
    }
    Hit::Empty
}

pub fn sound_band(tr: &TrackRect, scale: &Scale, c: &Clip) -> Option<Rect> {
    c.audio.as_ref()?;
    let (ra, rb) = (c.start, c.end());
    let (a0, a1) = (scale.xf(ra), scale.xf(rb).max(scale.xf(ra) + 1.0));
    Some(Rect::from_x_y_ranges(
        a0..=a1,
        tr.audio_top..=tr.rect.bottom(),
    ))
}

pub const SPEED_STRIP: f32 = 16.0;
const SPEED_LABEL: f32 = 52.0;

pub struct SpeedLabel {
    pub at: i64,
    pub speed: f64,
    pub rect: Rect,
}

pub fn speed_strip(tr: &TrackRect, scale: &Scale, c: &Clip) -> Option<Rect> {
    c.speed.as_ref().filter(|s| s.sections.len() > 1)?;
    let band = if c.video {
        let (x0, x1) = (scale.xf(c.start), scale.xf(c.end()));
        Rect::from_x_y_ranges(x0..=x1, tr.rect.top()..=tr.audio_top - 1.0)
    } else {
        sound_band(tr, scale, c)?
    };
    (band.height() >= 2.0 * SPEED_STRIP)
        .then(|| Rect::from_x_y_ranges(band.x_range(), band.top()..=band.top() + SPEED_STRIP))
}

pub fn elastic(c: &Clip) -> bool {
    c.takes_speed() && c.audio.as_ref().is_some_and(|a| !a.elastic_wave.is_off())
}

pub fn elastic_strip(tr: &TrackRect, scale: &Scale, c: &Clip) -> Option<Rect> {
    if !elastic(c) {
        return None;
    }
    let band = sound_band(tr, scale, c)?;
    (band.height() >= 2.0 * SPEED_STRIP)
        .then(|| Rect::from_x_y_ranges(band.x_range(), band.top()..=band.top() + SPEED_STRIP))
}

pub fn elastic_close(strip: Rect) -> Rect {
    Rect::from_min_size(strip.min, vec2(SPEED_STRIP, SPEED_STRIP))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OnElastic {
    Close,
    Key(i64),
    Edge(i64),
    Clip(i64),
}

const ELASTIC_KEY: f32 = 5.0;
const ELASTIC_EDGE: f32 = 4.0;

pub fn elastic_target(
    t: &Track,
    scale: &Scale,
    tr: &TrackRect,
    pos: Pos2,
    view: Option<&str>,
) -> Option<(String, OnElastic)> {
    let f = scale.under(pos.x);
    let near = &t.clips[clips_in(t, f - 1, f + 2)];
    let open = || {
        near.iter()
            .filter(|c| elastic(c) && view == Some(c.id.as_str()))
    };
    let band = |c: &Clip, grow: f32| {
        sound_band(tr, scale, c).is_some_and(|b| b.expand2(vec2(grow, 0.0)).contains(pos))
    };
    let c = (open().find(|c| band(c, 0.0))).or_else(|| open().find(|c| band(c, ELASTIC_EDGE)))?;
    let strip = elastic_strip(tr, scale, c)?;
    if elastic_close(strip).contains(pos) {
        return Some((c.id.clone(), OnElastic::Close));
    }
    let key = elastic_keys(c)
        .into_iter()
        .filter(|_| strip.y_range().contains(pos.y))
        .find(|&k| (scale.xf(k) - pos.x).abs() <= ELASTIC_KEY);
    let edge = [c.start, c.end()]
        .into_iter()
        .find(|&e| (scale.xf(e) - pos.x).abs() <= ELASTIC_EDGE);
    let on = match (key, edge) {
        (Some(k), _) => OnElastic::Key(k),
        (None, Some(e)) => OnElastic::Edge(e),
        (None, None) => OnElastic::Clip(f),
    };
    Some((c.id.clone(), on))
}

pub fn elastic_keys(c: &Clip) -> Vec<i64> {
    c.speed.as_ref().map_or(Vec::new(), |s| {
        s.keyframes()
            .iter()
            .map(|k| c.start + k.frame - s.skip)
            .filter(|t| (c.start..=c.end()).contains(t))
            .collect()
    })
}

pub fn speed_keyframes(c: &Clip) -> Vec<i64> {
    c.speed.as_ref().map_or(Vec::new(), |s| {
        s.keyframes()
            .iter()
            .map(|k| c.start + k.frame - s.skip)
            .filter(|t| (c.start + 1..c.end()).contains(t))
            .collect()
    })
}

pub fn speed_labels(tr: &TrackRect, scale: &Scale, c: &Clip) -> Vec<SpeedLabel> {
    let (Some(strip), Some(s)) = (speed_strip(tr, scale, c), c.speed.as_ref()) else {
        return Vec::new();
    };
    let (left, right) = (
        strip.left().max(tr.rect.left()),
        strip.right().min(tr.rect.right()),
    );
    let frame = |at: i64| (c.start + at - s.skip).clamp(c.start, c.end());
    let map = &s.sections;
    map.iter()
        .enumerate()
        .filter_map(|(i, x)| {
            let a = if i == 0 { c.start } else { frame(x.at) };
            let b = map.get(i + 1).map_or(c.end(), |n| frame(n.at));
            let (l, r) = (scale.xf(a).max(left), scale.xf(b).min(right));
            (b > a && r - l >= SPEED_LABEL + 4.0).then(|| SpeedLabel {
                at: a,
                speed: x.speed,
                rect: Rect::from_center_size(
                    pos2((l + r) / 2.0, strip.center().y),
                    vec2(SPEED_LABEL, SPEED_STRIP),
                ),
            })
        })
        .collect()
}

pub fn speed_label_at(
    p: &Project,
    rows: &Rows,
    scale: &Scale,
    pos: Pos2,
) -> Option<(String, SpeedLabel)> {
    let r = rows.at(pos.y)?;
    let t = p.track(&r.track)?;
    let f = scale.under(pos.x);
    let c = t.clips[clips_in(t, f, f + 1)].first()?;
    speed_labels(&r.rect, scale, c)
        .into_iter()
        .find(|l| l.rect.contains(pos))
        .map(|l| (c.id.clone(), l))
}

pub fn volume_level(gain_db: f64) -> f64 {
    let (lo, hi) = (*GAIN.start(), *GAIN.end());
    let zero = lo / (lo - hi);
    let g = gain_db.clamp(lo, hi);
    let (x, room) = if g >= 0.0 {
        (g / hi, 1.0 - zero)
    } else {
        (-g / lo, zero)
    };
    zero + room * x * (2.0 - x.abs())
}

pub fn volume_gain(level: f64) -> f64 {
    let (lo, hi) = (*GAIN.start(), *GAIN.end());
    let zero = lo / (lo - hi);
    let level = level.clamp(0.0, 1.0);
    let (part, end) = if level >= zero {
        ((level - zero) / (1.0 - zero), hi)
    } else {
        ((zero - level) / zero, lo)
    };
    end * (1.0 - (1.0 - part).max(0.0).sqrt())
}

pub fn volume_span(band: Rect) -> f32 {
    (band.height() - 2.0 * VOLUME_INSET).max(1.0)
}

pub fn level_at(band: Rect, y: f32) -> f64 {
    f64::from((band.bottom() - VOLUME_INSET - y) / volume_span(band)).clamp(0.0, 1.0)
}

pub fn volume_y(band: Rect, gain_db: f64) -> Option<f32> {
    (band.height() >= VOLUME_BAND)
        .then(|| band.bottom() - VOLUME_INSET - volume_span(band) * volume_level(gain_db) as f32)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OnVolume {
    Line,
    Key(i64),
    Handle(i64, bool),
}

pub fn curve_y(band: Rect, c: &Clip, t: f64) -> Option<f32> {
    volume_y(band, c.gain_at(t)?)
}

pub fn key_point(band: Rect, scale: &Scale, c: &Clip, k: &Keyframe) -> Option<Pos2> {
    let x = scale.x(c.key_time(k.frame));
    band.x_range()
        .contains(x)
        .then(|| Some(pos2(x, volume_y(band, k.value)?)))
        .flatten()
}

pub fn handle_point(band: Rect, scale: &Scale, c: &Clip, i: usize, out: bool) -> Option<Pos2> {
    let keys = &c.audio.as_ref()?.gain_keys;
    let (a, b) = if out {
        (keys.get(i)?, keys.get(i + 1)?)
    } else {
        (keys.get(i.checked_sub(1)?)?, keys.get(i)?)
    };
    let (frame, value) = vidcut_core::keyframes::handle_point(a, b, out)?;
    let x = scale.x(c.time_of(frame));
    let y = volume_y(band, value.clamp(*GAIN.start(), *GAIN.end()))?;
    band.x_range().contains(x).then_some(pos2(x, y))
}

pub fn chosen_on(chosen: &[(String, i64)], c: &Clip, frame: i64) -> bool {
    chosen.iter().any(|(id, f)| *id == c.id && *f == frame)
}

pub fn volume_target(
    track: &Track,
    scale: &Scale,
    tr: &TrackRect,
    pos: Pos2,
    chosen: &[(String, i64)],
) -> Option<(String, Rect, OnVolume)> {
    if track.locked {
        return None;
    }
    let frame = scale.under(pos.x);
    let range = clips_in(track, frame - 1, frame + 2);
    let range = range.start.saturating_sub(1)..(range.end + 1).min(track.clips.len());
    let clips = &track.clips[range];
    let near = |q: Pos2| (q - pos).length() <= KEY_GRAB;
    for c in clips {
        let Some(band) = sound_band(tr, scale, c).filter(|b| b.height() >= VOLUME_BAND) else {
            continue;
        };
        let keys = c.audio.as_ref().map_or(&[][..], |a| &a.gain_keys[..]);
        for (i, k) in keys.iter().enumerate() {
            if !chosen_on(chosen, c, k.frame) {
                continue;
            }
            for out in [false, true] {
                if handle_point(band, scale, c, i, out).is_some_and(near) {
                    return Some((c.id.clone(), band, OnVolume::Handle(k.frame, out)));
                }
            }
        }
    }
    if !matches!(hit(track, scale, tr, pos), Hit::Clip(_) | Hit::Slip(_)) {
        return None;
    }
    clips
        .iter()
        .filter_map(|c| {
            let band = sound_band(tr, scale, c).filter(|b| b.contains(pos))?;
            let a = c.audio.as_ref()?;
            if let Some(k) = a
                .gain_keys
                .iter()
                .find(|k| key_point(band, scale, c, k).is_some_and(near))
            {
                return Some((0.0, c.id.clone(), band, OnVolume::Key(k.frame)));
            }
            let y = curve_y(band, c, scale.frame(pos.x))?;
            let off = (pos.y - y).abs();
            (off <= VOLUME_GRAB).then(|| (off, c.id.clone(), band, OnVolume::Line))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id, band, on)| (id, band, on))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OnFade {
    Length(bool),
    Curve(bool),
}

pub fn fade_y(band: Rect, gain: f64) -> f32 {
    band.bottom() - band.height() * gain.clamp(0.0, 1.0) as f32
}

pub fn fade_gain(band: Rect, y: f32) -> f64 {
    f64::from((band.bottom() - y) / band.height().max(1.0)).clamp(0.0, 1.0)
}

pub fn fade_span(scale: &Scale, c: &Clip, falling: bool) -> (f64, f64) {
    let (into, out) = c
        .audio
        .as_ref()
        .map_or((0.0, 0.0), |a| a.fade_lengths(c.duration));
    let (start, end) = (c.start as f64, c.end() as f64);
    let (a, b) = if falling {
        (end - out, end)
    } else {
        (start, start + into)
    };
    (f64::from(scale.x(a)), f64::from(scale.x(b)))
}

pub fn fade_handle(band: Rect, scale: &Scale, c: &Clip, falling: bool) -> Pos2 {
    let (a, b) = fade_span(scale, c, falling);
    let x = if falling { a } else { b };
    pos2(x as f32, band.top() + FADE_HANDLE)
}

pub fn fade_point(band: Rect, scale: &Scale, c: &Clip, falling: bool) -> Option<Pos2> {
    let a = c.audio.as_ref()?;
    let f = if falling { a.fade_out } else { a.fade_in }?;
    let (x0, x1) = fade_span(scale, c, falling);
    let x = x0 + (x1 - x0) * f.x_point / 100.0;
    Some(pos2(x as f32, fade_y(band, f.level())))
}

pub fn fade_target(
    track: &Track,
    scale: &Scale,
    tr: &TrackRect,
    pos: Pos2,
) -> Option<(String, OnFade)> {
    if track.locked {
        return None;
    }
    let frame = scale.under(pos.x);
    let range = clips_in(track, frame - 1, frame + 2);
    let range = range.start.saturating_sub(1)..(range.end + 1).min(track.clips.len());
    let near = |q: Pos2| (q - pos).length() <= KEY_GRAB;
    let mut best: Option<(f32, String, OnFade)> = None;
    for c in &track.clips[range] {
        let Some(band) = sound_band(tr, scale, c).filter(|b| b.height() >= VOLUME_BAND) else {
            continue;
        };
        if !band.expand(KEY_GRAB).contains(pos) {
            continue;
        }
        for falling in [false, true] {
            let points = [
                fade_point(band, scale, c, falling).map(|q| (q, OnFade::Curve(falling))),
                Some((
                    fade_handle(band, scale, c, falling),
                    OnFade::Length(falling),
                )),
            ];
            for (q, on) in points.into_iter().flatten().filter(|(q, _)| near(*q)) {
                let d = (q - pos).length();
                if best.as_ref().is_none_or(|b| d < b.0) {
                    best = Some((d, c.id.clone(), on));
                }
            }
        }
    }
    best.map(|(_, id, on)| (id, on))
}

pub fn track_transition<'a>(p: &Project, track: &'a Track, at: i64) -> Option<&'a Transition> {
    if !matches!(track.kind, TrackKind::Video | TrackKind::Audio) {
        return None;
    }
    let cuts = Cuts::of(p, track);
    track
        .transitions
        .iter()
        .find(|x| cuts.place(p, x) == Some(at))
}

pub fn picture_transition<'a>(p: &Project, track: &'a Track, at: i64) -> Option<&'a Transition> {
    (track.kind == TrackKind::Video)
        .then(|| track_transition(p, track, at))
        .flatten()
}

pub fn fade_edge_at(
    p: &Project,
    track: &Track,
    scale: &Scale,
    tr: &TrackRect,
    pos: Pos2,
) -> Option<(i64, bool)> {
    if track.locked
        || !tr.rect.contains(pos)
        || !matches!(track.kind, TrackKind::Video | TrackKind::Audio)
        || (track.kind == TrackKind::Video && tr.in_audio(pos.y))
    {
        return None;
    }
    let cuts = Cuts::of(p, track);
    track.transitions.iter().find_map(|x| {
        let at = cuts.place(p, x)?;
        if (pos.x - scale.xf(at)).abs() <= ROLL {
            return None;
        }
        let near = |f: i64| f != at && (scale.xf(f) - pos.x).abs() <= FADE_EDGE;
        if near(at + x.after) {
            Some((at, true))
        } else if near(at - x.before) {
            Some((at, false))
        } else {
            None
        }
    })
}

pub fn transition_at(
    p: &Project,
    track: &Track,
    scale: &Scale,
    tr: &TrackRect,
    pos: Pos2,
) -> Option<i64> {
    if !tr.rect.contains(pos)
        || !matches!(track.kind, TrackKind::Video | TrackKind::Audio)
        || (track.kind == TrackKind::Video && tr.in_audio(pos.y))
    {
        return None;
    }
    transition_over(p, track, scale, pos.x).filter(|&at| (pos.x - scale.xf(at)).abs() > ROLL)
}

pub fn transition_over(p: &Project, track: &Track, scale: &Scale, x: f32) -> Option<i64> {
    if !matches!(track.kind, TrackKind::Video | TrackKind::Audio) {
        return None;
    }
    let cuts = Cuts::of(p, track);
    track.transitions.iter().find_map(|t| {
        let at = cuts.place(p, t)?;
        (scale.xf(at - t.before) <= x && x <= scale.xf(at + t.after)).then_some(at)
    })
}

pub fn transition_span(p: &Project, track: &Track, at: i64) -> Option<(i64, i64)> {
    let cuts = Cuts::of(p, track);
    track
        .transitions
        .iter()
        .filter(|_| matches!(track.kind, TrackKind::Video | TrackKind::Audio))
        .find(|x| cuts.place(p, x) == Some(at))
        .map(|x| (at - x.before, at + x.after))
}

pub fn clip_edge_near(track: &Track, scale: &Scale, x: f32, px: f32) -> Option<i64> {
    let frame = scale.frame(x);
    let slack = (f64::from(px) / scale.ppf).ceil() as i64 + 1;
    let range = clips_in(
        track,
        frame.floor() as i64 - slack,
        frame.ceil() as i64 + slack,
    );
    let edges = track.clips[range].iter().flat_map(|c| [c.start, c.end()]);
    closest(std::iter::once(0).chain(edges), scale, x, px)
}

pub fn layer_row(t: &Track, tr: &TrackRect, k: usize) -> TrackRect {
    let h = tr.rect.height() / (t.layers.len() + 2) as f32;
    let top = tr.rect.top() + h * k as f32;
    let rect = Rect::from_x_y_ranges(tr.rect.x_range(), top..=top + h - 1.0);
    TrackRect::new(rect, 1.0)
}

pub fn layer_at(t: &Track, tr: &TrackRect, y: f32) -> usize {
    let n = t.layers.len() + 2;
    let h = tr.rect.height() / n as f32;
    (((y - tr.rect.top()) / h).floor().max(0.0) as usize).min(n - 1)
}

pub fn shows_layers(rows: &Rows, t: &Track) -> bool {
    rows.layers && t.kind == TrackKind::Audio
}

pub fn in_drop_row(p: &Project, rows: &Rows, track: &str, y: f32) -> bool {
    let (Some(t), Some(r)) = (p.track(track), rows.get(track)) else {
        return false;
    };
    shows_layers(rows, t) && layer_at(t, &r.rect, y) == 0
}

fn hit_top(p: &Project, rows: &Rows, t: &Track, scale: &Scale, tr: &TrackRect, pos: Pos2) -> Hit {
    match rows.audio_page {
        true => hit_clips(t, scale, tr, pos),
        false => band_hit(p, rows, t, scale, tr, pos).unwrap_or_else(|| {
            if t.kind == TrackKind::Audio && transition_at(p, t, scale, tr, pos).is_some() {
                hit_clips(t, scale, tr, pos)
            } else {
                hit(t, scale, tr, pos)
            }
        }),
    }
}

fn upper_hit(t: &Track, k: usize, scale: &Scale, pos: Pos2) -> Hit {
    let f = scale.frame(pos.x);
    (t.layers[k].iter())
        .find(|c| c.start as f64 <= f && f < c.end() as f64)
        .map_or(Hit::Empty, |c| Hit::Clip(c.id.clone()))
}

fn shown_hit(t: &Track, scale: &Scale, pos: Pos2) -> Hit {
    let f = scale.frame(pos.x);
    (vidcut_core::ops::layers::showing(t).into_iter())
        .find(|&(k, _, a, b)| k > 0 && a as f64 <= f && f < b as f64)
        .map_or(Hit::Empty, |(k, ci, ..)| {
            Hit::Clip(t.layers[k - 1][ci].id.clone())
        })
}

pub fn hit_rows(p: &Project, rows: &Rows, scale: &Scale, pos: Pos2) -> (Option<String>, Hit) {
    match rows.at(pos.y) {
        Some(r) => {
            let what = match p.track(&r.track) {
                None => Hit::Empty,
                Some(t) if shows_layers(rows, t) => match layer_at(t, &r.rect, pos.y) {
                    0 => Hit::Empty,
                    s => match t.layers.len() + 1 - s {
                        0 => hit_top(p, rows, t, scale, &layer_row(t, &r.rect, s), pos),
                        k => upper_hit(t, k - 1, scale, pos),
                    },
                },
                Some(t) => match shown_hit(t, scale, pos) {
                    Hit::Empty => hit_top(p, rows, t, scale, &r.rect, pos),
                    h => h,
                },
            };
            (Some(r.track.clone()), what)
        }
        None => (None, Hit::Empty),
    }
}

pub fn edit_near(track: &Track, scale: &Scale, x: f32, px: f32) -> Option<i64> {
    let mut points = vec![0];
    if let Some(last) = track.clips.last() {
        points.push(last.end());
    }
    let frame = scale.frame(x);
    let slack = (f64::from(px) / scale.ppf).ceil() as i64 + 1;
    let range = clips_in(
        track,
        frame.floor() as i64 - slack,
        frame.ceil() as i64 + slack,
    );
    let clips = &track.clips[range];
    for w in clips.windows(2) {
        if adjacent(&w[0], &w[1]) {
            points.push(w[0].end());
        }
    }
    closest(points, scale, x, px)
}

fn closest(points: impl IntoIterator<Item = i64>, scale: &Scale, x: f32, px: f32) -> Option<i64> {
    points
        .into_iter()
        .filter(|&f| (scale.xf(f) - x).abs() <= px)
        .min_by(|a, b| {
            (scale.xf(*a) - x)
                .abs()
                .total_cmp(&(scale.xf(*b) - x).abs())
        })
}

#[derive(Debug, Clone, Default)]
pub struct Snap {
    points: Vec<i64>,
}

pub const SNAP_PX: f32 = 8.0;

impl Snap {
    pub fn new(p: &Project, playhead: Option<i64>, moving: &[String]) -> Self {
        let mut points: Vec<i64> = p
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .filter(|c| !moving.contains(&c.id))
            .flat_map(|c| [c.start, c.end()])
            .chain(
                p.subtitles
                    .iter()
                    .flat_map(|t| t.cues.iter())
                    .filter(|c| !moving.contains(&c.id))
                    .flat_map(|c| [c.start, c.end()]),
            )
            .chain(p.markers.iter().map(|k| k.at))
            .chain(p.marks.mark_in)
            .chain(p.marks.mark_out)
            .chain(playhead)
            .chain(std::iter::once(0))
            .collect();
        points.sort_unstable();
        points.dedup();
        Self { points }
    }

    pub fn snap(&self, frame: i64, scale: &Scale, px: f32) -> Option<i64> {
        let i = self.points.partition_point(|&p| p < frame);
        [i.checked_sub(1), Some(i)]
            .into_iter()
            .flatten()
            .filter_map(|i| self.points.get(i).copied())
            .filter(|&p| ((p - frame) as f64 * scale.ppf).abs() <= f64::from(px))
            .min_by_key(|&p| (p - frame).abs())
    }

    pub fn snap_block(&self, start: i64, len: i64, scale: &Scale, px: f32) -> (i64, Option<i64>) {
        let head = self.snap(start, scale, px).map(|t| (t - start, t));
        let tail = self
            .snap(start + len, scale, px)
            .map(|t| (t - start - len, t));
        match (head, tail) {
            (Some(h), Some(t)) if t.0.abs() < h.0.abs() => (start + t.0, Some(t.1)),
            (Some(h), _) => (start + h.0, Some(h.1)),
            (None, Some(t)) => (start + t.0, Some(t.1)),
            (None, None) => (start, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{pos2, vec2};
    use vidcut_core::model::TrackKind;

    use super::*;

    fn clip(id: &str, start: i64, duration: i64) -> Clip {
        Clip {
            id: id.into(),
            media: "m1".into(),
            start,
            duration,
            source_in: 0,
            phase: 0.0,
            video: true,
            audio: None,
            enabled: true,
            name: None,
            effects: None,
            generator: None,
            title: None,
            adjustment: false,
            picture: None,
            compound: None,
            speed: None,
            retime: vidcut_core::model::ClipRetime::Project,
            color: None,
            render_cache: vidcut_core::model::ClipCache::Auto,
            link: None,
            linked_at: None,
            color_group: None,
            angle: None,
            versions: None,
            takes: None,
            camera_raw: None,
            rendered: false,
            grade_modified: None,
            sound_channels: Vec::new(),
            markers: Vec::new(),
        }
    }

    const THIN: Scale = Scale {
        origin: 0.0,
        ppf: 0.1,
    };

    #[test]
    fn a_thin_clip_is_covered_by_the_next_in_its_pixel() {
        assert!(covered(&THIN, (0, 5), Some((5, 9))));
    }

    #[test]
    fn the_last_thin_clip_in_its_pixel_is_drawn() {
        assert!(!covered(&THIN, (5, 10), Some((10, 15))));
    }

    #[test]
    fn a_clip_a_pixel_wide_is_drawn() {
        assert!(!covered(&THIN, (0, 10), Some((10, 15))));
    }

    fn track() -> Track {
        Track {
            clips: vec![
                clip("c1", 0, 100),
                clip("c2", 100, 50),
                clip("c3", 200, 100),
            ]
            .into(),
            ..Track::new("V1", TrackKind::Video)
        }
    }

    fn setup() -> (Track, Scale, TrackRect) {
        let tr = TrackRect::new(
            Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 100.0)),
            0.3,
        );
        (track(), Scale::fit(0.0, 1000.0, 500), tr)
    }

    #[test]
    fn edit_points_near_the_pointer() {
        let (t, s, _) = setup();
        assert_eq!(edit_near(&t, &s, 203.0, 6.0), Some(100));
        assert_eq!(edit_near(&t, &s, 2.0, 6.0), Some(0));
        assert_eq!(edit_near(&t, &s, 596.0, 6.0), Some(300));
        assert_eq!(edit_near(&t, &s, 300.0, 6.0), None);
    }

    #[test]
    fn audio_header_parts_lays_out_bus_outputs_and_automation_rows() {
        let short = audio_header_parts(
            Rect::from_min_size(pos2(0.0, 0.0), vec2(188.0, 48.0)),
            22.0,
            true,
            true,
        );
        assert!(short.outputs.is_none());
        assert!(short.automation.is_none());

        let medium = audio_header_parts(
            Rect::from_min_size(pos2(0.0, 0.0), vec2(188.0, 70.0)),
            22.0,
            true,
            true,
        );
        let out_m = medium.outputs.unwrap();
        let auto_m = medium.automation.unwrap();
        assert!(out_m.right() < auto_m.left());
        assert_eq!(out_m.top(), auto_m.top());

        let tall = audio_header_parts(
            Rect::from_min_size(pos2(0.0, 0.0), vec2(188.0, 92.0)),
            22.0,
            true,
            true,
        );
        let out_t = tall.outputs.unwrap();
        let auto_t = tall.automation.unwrap();
        assert!(out_t.bottom() < auto_t.top());
        assert_eq!(out_t.left(), auto_t.left());
        assert_eq!(out_t.right(), auto_t.right());
    }

    #[test]
    fn rows_stack_keeps_readable_heights_and_overflows_when_fit_is_false() {
        let rows = Rows::stack(
            &[("V2", 80.0, 0.0), ("V1", 130.0, 0.25), ("A1", 60.0, 0.0)],
            Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 180.0)),
            22.0,
            6.0,
            None,
            false,
        );
        assert_eq!(rows.get("V2").unwrap().rect.rect.height().round(), 79.0);
        assert_eq!(rows.get("V1").unwrap().rect.rect.height().round(), 129.0);
        assert_eq!(rows.get("A1").unwrap().rect.rect.height().round(), 59.0);
        assert!(rows.overflow(6.0) > 0.0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeaderParts {
    pub icons: [Rect; 5],
    pub name: Rect,
    pub label: Rect,
}

const HEADER_TOGGLE: f32 = 17.0;
const HEADER_GAP: f32 = 2.0;
const HEADER_LINE: f32 = 18.0;
pub const HEADER_LABEL: f32 = 28.0;

pub fn source_strip(header: Rect) -> (Rect, Rect) {
    let h = HEADER_LINE.min(header.height() - 2.0).max(1.0);
    let top = (header.center().y - h / 2.0).round();
    let left = header.left().round();
    let control = Rect::from_min_max(pos2(left, top), pos2(left + HEADER_LABEL, top + h));
    let rest = Rect::from_min_max(
        pos2(control.right() + 2.0 * HEADER_GAP, header.top()),
        header.max,
    );
    (control, rest)
}

pub const SOURCE_ROW: f32 = HEADER_LINE + 2.0 * HEADER_GAP;

pub const TWO_LINES: f32 = 2.0 * HEADER_LINE + 3.0 * HEADER_GAP;

pub fn header_parts(header: Rect) -> HeaderParts {
    let h = HEADER_LINE.min(header.height() - 2.0).max(1.0);
    let top = (header.center().y - h / 2.0).round();
    let left = header.left().round();
    let icon = |i: u8| {
        let x = left + f32::from(i) * (HEADER_TOGGLE + HEADER_GAP);
        Rect::from_min_max(pos2(x, top), pos2(x + HEADER_TOGGLE, top + h))
    };
    let icons = [icon(0), icon(1), icon(2), icon(3), icon(4)];
    let right = header.right().round();
    let label = Rect::from_min_max(
        pos2(right - HEADER_LABEL, header.top()),
        pos2(right, header.bottom()),
    );
    HeaderParts {
        name: Rect::from_min_max(
            pos2(icons[4].right() + 2.0 * HEADER_GAP, top),
            pos2(label.left() - 2.0 * HEADER_GAP, top + h),
        ),
        icons,
        label,
    }
}

pub struct AudioHeaderParts {
    pub label: Rect,
    pub name: Option<Rect>,
    pub buttons: [Rect; 3],
    pub fader: Rect,
    pub outputs: Option<Rect>,
    pub automation: Option<Rect>,
    pub meter: Rect,
}

const HEADER_FADER: f32 = 64.0;

pub fn audio_header_parts(
    header: Rect,
    meter_width: f32,
    show_outputs: bool,
    show_automation: bool,
) -> AudioHeaderParts {
    let (left, right) = (header.left().round(), header.right().round());
    let meter = Rect::from_min_max(
        pos2(right - meter_width, header.top() + HEADER_GAP),
        pos2(right, header.bottom() - HEADER_GAP),
    );
    let inner = meter.left() - 2.0 * HEADER_GAP;
    let h = HEADER_LINE.min(header.height() - 2.0).max(1.0);
    let two = header.height() >= 2.0 * HEADER_LINE + 3.0 * HEADER_GAP;
    let three = header.height() >= 3.0 * HEADER_LINE + 4.0 * HEADER_GAP;
    let four = header.height() >= 4.0 * HEADER_LINE + 5.0 * HEADER_GAP;
    let extra_rows = if four && show_outputs && show_automation {
        2
    } else if three && (show_outputs || show_automation) {
        1
    } else {
        0
    };
    let rows = if two { 2 + extra_rows } else { 1 };
    let block_h = rows as f32 * HEADER_LINE + (rows - 1) as f32 * HEADER_GAP;
    let top = (header.center().y - block_h / 2.0)
        .max(header.top() + HEADER_GAP)
        .round();
    let (first, second) = if two {
        (top, top + HEADER_LINE + HEADER_GAP)
    } else {
        (
            (header.center().y - h / 2.0).round(),
            (header.center().y - h / 2.0).round(),
        )
    };
    let label = Rect::from_min_max(pos2(left, first), pos2(left + HEADER_LABEL, first + h));
    let start = if two {
        left
    } else {
        label.right() + HEADER_GAP
    };
    let button = |i: u8| {
        let x = start + f32::from(i) * (HEADER_TOGGLE + HEADER_GAP);
        Rect::from_min_max(pos2(x, second), pos2(x + HEADER_TOGGLE, second + h))
    };
    let buttons = [button(0), button(1), button(2)];
    let fader = Rect::from_min_max(
        pos2(
            (inner - HEADER_FADER).max(buttons[2].right() + HEADER_GAP),
            second,
        ),
        pos2(inner, second + h),
    );
    let name = two.then(|| {
        Rect::from_min_max(
            pos2(label.right() + HEADER_GAP, first),
            pos2(inner, first + h),
        )
    });
    let third = second + HEADER_LINE + HEADER_GAP;
    let fourth = third + HEADER_LINE + HEADER_GAP;
    let (outputs, automation) = if extra_rows == 2 {
        (
            Some(Rect::from_min_max(
                pos2(left, third),
                pos2(inner, third + h),
            )),
            Some(Rect::from_min_max(
                pos2(left, fourth),
                pos2(inner, fourth + h),
            )),
        )
    } else if extra_rows == 1 {
        match (show_outputs, show_automation) {
            (true, true) => {
                let mid = ((left + inner) / 2.0).round();
                (
                    Some(Rect::from_min_max(
                        pos2(left, third),
                        pos2(mid - HEADER_GAP, third + h),
                    )),
                    Some(Rect::from_min_max(
                        pos2(mid + HEADER_GAP, third),
                        pos2(inner, third + h),
                    )),
                )
            }
            (true, false) => (
                Some(Rect::from_min_max(
                    pos2(left, third),
                    pos2(inner, third + h),
                )),
                None,
            ),
            (false, true) => (
                None,
                Some(Rect::from_min_max(
                    pos2(left, third),
                    pos2(inner, third + h),
                )),
            ),
            (false, false) => (None, None),
        }
    } else {
        (None, None)
    };
    AudioHeaderParts {
        label,
        name,
        buttons,
        fader,
        outputs,
        automation,
        meter,
    }
}
