use std::cmp::Reverse;
use std::collections::HashSet;
use vidcut_project::model::{CueId, SheetId, Timed};

use eframe::egui::{Pos2, Rect, pos2, vec2};
use vidcut_project::fader::GAIN;
use vidcut_project::model::{
    Clip, ClipId, Clips, Edge, Keyframe, Project, RowAt, SubtitleTrack, SubtitleTrackId, TrackId,
    TrackKind, TrackSlot, TrackView, Transition,
};
use vidcut_project::transitions::placed_in;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Scale {
    pub(super) origin: f64,
    pub(super) ppf: f64,
}

impl Scale {
    pub(super) fn fit(left: f32, width: f32, span: i64) -> Self {
        Self {
            origin: f64::from(left),
            ppf: f64::from(width.max(1.0)) / span.max(1) as f64,
        }
    }

    pub(super) fn anchored(x: f32, frame: f64, ppf: f64) -> Self {
        Self {
            origin: f64::from(x) - frame * ppf,
            ppf,
        }
    }

    pub(super) fn x(&self, frame: f64) -> f32 {
        (self.origin + frame * self.ppf) as f32
    }

    pub(crate) fn xf(&self, frame: i64) -> f32 {
        self.x(frame as f64)
    }

    pub(crate) fn frame(&self, x: f32) -> f64 {
        (f64::from(x) - self.origin) / self.ppf
    }

    pub(super) fn boundary(&self, x: f32) -> i64 {
        self.frame(x).round() as i64
    }

    pub(crate) fn under(&self, x: f32) -> i64 {
        self.frame(x).floor() as i64
    }

    pub(super) fn visible(&self, left: f32, right: f32) -> (i64, i64) {
        (
            self.frame(left).floor() as i64,
            self.frame(right).ceil() as i64,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TrackRect {
    pub(crate) rect: Rect,
    pub(crate) audio_top: f32,
}

impl TrackRect {
    pub(crate) fn new(rect: Rect, audio_share: f32) -> Self {
        Self {
            rect,
            audio_top: rect.bottom() - (rect.height() * audio_share).round(),
        }
    }

    pub(super) fn in_audio(&self, y: f32) -> bool {
        y >= self.audio_top
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum RowTrack {
    Track(TrackId),
    Subtitle(SubtitleTrackId),
}

impl RowTrack {
    pub(crate) fn track(self) -> Option<TrackId> {
        match self {
            Self::Track(id) => Some(id),
            Self::Subtitle(_) => None,
        }
    }

    pub(crate) fn subtitle(self) -> Option<SubtitleTrackId> {
        match self {
            Self::Subtitle(id) => Some(id),
            Self::Track(_) => None,
        }
    }

    pub(crate) fn is_subtitle(self) -> bool {
        matches!(self, Self::Subtitle(_))
    }

    pub(crate) fn place(self, p: &Project, sheet_id: &SheetId) -> Option<String> {
        match self {
            Self::Track(id) => p.tracks(sheet_id).place_of(id),
            Self::Subtitle(id) => p.subtitle_index_of(sheet_id, id).map(SubtitleTrack::place),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum DropTarget {
    Track(TrackId),
    New(TrackKind),
}

impl DropTarget {
    pub(super) fn track(self) -> Option<TrackId> {
        match self {
            Self::Track(id) => Some(id),
            Self::New(_) => None,
        }
    }

    pub(super) fn kind(self, p: &Project, sheet_id: &SheetId) -> Option<TrackKind> {
        match self {
            Self::Track(id) => p.tracks(sheet_id).by_id(id).map(|t| t.kind),
            Self::New(k) => Some(k),
        }
    }

    pub(super) fn place(self, p: &Project, sheet_id: &SheetId) -> Option<String> {
        match self {
            Self::Track(id) => p.tracks(sheet_id).place_of(id),
            Self::New(kind) => Some(format!(
                "{}{}",
                kind.letter(),
                p.tracks_of(sheet_id, kind).len() + 1
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum SubtitleDropTarget {
    Track(SubtitleTrackId),
    New,
}

impl SubtitleDropTarget {
    pub(super) fn place(self, p: &Project, sheet_id: &SheetId) -> Option<String> {
        match self {
            Self::Track(id) => p.subtitle_index_of(sheet_id, id).map(SubtitleTrack::place),
            Self::New => Some(format!("S{}", p.subtitles(sheet_id).len() + 1)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum PreviewRow {
    Track(DropTarget),
    Subtitle(SubtitleDropTarget),
}

impl From<DropTarget> for PreviewRow {
    fn from(target: DropTarget) -> Self {
        Self::Track(target)
    }
}

impl From<SubtitleDropTarget> for PreviewRow {
    fn from(target: SubtitleDropTarget) -> Self {
        Self::Subtitle(target)
    }
}

impl From<TrackId> for PreviewRow {
    fn from(id: TrackId) -> Self {
        Self::Track(DropTarget::Track(id))
    }
}

impl From<SubtitleTrackId> for PreviewRow {
    fn from(id: SubtitleTrackId) -> Self {
        Self::Subtitle(SubtitleDropTarget::Track(id))
    }
}

impl From<RowTrack> for PreviewRow {
    fn from(row: RowTrack) -> Self {
        match row {
            RowTrack::Track(id) => Self::Track(DropTarget::Track(id)),
            RowTrack::Subtitle(id) => Self::Subtitle(SubtitleDropTarget::Track(id)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Row {
    pub(crate) track: RowTrack,
    pub(crate) rect: TrackRect,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Rows {
    pub(super) rows: Vec<Row>,
    pub(super) area: Rect,
    pub(super) bands: Bands,
    pub(super) audio_page: bool,
    pub(super) layers: bool,
    pub(super) layered: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Bands {
    pub(super) paired: bool,
    alone: Vec<(TrackId, TrackId)>,
}

impl Bands {
    pub(crate) fn of(p: &Project, sheet_id: &SheetId) -> Self {
        let mut alone: Vec<(TrackId, TrackId)> = Vec::new();
        for i in p.tracks_of(sheet_id, TrackKind::Video) {
            let t = p.tracks(sheet_id).at(i);
            if let Some(a) = over(p, sheet_id, t).filter(|a| alone.iter().all(|(_, b)| b != a)) {
                alone.push((t.id, a));
            }
        }
        Self {
            paired: true,
            alone,
        }
    }

    pub(super) fn alone_under(&self, video: TrackId) -> Option<TrackId> {
        let found = self.alone.iter().find(|(v, _)| *v == video);
        found.map(|(_, a)| *a)
    }

    pub(super) fn row(&self, p: &Project, sheet_id: &SheetId, id: ClipId) -> Option<TrackId> {
        let at = p
            .tracks(sheet_id)
            .find(id)
            .filter(|at| self.paired && at.layer == 0)?;
        let on = p.tracks(sheet_id).at(at.track);
        if on.kind != TrackKind::Audio {
            return None;
        }
        let c = on.clips.at(at.clip);
        match kin(p, sheet_id, &c, TrackKind::Video).min_by_key(|(at, _)| at.track) {
            Some((at, _)) => is_top(p, sheet_id, &c).then(|| p.tracks(sheet_id).at(at.track).id),
            None => {
                let found = self.alone.iter().find(|(_, a)| *a == on.id);
                found.map(|(v, _)| *v)
            }
        }
    }
}

fn kin<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    c: &Clip,
    kind: TrackKind,
) -> impl Iterator<Item = (RowAt, Timed<&'a Clip>)> + use<'a> {
    let tracks = p.tracks(sheet_id);
    (c.link.into_iter())
        .flat_map(move |l| tracks.linked(l))
        .filter(move |(at, _)| at.layer == 0 && tracks.at(at.track).kind == kind)
}

pub(super) fn sound_of<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    c: &Clip,
) -> Option<(TrackView<'a>, Timed<&'a Clip>)> {
    kin(p, sheet_id, c, TrackKind::Audio)
        .map(|(at, s)| (p.tracks(sheet_id).at(at.track), s))
        .max_by_key(|(t, s)| (t.number(), Reverse(s.start)))
}

fn is_top(p: &Project, sheet_id: &SheetId, sound: &Clip) -> bool {
    sound_of(p, sheet_id, sound).is_some_and(|(_, s)| s.id == sound.id)
}

pub(super) fn in_band(
    p: &Project,
    sheet_id: &SheetId,
    t: TrackView<'_>,
    under: Option<TrackId>,
    on: TrackView<'_>,
    sound: &Clip,
) -> bool {
    let mut pictures = kin(p, sheet_id, sound, TrackKind::Video).peekable();
    match pictures.peek() {
        None => under == Some(on.id),
        Some(_) => {
            is_top(p, sheet_id, sound)
                && pictures.any(|(at, _)| p.tracks(sheet_id).at(at.track).id == t.id)
        }
    }
}

pub(super) struct Banded<'a> {
    pub(super) sound: Timed<&'a Clip>,
    pub(super) picture: Timed<&'a Clip>,
}

pub(super) const ALL: (i64, i64) = (i64::MIN, i64::MAX);

pub(super) fn band<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    t: TrackView<'a>,
    (a, b): (i64, i64),
) -> Vec<Banded<'a>> {
    profiling::function_scope!();
    let mut out: Vec<Banded<'a>> = Vec::new();
    for track in heard_on(p, sheet_id, t) {
        for sound in track
            .clips
            .within(a, b)
            .iter()
            .filter(|s| is_top(p, sheet_id, s))
        {
            let on_t = kin(p, sheet_id, &sound, TrackKind::Video)
                .filter(|(at, _)| p.tracks(sheet_id).at(at.track).id == t.id)
                .map(|(_, picture)| Banded { sound, picture });
            out.extend(on_t);
        }
    }
    out.sort_by_key(|b| b.picture.start);
    out
}

pub(super) fn sounds(c: &Clip) -> bool {
    c.audio.is_some() || c.is_sound_block()
}

fn audio_tracks<'a>(p: &'a Project, sheet_id: &SheetId) -> impl Iterator<Item = TrackView<'a>> {
    p.tracks(sheet_id)
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
}

pub(super) fn heard_on<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    t: TrackView<'_>,
) -> Vec<TrackView<'a>> {
    audio_tracks(p, sheet_id)
        .filter(|a| t.kind == TrackKind::Video && a.linked_with(&t))
        .collect()
}

pub(super) fn over(p: &Project, sheet_id: &SheetId, t: TrackView<'_>) -> Option<TrackId> {
    let lowest = heard_on(p, sheet_id, t)
        .into_iter()
        .min_by_key(|a| a.number());
    let first = || {
        audio_tracks(p, sheet_id)
            .filter(|_| t.is_main())
            .min_by_key(|a| a.number())
    };
    lowest.or_else(first).map(|a| a.id)
}

fn own_rows(p: &Project, sheet_id: &SheetId) -> HashSet<TrackId> {
    let tracks = p.tracks(sheet_id);
    let label = tracks
        .by_slot(TrackSlot::MAIN)
        .and_then(|v| over(p, sheet_id, v))
        .and_then(|a| tracks.by_id(a))
        .map_or(0, |a| a.number());
    let pictured = |a: &TrackView<'_>| {
        let mut videos = p
            .tracks(sheet_id)
            .iter()
            .filter(|v| v.kind == TrackKind::Video);
        videos.any(|v| v.linked_with(a))
    };
    audio_tracks(p, sheet_id)
        .filter(|t| t.number() > label && !t.clips.is_empty() && !pictured(t))
        .map(|t| t.id)
        .collect()
}

pub(super) fn band_hit(
    p: &Project,
    sheet_id: &SheetId,
    rows: &Rows,
    t: TrackView<'_>,
    scale: &Scale,
    tr: &TrackRect,
    pos: Pos2,
) -> Option<Hit> {
    if !rows.bands.paired
        || !tr.rect.contains(pos)
        || tr.audio_top <= tr.rect.top()
        || !tr.in_audio(pos.y)
    {
        return None;
    }
    band(p, sheet_id, t, around(scale, pos.x, AUDIO_EDIT))
        .into_iter()
        .flat_map(|b| {
            [
                (b.picture, Edge::Tail, b.sound.end()),
                (b.picture, Edge::Head, b.sound.start),
            ]
        })
        .map(|(c, edge, at)| (c, edge, (pos.x - scale.xf(at)).abs()))
        .filter(|&(.., away)| away <= AUDIO_EDIT)
        .min_by(|x, y| x.2.total_cmp(&y.2))
        .map(|(c, edge, _)| Hit::AudioEdit { clip: c.id, edge })
}

pub(super) const NEW_TRACK_STRIP: f32 = 14.0;

pub(super) const MARK_BAND: f32 = 12.0;

const ENLARGE: f32 = 3.0;
const ENLARGED_MIN: f32 = 180.0;

pub(super) struct Heights<'a> {
    pub(super) of: &'a dyn Fn(TrackView<'_>) -> f32,
    pub(super) subtitle: Option<f32>,
    pub(super) fit: bool,
}

impl Rows {
    pub(super) fn places(&self) -> Vec<(RowTrack, [u32; 3])> {
        let place = |r: &TrackRect| [r.rect.top(), r.rect.bottom(), r.audio_top].map(f32::to_bits);
        (self.rows.iter())
            .map(|row| (row.track, place(&row.rect)))
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn layout(
        p: &Project,
        sheet_id: &SheetId,
        area: Rect,
        heights: Heights,
        min: f32,
        strip: f32,
        enlarged: Option<TrackId>,
        lift: f32,
        linked: bool,
    ) -> Self {
        profiling::function_scope!();
        let mut order: Vec<(RowTrack, f32, f32)> = match heights.subtitle {
            Some(h) => p
                .subtitles(sheet_id)
                .iter()
                .rev()
                .map(|s| (RowTrack::Subtitle(s.id), h, 0.0))
                .collect(),
            None => Vec::new(),
        };
        let share = |t: TrackView<'_>| match t.kind {
            TrackKind::Audio => 1.0,
            TrackKind::Video if !linked => 0.0,
            TrackKind::Video if t.is_main() => 0.32,
            TrackKind::Video => 0.3,
        };
        let (bands, rowed) = if linked {
            (Bands::of(p, sheet_id), own_rows(p, sheet_id))
        } else {
            (Bands::default(), HashSet::new())
        };
        order.extend(
            p.tracks_of(sheet_id, TrackKind::Video)
                .into_iter()
                .rev()
                .chain(p.tracks_of(sheet_id, TrackKind::Audio))
                .map(|i| p.tracks(sheet_id).at(i))
                .filter(|t| !linked || t.kind != TrackKind::Audio || rowed.contains(&t.id))
                .map(|t| (RowTrack::Track(t.id), (heights.of)(t), share(t))),
        );
        let mut rows = Self::stack(
            &order,
            area,
            min,
            strip,
            enlarged.map(RowTrack::Track),
            heights.fit,
        );
        let over = (rows.used() - (area.height() - strip).max(1.0)).max(0.0);
        rows.lift(area.bottom() + 1.0 - rows.used() + lift.clamp(0.0, over));
        Self { bands, ..rows }
    }

    pub(super) fn audio_page(
        p: &Project,
        sheet_id: &SheetId,
        area: Rect,
        height: f32,
        strip: f32,
        lift: f32,
    ) -> Self {
        let order: Vec<(RowTrack, f32, f32)> = p
            .tracks_of(sheet_id, TrackKind::Audio)
            .into_iter()
            .map(|i| (RowTrack::Track(p.tracks(sheet_id).at(i).id), height, 1.0))
            .collect();
        let mut rows = Self::stack(&order, area, height, strip, None, true);
        let over = (rows.used() - (area.height() - strip).max(1.0)).max(0.0);
        rows.lift(area.top() - over + lift.clamp(0.0, over));
        Self {
            audio_page: true,
            ..rows
        }
    }

    pub(super) fn none(area: Rect) -> Self {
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
        order: &[(RowTrack, f32, f32)],
        area: Rect,
        min: f32,
        strip: f32,
        enlarged: Option<RowTrack>,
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
            .map(|((id, _, share), h)| {
                let rect =
                    Rect::from_min_max(pos2(area.left(), y), pos2(area.right(), y + h - 1.0));
                y += h;
                Row {
                    track: *id,
                    rect: TrackRect::new(rect, *share),
                }
            })
            .collect();
        Self {
            rows,
            ..Self::none(area)
        }
    }

    pub(super) fn get(&self, track: RowTrack) -> Option<&Row> {
        self.rows.iter().find(|r| r.track == track)
    }

    pub(crate) fn get_track(&self, id: TrackId) -> Option<&Row> {
        self.get(RowTrack::Track(id))
    }

    pub(super) fn get_subtitle(&self, id: SubtitleTrackId) -> Option<&Row> {
        self.get(RowTrack::Subtitle(id))
    }

    pub(crate) fn at(&self, y: f32) -> Option<&Row> {
        if y < self.area.top() || y > self.area.bottom() {
            return None;
        }
        self.rows
            .iter()
            .find(|r| r.rect.rect.top() <= y && y <= r.rect.rect.bottom())
    }

    pub(super) fn used(&self) -> f32 {
        match (self.rows.first(), self.rows.last()) {
            (Some(a), Some(b)) => b.rect.rect.bottom() + 1.0 - a.rect.rect.top(),
            _ => 0.0,
        }
    }

    pub(super) fn overflow(&self, strip: f32) -> f32 {
        (self.used() - (self.area.height() - strip).max(1.0)).max(0.0)
    }

    pub(super) fn span(&self) -> (f32, f32) {
        (
            self.rows
                .first()
                .map_or(self.area.top(), |r| r.rect.rect.top()),
            self.rows
                .last()
                .map_or(self.area.top(), |r| r.rect.rect.bottom()),
        )
    }

    pub(super) fn reaches(&self, pos: Pos2) -> bool {
        Rect::from_min_max(
            self.area.min - vec2(24.0, 0.0),
            self.area.max + vec2(24.0, 24.0),
        )
        .contains(pos)
    }

    pub(super) fn target(&self, y: f32) -> Option<DropTarget> {
        if let Some(r) = self.at(y) {
            return r.track.track().map(DropTarget::Track);
        }
        let (top, bottom) = self.span();
        if y < top && y >= self.area.top() - 4.0 && !self.audio_page {
            Some(DropTarget::New(TrackKind::Video))
        } else if y > bottom && y <= self.area.bottom() + 24.0 {
            Some(DropTarget::New(TrackKind::Audio))
        } else {
            None
        }
    }

    pub(super) fn subtitle_target(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        y: f32,
    ) -> Option<SubtitleDropTarget> {
        if let Some(r) = self.at(y) {
            return Some(match r.track {
                RowTrack::Subtitle(id) => SubtitleDropTarget::Track(id),
                RowTrack::Track(_) => match p.subtitles(sheet_id).first() {
                    Some(first) => SubtitleDropTarget::Track(first.id),
                    None => SubtitleDropTarget::New,
                },
            });
        }
        let (top, _) = self.span();
        (y < top && y >= self.area.top() - 4.0 && !self.audio_page)
            .then_some(SubtitleDropTarget::New)
    }

    pub(super) fn phantom(&self, above: bool, audio: bool) -> TrackRect {
        let (top, bottom) = self.span();
        let rect = if above {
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
        TrackRect::new(rect, if audio { 1.0 } else { 0.3 })
    }

    pub(super) fn rect_of_target(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        target: DropTarget,
    ) -> TrackRect {
        match target {
            DropTarget::Track(id) => self.get_track(id).map_or_else(
                || {
                    let audio = p
                        .tracks(sheet_id)
                        .by_id(id)
                        .is_some_and(|t| t.kind == TrackKind::Audio);
                    self.phantom(!audio, audio)
                },
                |r| r.rect,
            ),
            DropTarget::New(TrackKind::Video) => self.phantom(true, false),
            DropTarget::New(TrackKind::Audio) => self.phantom(false, true),
        }
    }

    pub(super) fn rect_of_subtitle(&self, target: SubtitleDropTarget) -> TrackRect {
        match target {
            SubtitleDropTarget::Track(id) => self
                .get_subtitle(id)
                .map_or_else(|| self.phantom(true, false), |r| r.rect),
            SubtitleDropTarget::New => self.phantom(true, false),
        }
    }

    pub(super) fn rect_of_preview(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        row: PreviewRow,
    ) -> (TrackRect, Option<String>) {
        match row {
            PreviewRow::Track(DropTarget::Track(id)) => match self.get_track(id) {
                Some(r) => (r.rect, None),
                None => (
                    self.rect_of_target(p, sheet_id, DropTarget::Track(id)),
                    p.tracks(sheet_id).place_of(id),
                ),
            },
            PreviewRow::Track(target @ DropTarget::New(_)) => (
                self.rect_of_target(p, sheet_id, target),
                target.place(p, sheet_id),
            ),
            PreviewRow::Subtitle(SubtitleDropTarget::Track(id)) => match self.get_subtitle(id) {
                Some(r) => (r.rect, None),
                None => (
                    self.rect_of_subtitle(SubtitleDropTarget::Track(id)),
                    p.subtitle_index_of(sheet_id, id).map(SubtitleTrack::place),
                ),
            },
            PreviewRow::Subtitle(SubtitleDropTarget::New) => (
                self.rect_of_subtitle(SubtitleDropTarget::New),
                SubtitleDropTarget::New.place(p, sheet_id),
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Hit {
    Clip(ClipId),
    Edge(ClipId, Edge),
    Roll { outgoing: ClipId, incoming: ClipId },
    Slip(ClipId),
    AudioEdit { clip: ClipId, edge: Edge },
    Empty,
}

const ROLL: f32 = 3.0;
const EDGE: f32 = 10.0;
const AUDIO_EDIT: f32 = 12.0;
const SLIP: f32 = 9.0;
const FADE_EDGE: f32 = 5.0;
pub(super) const VOLUME_BAND: f32 = 20.0;
const VOLUME_INSET: f32 = 2.0;
const VOLUME_GRAB: f32 = 4.0;
pub(super) const KEY_GRAB: f32 = 5.0;
pub(super) const FADE_HANDLE: f32 = 4.0;

fn around(scale: &Scale, x: f32, px: f32) -> (i64, i64) {
    let frame = scale.frame(x);
    let slack = (f64::from(px) / scale.ppf).ceil() as i64 + 1;
    (frame.floor() as i64 - slack, frame.ceil() as i64 + slack)
}

fn with_next<'a>(track: TrackView<'a>, (a, b): (i64, i64)) -> Clips<'a> {
    let r = track.clips.range(a, b);
    (track.clips).part(r.start.saturating_sub(1)..(r.end + 1).min(track.clips.len()))
}

fn adjacent(a: Timed<&Clip>, b: Timed<&Clip>) -> bool {
    a.end() == b.start
}

pub(super) fn slip_handle(tr: &TrackRect, scale: &Scale, c: Timed<&Clip>) -> Option<Rect> {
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

fn near_clips<'a>(track: TrackView<'a>, scale: &Scale, pos: Pos2) -> Clips<'a> {
    with_next(track, around(scale, pos.x, EDGE))
}

pub(super) fn hit(track: TrackView<'_>, scale: &Scale, tr: &TrackRect, pos: Pos2) -> Hit {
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
            return Hit::AudioEdit { clip: c.id, edge };
        }
    }
    hit_clips(track, scale, tr, pos)
}

pub(super) fn hit_clips(track: TrackView<'_>, scale: &Scale, tr: &TrackRect, pos: Pos2) -> Hit {
    if !tr.rect.contains(pos) {
        return Hit::Empty;
    }
    let clips = near_clips(track, scale, pos);
    for [a, b] in clips.pairs() {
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
                outgoing: a.id,
                incoming: b.id,
            };
        }
        if -edge <= d && d < -ROLL {
            return Hit::Edge(a.id, Edge::Tail);
        }
        let edge_b = EDGE
            .min((scale.xf(b.end()) - scale.xf(b.start)) / 3.0)
            .max(ROLL + 1.0);
        if ROLL < d && d <= edge_b {
            return Hit::Edge(b.id, Edge::Head);
        }
    }
    for c in clips {
        let (x0, x1) = (scale.xf(c.start), scale.xf(c.end()));
        if pos.x < x0 - ROLL || pos.x > x1 + ROLL {
            continue;
        }
        let edge = EDGE.min((x1 - x0) / 3.0);
        if pos.x - x0 <= edge && pos.x >= x0 - ROLL {
            return Hit::Edge(c.id, Edge::Head);
        }
        if x1 - pos.x <= edge && pos.x <= x1 + ROLL {
            return Hit::Edge(c.id, Edge::Tail);
        }
        if pos.x < x0 || pos.x >= x1 {
            continue;
        }
        if speed_labels(tr, scale, c)
            .iter()
            .any(|l| l.rect.contains(pos))
        {
            return Hit::Clip(c.id);
        }
        if slip_handle(tr, scale, c).is_some_and(|h| h.contains(pos)) {
            return Hit::Slip(c.id);
        }
        return Hit::Clip(c.id);
    }
    Hit::Empty
}

pub(super) fn sound_band(tr: &TrackRect, scale: &Scale, c: Timed<&Clip>) -> Option<Rect> {
    c.audio.as_ref()?;
    let (ra, rb) = (c.start, c.end());
    let (a0, a1) = (scale.xf(ra), scale.xf(rb).max(scale.xf(ra) + 1.0));
    Some(Rect::from_x_y_ranges(
        a0..=a1,
        tr.audio_top..=tr.rect.bottom(),
    ))
}

pub(super) const SPEED_STRIP: f32 = 16.0;
const SPEED_LABEL: f32 = 52.0;

pub(super) struct SpeedLabel {
    pub(super) at: i64,
    pub(super) speed: f64,
    pub(crate) rect: Rect,
}

pub(super) fn speed_strip(tr: &TrackRect, scale: &Scale, c: Timed<&Clip>) -> Option<Rect> {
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

pub(super) fn elastic(c: &Clip) -> bool {
    c.takes_speed() && c.audio.as_ref().is_some_and(|a| !a.elastic_wave.is_off())
}

pub(super) fn elastic_strip(tr: &TrackRect, scale: &Scale, c: Timed<&Clip>) -> Option<Rect> {
    if !elastic(&c) {
        return None;
    }
    let band = sound_band(tr, scale, c)?;
    (band.height() >= 2.0 * SPEED_STRIP)
        .then(|| Rect::from_x_y_ranges(band.x_range(), band.top()..=band.top() + SPEED_STRIP))
}

pub(super) fn elastic_close(strip: Rect) -> Rect {
    Rect::from_min_size(strip.min, vec2(SPEED_STRIP, SPEED_STRIP))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum OnElastic {
    Close,
    Key(i64),
    Edge(i64),
    Clip(i64),
}

const ELASTIC_KEY: f32 = 5.0;
const ELASTIC_EDGE: f32 = 4.0;

pub(super) fn elastic_target(
    t: TrackView<'_>,
    scale: &Scale,
    tr: &TrackRect,
    pos: Pos2,
    view: Option<ClipId>,
) -> Option<(ClipId, OnElastic)> {
    let f = scale.under(pos.x);
    let near = t.clips.within(f - 1, f + 2);
    let open = || near.iter().filter(|c| elastic(c) && view == Some(c.id));
    let band = |c: Timed<&Clip>, grow: f32| {
        sound_band(tr, scale, c).is_some_and(|b| b.expand2(vec2(grow, 0.0)).contains(pos))
    };
    let c = (open().find(|&c| band(c, 0.0))).or_else(|| open().find(|&c| band(c, ELASTIC_EDGE)))?;
    let strip = elastic_strip(tr, scale, c)?;
    if elastic_close(strip).contains(pos) {
        return Some((c.id, OnElastic::Close));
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
    Some((c.id, on))
}

pub(crate) fn elastic_keys(c: Timed<&Clip>) -> Vec<i64> {
    c.speed.as_ref().map_or(Vec::new(), |s| {
        s.keyframes()
            .iter()
            .map(|k| c.start + k.frame - s.skip)
            .filter(|t| (c.start..=c.end()).contains(t))
            .collect()
    })
}

pub(super) fn speed_keyframes(c: Timed<&Clip>) -> Vec<i64> {
    c.speed.as_ref().map_or(Vec::new(), |s| {
        s.keyframes()
            .iter()
            .map(|k| c.start + k.frame - s.skip)
            .filter(|t| (c.start + 1..c.end()).contains(t))
            .collect()
    })
}

pub(super) fn speed_labels(tr: &TrackRect, scale: &Scale, c: Timed<&Clip>) -> Vec<SpeedLabel> {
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

pub(super) fn speed_label_at(
    p: &Project,
    sheet_id: &SheetId,
    rows: &Rows,
    scale: &Scale,
    pos: Pos2,
) -> Option<(ClipId, SpeedLabel)> {
    let r = rows.at(pos.y)?;
    let t = p.tracks(sheet_id).by_id(r.track.track()?)?;
    let f = scale.under(pos.x);
    let c = t.clips.within(f, f + 1).first()?;
    speed_labels(&r.rect, scale, c)
        .into_iter()
        .find(|l| l.rect.contains(pos))
        .map(|l| (c.id, l))
}

pub(super) fn volume_level(gain_db: f64) -> f64 {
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

pub(super) fn volume_gain(level: f64) -> f64 {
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

pub(super) fn volume_span(band: Rect) -> f32 {
    (band.height() - 2.0 * VOLUME_INSET).max(1.0)
}

pub(super) fn level_at(band: Rect, y: f32) -> f64 {
    f64::from((band.bottom() - VOLUME_INSET - y) / volume_span(band)).clamp(0.0, 1.0)
}

pub(super) fn volume_y(band: Rect, gain_db: f64) -> Option<f32> {
    (band.height() >= VOLUME_BAND)
        .then(|| band.bottom() - VOLUME_INSET - volume_span(band) * volume_level(gain_db) as f32)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum OnVolume {
    Line,
    Key(i64),
    Handle(i64, bool),
}

pub(super) fn curve_y(band: Rect, c: Timed<&Clip>, t: f64) -> Option<f32> {
    volume_y(band, c.gain_at(t)?)
}

pub(super) fn key_point(band: Rect, scale: &Scale, c: Timed<&Clip>, k: &Keyframe) -> Option<Pos2> {
    let x = scale.x(c.key_time(k.frame));
    band.x_range()
        .contains(x)
        .then(|| Some(pos2(x, volume_y(band, k.value)?)))
        .flatten()
}

pub(super) fn handle_point(
    band: Rect,
    scale: &Scale,
    c: Timed<&Clip>,
    i: usize,
    out: bool,
) -> Option<Pos2> {
    let keys = &c.audio.as_ref()?.gain_keys;
    let (a, b) = if out {
        (keys.get(i)?, keys.get(i + 1)?)
    } else {
        (keys.get(i.checked_sub(1)?)?, keys.get(i)?)
    };
    let (frame, value) = vidcut_project::keyframes::handle_point(a, b, out)?;
    let x = scale.x(c.time_of(frame));
    let y = volume_y(band, value.clamp(*GAIN.start(), *GAIN.end()))?;
    band.x_range().contains(x).then_some(pos2(x, y))
}

pub(super) fn chosen_on(chosen: &[(ClipId, i64)], c: &Clip, frame: i64) -> bool {
    chosen.iter().any(|(id, f)| *id == c.id && *f == frame)
}

pub(super) fn volume_target(
    track: TrackView<'_>,
    scale: &Scale,
    tr: &TrackRect,
    pos: Pos2,
    chosen: &[(ClipId, i64)],
) -> Option<(ClipId, Rect, OnVolume)> {
    if track.locked {
        return None;
    }
    let frame = scale.under(pos.x);
    let clips = with_next(track, (frame - 1, frame + 2));
    let near = |q: Pos2| (q - pos).length() <= KEY_GRAB;
    for c in clips {
        let Some(band) = sound_band(tr, scale, c).filter(|b| b.height() >= VOLUME_BAND) else {
            continue;
        };
        let keys = c.audio.as_ref().map_or(&[][..], |a| &a.gain_keys[..]);
        for (i, k) in keys.iter().enumerate() {
            if !chosen_on(chosen, &c, k.frame) {
                continue;
            }
            for out in [false, true] {
                if handle_point(band, scale, c, i, out).is_some_and(near) {
                    return Some((c.id, band, OnVolume::Handle(k.frame, out)));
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
                return Some((0.0, c.id, band, OnVolume::Key(k.frame)));
            }
            let y = curve_y(band, c, scale.frame(pos.x))?;
            let off = (pos.y - y).abs();
            (off <= VOLUME_GRAB).then_some((off, c.id, band, OnVolume::Line))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id, band, on)| (id, band, on))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum OnFade {
    Length(bool),
    Curve(bool),
}

pub(super) fn fade_y(band: Rect, gain: f64) -> f32 {
    band.bottom() - band.height() * gain.clamp(0.0, 1.0) as f32
}

pub(super) fn fade_gain(band: Rect, y: f32) -> f64 {
    f64::from((band.bottom() - y) / band.height().max(1.0)).clamp(0.0, 1.0)
}

pub(super) fn fade_span(scale: &Scale, c: Timed<&Clip>, falling: bool) -> (f64, f64) {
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

pub(super) fn fade_handle(band: Rect, scale: &Scale, c: Timed<&Clip>, falling: bool) -> Pos2 {
    let (a, b) = fade_span(scale, c, falling);
    let x = if falling { a } else { b };
    pos2(x as f32, band.top() + FADE_HANDLE)
}

pub(super) fn fade_point(
    band: Rect,
    scale: &Scale,
    c: Timed<&Clip>,
    falling: bool,
) -> Option<Pos2> {
    let a = c.audio.as_ref()?;
    let f = if falling { a.fade_out } else { a.fade_in }?;
    let (x0, x1) = fade_span(scale, c, falling);
    let x = x0 + (x1 - x0) * f.x_point / 100.0;
    Some(pos2(x as f32, fade_y(band, f.level())))
}

pub(super) fn fade_target(
    track: TrackView<'_>,
    scale: &Scale,
    tr: &TrackRect,
    pos: Pos2,
) -> Option<(ClipId, OnFade)> {
    if track.locked {
        return None;
    }
    let frame = scale.under(pos.x);
    let near = |q: Pos2| (q - pos).length() <= KEY_GRAB;
    let mut best: Option<(f32, ClipId, OnFade)> = None;
    for c in with_next(track, (frame - 1, frame + 2)) {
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
                    best = Some((d, c.id, on));
                }
            }
        }
    }
    best.map(|(_, id, on)| (id, on))
}

pub(crate) fn track_transition<'a>(
    p: &Project,
    track: TrackView<'a>,
    at: i64,
) -> Option<&'a Transition> {
    if !matches!(track.kind, TrackKind::Video | TrackKind::Audio) {
        return None;
    }
    let mut near = placed_in(p, track, (at, at)).into_iter();
    near.find(|x| x.0 == at).map(|x| x.1)
}

pub(super) fn picture_transition<'a>(
    p: &Project,
    track: TrackView<'a>,
    at: i64,
) -> Option<&'a Transition> {
    (track.kind == TrackKind::Video)
        .then(|| track_transition(p, track, at))
        .flatten()
}

pub(super) fn fade_edge_at(
    p: &Project,
    track: TrackView<'_>,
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
    let near = placed_in(p, track, around(scale, pos.x, FADE_EDGE));
    near.into_iter().find_map(|(at, x)| {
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

pub(super) fn transition_at(
    p: &Project,
    track: TrackView<'_>,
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

pub(super) fn transition_over(
    p: &Project,
    track: TrackView<'_>,
    scale: &Scale,
    x: f32,
) -> Option<i64> {
    if !matches!(track.kind, TrackKind::Video | TrackKind::Audio) {
        return None;
    }
    let near = placed_in(p, track, around(scale, x, 0.0));
    near.into_iter().find_map(|(at, t)| {
        (scale.xf(at - t.before) <= x && x <= scale.xf(at + t.after)).then_some(at)
    })
}

pub(super) fn transition_span(p: &Project, track: TrackView<'_>, at: i64) -> Option<(i64, i64)> {
    track_transition(p, track, at).map(|x| (at - x.before, at + x.after))
}

pub(super) fn clip_edge_near(track: TrackView<'_>, scale: &Scale, x: f32, px: f32) -> Option<i64> {
    let (a, b) = around(scale, x, px);
    let near = track.clips.within(a, b);
    let edges = near.iter().flat_map(|c| [c.start, c.end()]);
    closest(std::iter::once(0).chain(edges), scale, x, px)
}

pub(super) fn layer_row(t: TrackView<'_>, tr: &TrackRect, k: usize) -> TrackRect {
    let h = tr.rect.height() / (t.layers.len() + 2) as f32;
    let top = tr.rect.top() + h * k as f32;
    let rect = Rect::from_x_y_ranges(tr.rect.x_range(), top..=top + h - 1.0);
    TrackRect::new(rect, 1.0)
}

pub(super) fn layer_at(t: TrackView<'_>, tr: &TrackRect, y: f32) -> usize {
    let n = t.layers.len() + 2;
    let h = tr.rect.height() / n as f32;
    (((y - tr.rect.top()) / h).floor().max(0.0) as usize).min(n - 1)
}

pub(super) fn shows_layers(rows: &Rows, t: TrackView<'_>) -> bool {
    rows.layers && t.kind == TrackKind::Audio
}

pub(super) fn in_drop_row(
    p: &Project,
    sheet_id: &SheetId,
    rows: &Rows,
    track: TrackId,
    y: f32,
) -> bool {
    let (Some(t), Some(r)) = (p.tracks(sheet_id).by_id(track), rows.get_track(track)) else {
        return false;
    };
    shows_layers(rows, t) && layer_at(t, &r.rect, y) == 0
}

fn hit_top(
    p: &Project,
    sheet_id: &SheetId,
    rows: &Rows,
    t: TrackView<'_>,
    scale: &Scale,
    tr: &TrackRect,
    pos: Pos2,
) -> Hit {
    match rows.audio_page {
        true => hit_clips(t, scale, tr, pos),
        false => band_hit(p, sheet_id, rows, t, scale, tr, pos).unwrap_or_else(|| {
            if t.kind == TrackKind::Audio && transition_at(p, t, scale, tr, pos).is_some() {
                hit_clips(t, scale, tr, pos)
            } else {
                hit(t, scale, tr, pos)
            }
        }),
    }
}

fn upper_hit(t: TrackView<'_>, k: usize, scale: &Scale, pos: Pos2) -> Hit {
    let found = t
        .row(k)
        .and_then(|l| l.get(l.covering(scale.under(pos.x))?));
    found.map_or(Hit::Empty, |c| Hit::Clip(c.id))
}

fn shown_hit(p: &Project, sheet_id: &SheetId, t: TrackView<'_>, scale: &Scale, pos: Pos2) -> Hit {
    let f = scale.under(pos.x);
    let up = vidcut_project::layers::raised(t, f, f + 1);
    let top = up.first().map(|(c, ..)| p.tracks(sheet_id).by_no(c.no()));
    top.map_or(Hit::Empty, |c| Hit::Clip(c.id))
}

pub(super) fn hit_rows(
    p: &Project,
    sheet_id: &SheetId,
    rows: &Rows,
    scale: &Scale,
    pos: Pos2,
) -> (Option<RowTrack>, Hit) {
    match rows.at(pos.y) {
        Some(r) => {
            let what = match r.track.track().and_then(|id| p.tracks(sheet_id).by_id(id)) {
                None => Hit::Empty,
                Some(t) if shows_layers(rows, t) => match layer_at(t, &r.rect, pos.y) {
                    0 => Hit::Empty,
                    s => match t.layers.len() + 1 - s {
                        0 => hit_top(p, sheet_id, rows, t, scale, &layer_row(t, &r.rect, s), pos),
                        k => upper_hit(t, k, scale, pos),
                    },
                },
                Some(t) => match shown_hit(p, sheet_id, t, scale, pos) {
                    Hit::Empty => hit_top(p, sheet_id, rows, t, scale, &r.rect, pos),
                    h => h,
                },
            };
            (Some(r.track), what)
        }
        None => (None, Hit::Empty),
    }
}

pub(super) fn edit_near(track: TrackView<'_>, scale: &Scale, x: f32, px: f32) -> Option<i64> {
    let mut points = vec![0];
    if let Some(last) = track.clips.last() {
        points.push(last.end());
    }
    let (a, b) = around(scale, x, px);
    let cuts = track.clips.within(a, b);
    let cuts = cuts.pairs().filter(|&[a, b]| adjacent(a, b));
    points.extend(cuts.map(|[a, _]| a.end()));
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
pub(super) struct Snap {
    pub(super) playhead: Option<i64>,
    clips: HashSet<ClipId>,
    cues: HashSet<CueId>,
}

pub(crate) use crate::controls::grid::SNAP_PX;

impl Snap {
    pub(super) fn besides(clips: &[ClipId]) -> Self {
        let clips = clips.iter().copied().collect();
        Self {
            clips,
            ..Self::default()
        }
    }

    pub(super) fn besides_cues(cues: &[CueId]) -> Self {
        let cues = cues.iter().copied().collect();
        Self {
            cues,
            ..Self::default()
        }
    }

    pub(super) fn snap(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        frame: i64,
        scale: &Scale,
        px: f32,
    ) -> Option<i64> {
        let reach = ((f64::from(px) / scale.ppf).ceil() as i64).saturating_add(1);
        let (a, b) = (frame.saturating_sub(reach), frame.saturating_add(reach));
        let clips = (p.tracks(sheet_id).iter())
            .flat_map(|t| t.clips.within(a, b).iter())
            .filter(|c| !self.clips.contains(&c.id))
            .flat_map(|c| [c.start, c.end()]);
        let cues = (p.subtitles(sheet_id).iter())
            .flat_map(|t| t.cues.iter().take_while(|c| c.start < b))
            .filter(|c| c.end() > a && !self.cues.contains(&c.id))
            .flat_map(|c| [c.start, c.end()]);
        clips
            .chain(cues)
            .chain(p.markers(sheet_id).iter().map(|k| k.at))
            .chain(p.marks(sheet_id).mark_in)
            .chain(p.marks(sheet_id).mark_out)
            .chain(self.playhead)
            .chain(std::iter::once(0))
            .filter(|&t| ((t - frame) as f64 * scale.ppf).abs() <= f64::from(px))
            .min_by_key(|&t| ((t - frame).abs(), t))
    }

    pub(super) fn snap_block(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        start: i64,
        len: i64,
        scale: &Scale,
        px: f32,
    ) -> (i64, Option<i64>) {
        let head = self
            .snap(p, sheet_id, start, scale, px)
            .map(|t| (t - start, t));
        let tail = self
            .snap(p, sheet_id, start + len, scale, px)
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
    use vidcut_project::model::{MediaId, NextIds, Track, TrackKind, Tracks};

    use super::*;

    pub(crate) fn clip(
        id: ClipId,
        media: MediaId,
        start: i64,
        duration: i64,
    ) -> vidcut_project::model::Timed {
        vidcut_project::model::Timed {
            start,
            clip: Clip {
                id,
                source: vidcut_project::model::ClipSource::Media(media),
                duration,
                source_in: 0,
                phase: 0.0,
                video: true,
                audio: None,
                enabled: true,
                name: None,
                effects: None,
                picture: None,
                speed: None,
                retime: vidcut_project::model::ClipRetime::Project,
                color: None,
                render_cache: vidcut_project::model::ClipCache::Auto,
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
        }
    }

    fn track() -> Track {
        let mut ids = NextIds::first();
        let media = ids.alloc_media();
        Track {
            clips: vec![
                clip(ids.alloc_clip(), media, 0, 100),
                clip(ids.alloc_clip(), media, 100, 50),
                clip(ids.alloc_clip(), media, 200, 100),
            ]
            .into(),
            ..Track::new(ids.alloc_track(), TrackKind::Video)
        }
    }

    fn setup() -> (Tracks, Scale, TrackRect) {
        let tr = TrackRect::new(
            Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 100.0)),
            0.3,
        );
        (vec![track()].into(), Scale::fit(0.0, 1000.0, 500), tr)
    }

    #[test]
    fn edit_points_near_the_pointer() {
        let (tracks, s, _) = setup();
        let t = tracks.at(0);
        assert_eq!(edit_near(t, &s, 203.0, 6.0), Some(100));
        assert_eq!(edit_near(t, &s, 2.0, 6.0), Some(0));
        assert_eq!(edit_near(t, &s, 596.0, 6.0), Some(300));
        assert_eq!(edit_near(t, &s, 300.0, 6.0), None);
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
        let mut p = Project::new(Default::default());
        let v2 = p.alloc_track_id();
        let v1 = p.alloc_track_id();
        let a1 = p.alloc_track_id();
        let rows = Rows::stack(
            &[
                (RowTrack::Track(v2), 80.0, 0.0),
                (RowTrack::Track(v1), 130.0, 0.25),
                (RowTrack::Track(a1), 60.0, 0.0),
            ],
            Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 180.0)),
            22.0,
            6.0,
            None,
            false,
        );
        assert_eq!(rows.get_track(v2).unwrap().rect.rect.height().round(), 79.0);
        assert_eq!(
            rows.get_track(v1).unwrap().rect.rect.height().round(),
            129.0
        );
        assert_eq!(rows.get_track(a1).unwrap().rect.rect.height().round(), 59.0);
        assert!(rows.overflow(6.0) > 0.0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HeaderParts {
    pub(crate) icons: [Rect; 5],
    pub(crate) name: Rect,
    pub(crate) label: Rect,
}

const HEADER_TOGGLE: f32 = 17.0;
const HEADER_GAP: f32 = 2.0;
const HEADER_LINE: f32 = 18.0;
pub(super) const HEADER_LABEL: f32 = 28.0;

pub(super) fn source_strip(header: Rect) -> (Rect, Rect) {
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

pub(super) const SOURCE_ROW: f32 = HEADER_LINE + 2.0 * HEADER_GAP;

pub(super) const TWO_LINES: f32 = 2.0 * HEADER_LINE + 3.0 * HEADER_GAP;

pub(crate) fn header_parts(header: Rect) -> HeaderParts {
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

pub(super) struct AudioHeaderParts {
    pub(super) label: Rect,
    pub(super) name: Option<Rect>,
    pub(super) buttons: [Rect; 3],
    pub(super) fader: Rect,
    pub(super) outputs: Option<Rect>,
    pub(super) automation: Option<Rect>,
    pub(super) meter: Rect,
}

const HEADER_FADER: f32 = 64.0;

pub(super) fn audio_header_parts(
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
