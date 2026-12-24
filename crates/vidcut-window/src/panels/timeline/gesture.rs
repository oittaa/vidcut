use crate::bridge::Picks;
use std::collections::HashSet;
use std::time::{Duration, Instant};
use vidcut_project::model::{CueId, MarkerId, SheetId, Timed, TimelineId};

use eframe::egui::{Modifiers, Pos2, Rect};
use vidcut_commands::{
    AnyTrackRef, ClipRef, ClipSet, CueRef, EditCommand, EditDissolve, EditInsert, EditMove,
    EditOverwrite, EditRateStretch, EditRippleOverwrite, EditTransition, EditTrim,
    GeneratorSettings, GeneratorsAdd, HolderRef, KeyframesAdd, KeyframesPick, KeyframesSet,
    MediaCommand, MediaMarksSet, MoveMode, OneOrMany, PictureCommand, ProjectCommand, Request,
    SelectionSet, SourceParams, SubtitleTrackRef, SubtitlesCommand, SubtitlesImport, SubtitlesSet,
    TimelineCommand, TimelineRef, TitlesAdd, TrackRef, TrackSet,
};
use vidcut_project::fader::GAIN;
use vidcut_project::fades::{X_LEVEL, X_POINT};
use vidcut_project::model::{
    AudioTransition, Clip, ClipId, EffectType, GeneratorKind, Handle, KeyValue, Keyframe, MarkPart,
    Marks, Media, MediaId, PictureTransition, Project, SoundFade, SubtitleSlot, SubtitleTrackId,
    TrackId, TrackKind, TrackSlot, TrackView,
};
use vidcut_project::sound_sets::SoundFadeSet;
use vidcut_project::time::{RangeEnd, RangeSpec, TimeSpec};

use super::edit_points::linked_gaps;
use super::edits::{Plan, Ripple, Trim, applied};
use super::geometry::{
    DropTarget, Hit, PreviewRow, Rows, SNAP_PX, Scale, Snap, SubtitleDropTarget, clip_edge_near,
    edit_near, fade_gain, fade_span, hit_rows, in_drop_row, level_at, sound_band, transition_over,
    transition_span, volume_gain, volume_level, volume_span, volume_y,
};
use super::{EditSel, Side};
use crate::bridge;
use vidcut_project::lookup::implied::{Implied, retimed};
use vidcut_project::lookup::speed::paced;
use vidcut_project::lookup::{filmstrip, move_room, shortest_gap};
use vidcut_project::model::Edge;
use vidcut_project::{lookup, model};

pub(super) const HOVER: Duration = Duration::from_millis(800);

const VOLUME_FINE: f64 = 0.1;

const AXIS_PX: f32 = 3.0;

pub(super) const SAFE_EDIT_HOLD: Duration = Duration::from_millis(600);

pub(super) const HELD_FRAME: Duration = Duration::from_millis(16);

const DROP_EDIT_PX: f32 = 6.0;

const TRANSITION_EDGE_PX: f32 = 24.0;

const TRANSITION_CENTER_PX: f32 = 6.0;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Gesture {
    Compound {
        compound: TimelineId,
        name: String,
        len: i64,
        nested: bool,
    },
    Scrub {
        drag_content: bool,
        from: f64,
    },
    Move {
        clips: Vec<ClipId>,
        from: TrackId,
        grab: f64,
        start: i64,
        len: i64,
        least: LeastStart,
    },
    Trim {
        clip: ClipId,
        edge: Edge,
        from: i64,
        ripple: Ripple,
    },
    RateStretch {
        clip: ClipId,
        edge: Edge,
        from: i64,
        ripple: Ripple,
    },
    RangeSelect {
        anchor: i64,
        additive: bool,
    },
    Roll {
        outgoing: ClipId,
        from: i64,
    },
    Edits {
        edits: Vec<EditSel>,
        lead: EditSel,
        clips: Vec<ClipId>,
        each: bool,
    },
    Slip {
        clips: Vec<ClipId>,
    },
    Slide {
        clip: ClipId,
        clips: Vec<ClipId>,
        room: Option<(i64, i64)>,
    },
    GapTrim {
        track: TrackId,
        gap: (i64, i64),
        edge: Edge,
    },
    Fade {
        track: TrackId,
        at: i64,
        end: bool,
        before: i64,
        after: i64,
        sound: bool,
    },
    AudioRoll {
        clip: ClipId,
        edge: Edge,
        from: i64,
    },
    Marquee {
        additive: bool,
        edits: bool,
    },
    Marker {
        id: MarkerId,
        from: i64,
    },
    Mark {
        is_in: bool,
        from: i64,
        part: Option<MarkPart>,
    },
    PreviewMark {
        media: MediaId,
        implied: Implied,
    },
    Media {
        media: MediaId,
        range: (i64, i64),
        video_only: bool,
        audio_only: bool,
        audio_stream: Option<u32>,
        rest: Vec<(MediaId, (i64, i64))>,
        grab: usize,
    },
    Bin {
        path: String,
    },
    Subtitles {
        media: MediaId,
        cues: Vec<(i64, i64)>,
    },
    Title {
        template: Box<crate::controls::title::Template>,
        len: i64,
    },
    Generator {
        kind: GeneratorKind,
        settings: GeneratorSettings,
        label: String,
        len: i64,
    },
    Adjustment {
        len: i64,
    },
    Transition {
        kind: PictureTransition,
        label: &'static str,
    },
    AudioTransition {
        kind: AudioTransition,
        label: &'static str,
    },
    Effect {
        kind: EffectType,
        label: &'static str,
    },
    AudioPlugin {
        format: vidcut_project::model::PluginFormat,
        id: String,
        label: String,
    },
    Look {
        name: String,
    },
    CueMove {
        cues: Vec<CueId>,
        from: SubtitleTrackId,
        grab: f64,
        start: i64,
        len: i64,
    },
    CueTrim {
        cue: CueId,
        edge: Edge,
        from: i64,
    },
    Volume {
        clips: Vec<ClipId>,
        clip: ClipId,
        level: f64,
        last: f32,
        span: f32,
        at: f64,
    },
    Key {
        clip: ClipId,
        frame: i64,
        keys: Vec<(ClipId, i64)>,
        across: Option<bool>,
    },
    NewKey {
        clip: ClipId,
        across: Option<bool>,
    },
    KeyHandle {
        clip: ClipId,
        frame: i64,
        out: bool,
    },
    FadeLength {
        clip: ClipId,
        falling: bool,
    },
    FadeCurve {
        clip: ClipId,
        falling: bool,
    },
    Elastic {
        clip: ClipId,
        at: i64,
        slide: bool,
    },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) enum Target {
    #[default]
    None,
    Insert(i64),
    Replace(ClipId),
    Overwrite(i64, i64),
    Append,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Preview {
    pub(crate) request: Option<Request>,
    pub(super) target: Target,
    pub(super) ghost: Option<(i64, i64)>,
    pub(super) snapped: Option<i64>,
    pub(super) delta: Option<(i64, Option<i64>)>,
    pub(super) seek: Option<i64>,
    pub(super) marquee: Option<Rect>,
    pub(super) blocked: bool,
    pub(super) row: Option<PreviewRow>,
    pub(super) cues: Vec<(i64, i64)>,
    pub(super) marks: Option<Marks>,
    pub(super) source_marks: Option<(MediaId, Marks)>,
    pub(super) marker: Option<(MarkerId, i64)>,
    pub(super) gains: Option<Gains>,
    pub(crate) trims: Vec<Trim>,
    pub(super) edits: Option<Vec<EditSel>>,
    pub(super) alone: bool,
    pub(super) ripple: Ripple,
    pub(super) fades: Option<Fades>,
    pub(super) elastic: Option<Elastic>,
    pub(super) note: Option<String>,
    pub(super) range: Option<(i64, i64)>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct LeastStart {
    along: i64,
    across: i64,
}

impl LeastStart {
    pub(super) fn of(
        p: &Project,
        sheet_id: &SheetId,
        clips: &[ClipId],
        start: i64,
        gap: bool,
    ) -> Self {
        let least = |stays| (start + move_room(p, sheet_id, clips, stays, gap)).max(0);
        Self {
            along: least(true),
            across: least(false),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Elastic {
    pub(super) clip: ClipId,
    pub(super) at: i64,
    pub(super) to: i64,
    pub(super) slide: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Fades {
    pub(super) clip: ClipId,
    pub(super) fade_in: Option<SoundFade>,
    pub(super) fade_out: Option<SoundFade>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Gains {
    pub(super) clips: Vec<(ClipId, f64)>,
    pub(super) keys: Vec<(ClipId, Vec<Keyframe>)>,
    pub(super) picked: Vec<(ClipId, i64)>,
    pub(super) shown: f64,
    pub(super) y: Option<f32>,
}

impl Preview {
    pub(super) fn has_moved(&self) -> bool {
        !self.trims.is_empty()
            || self.elastic.is_some()
            || self.marks.is_some()
            || self.source_marks.is_some()
            || self.marker.is_some()
            || self.gains.is_some()
            || self.fades.is_some()
    }

    pub(super) fn same_move(&self, other: &Self) -> bool {
        if !self.trims.is_empty() || !other.trims.is_empty() {
            return self.trims == other.trims
                && self.alone == other.alone
                && self.ripple == other.ripple;
        }
        if self.elastic.is_some() || other.elastic.is_some() {
            return self.elastic == other.elastic;
        }
        let same_gains = match (&self.gains, &other.gains) {
            (None, None) => true,
            (Some(a), Some(b)) => a.clips == b.clips && a.keys == b.keys,
            _ => false,
        };
        self.marks == other.marks
            && self.source_marks == other.source_marks
            && self.marker == other.marker
            && same_gains
            && self.fades == other.fades
    }

    pub(crate) fn moved(&self, p: &Project, sheet_id: &SheetId) -> Option<Project> {
        if !self.trims.is_empty() {
            return applied(p, &self.trims, self.alone, self.ripple).ok();
        }
        if let Some(e) = &self.elastic {
            let mut moved = p.clone();
            let command = Request::Edit(EditCommand::SpeedMove {
                clips: OneOrMany::One(ClipRef::Id(e.clip)),
                at: TimeSpec::Frames(e.at),
                to: TimeSpec::Frames(e.to),
                slide: e.slide,
            });
            bridge::ask().preview(&mut moved, &[command]).ok()?;
            return Some(moved);
        }
        if self.marks.is_none()
            && self.source_marks.is_none()
            && self.marker.is_none()
            && self.gains.is_none()
            && self.fades.is_none()
        {
            return None;
        }
        let mut moved = p.clone();
        if let Some(m) = &self.marks {
            *moved.marks_mut(sheet_id) = m.clone();
        }
        if let Some((id, marks)) = &self.source_marks
            && let Some(m) = moved.media.get_mut(*id)
        {
            m.marks = marks.clone();
        }
        if let Some((id, to)) = &self.marker
            && let Some(k) = moved.markers_mut(sheet_id).iter_mut().find(|k| k.id == *id)
        {
            k.at = *to;
        }
        for (id, gain) in self.gains.iter().flat_map(|g| &g.clips) {
            if let Some((ti, ci)) = moved.find_clip(sheet_id, *id)
                && let Some(a) = moved.tracks_mut(sheet_id).clip_mut(ti, ci).audio.as_mut()
            {
                a.gain_db = *gain;
            }
        }
        for (id, keys) in self.gains.iter().flat_map(|g| &g.keys) {
            if let Some((ti, ci)) = moved.find_clip(sheet_id, *id)
                && let Some(a) = moved.tracks_mut(sheet_id).clip_mut(ti, ci).audio.as_mut()
            {
                a.gain_keys.clone_from(keys);
            }
        }
        if let Some(f) = &self.fades
            && let Some((ti, ci)) = moved.find_clip(sheet_id, f.clip)
            && let Some(a) = moved.tracks_mut(sheet_id).clip_mut(ti, ci).audio.as_mut()
        {
            a.fade_in = f.fade_in;
            a.fade_out = f.fade_out;
        }
        Some(moved)
    }
}

pub(super) struct Ctx<'a> {
    pub(super) project: &'a Project,
    pub(super) scale: Scale,
    pub(super) rows: &'a Rows,
    pub(super) snap: Option<&'a Snap>,
    pub(super) safe_edit: bool,
    pub(super) alone: bool,
    pub(super) edit_page: bool,
    pub(super) ripple: Ripple,
    pub(super) selected: &'a Picks,
}

impl Ctx<'_> {
    fn v1(&self, sheet_id: &SheetId) -> Option<TrackView<'_>> {
        self.project.tracks(sheet_id).by_slot(TrackSlot::MAIN)
    }

    fn clip(&self, sheet_id: &SheetId, id: ClipId) -> Option<Timed<&Clip>> {
        self.project.clip(sheet_id, id)
    }

    fn track_of(&self, sheet_id: &SheetId, id: ClipId) -> Option<TrackView<'_>> {
        self.project
            .find_clip(sheet_id, id)
            .map(|(ti, _)| self.project.tracks(sheet_id).at(ti))
    }

    fn snapped(&self, sheet_id: &SheetId, frame: i64) -> (i64, Option<i64>) {
        match self
            .snap
            .and_then(|s| s.snap(self.project, sheet_id, frame, &self.scale, SNAP_PX))
        {
            Some(t) => (t, Some(t)),
            None => (frame, None),
        }
    }
}

pub(super) fn swipe(from: f64, dx: f32, ppf: f64, drag_content: bool, end: i64) -> f64 {
    let frames = f64::from(dx) / ppf;
    let to = if drag_content {
        from - frames
    } else {
        from + frames
    };
    to.clamp(0.0, end as f64)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Drag {
    pub(crate) gesture: Gesture,
    pub(crate) press: Pos2,
    pub(super) fine: bool,
    pub(super) keys: Modifiers,
    pub(crate) from_source_clip: bool,
    pub(super) ripple_flipped: bool,
    pub(super) selected_ranges: Vec<vidcut_commands::FrameRange>,
    hover: Option<(ClipId, Instant)>,
    blocked_since: Option<Instant>,
}

impl Drag {
    pub(super) fn new(gesture: Gesture, press: Pos2) -> Self {
        Self {
            gesture,
            press,
            fine: false,
            keys: Modifiers::NONE,
            from_source_clip: false,
            ripple_flipped: false,
            selected_ranges: Vec::new(),
            hover: None,
            blocked_since: None,
        }
    }

    pub(super) fn update(
        &mut self,
        sheet_id: &SheetId,
        pos: Pos2,
        now: Instant,
        ctx: &Ctx,
    ) -> Preview {
        match &mut self.gesture {
            Gesture::Volume {
                clips,
                clip,
                level,
                last,
                span,
                at,
            } => {
                let step = if self.fine { VOLUME_FINE } else { 1.0 };
                let moved = f64::from(*last - pos.y) / f64::from(span.max(1.0)) * step;
                *level = (*level + moved).clamp(0.0, 1.0);
                *last = pos.y;
                return volume_preview(sheet_id, ctx, clips, *clip, *level, *at);
            }
            Gesture::Key {
                clip,
                frame,
                keys,
                across,
            } => {
                let d = pos - self.press;
                if self.fine && across.is_none() && d.length() >= AXIS_PX {
                    *across = Some(d.x.abs() >= d.y.abs());
                }
                return key_preview(
                    sheet_id,
                    ctx,
                    (self.press, pos),
                    *across,
                    *clip,
                    *frame,
                    keys,
                );
            }
            Gesture::NewKey { clip, across } => {
                let d = pos - self.press;
                if self.fine && across.is_none() && d.length() >= AXIS_PX {
                    *across = Some(d.x.abs() >= d.y.abs());
                }
                return new_key_preview(sheet_id, ctx, (self.press, pos), *across, *clip);
            }
            Gesture::KeyHandle { clip, frame, out } => {
                return handle_preview(sheet_id, ctx, pos, *clip, *frame, *out);
            }
            Gesture::FadeLength { clip, falling } => {
                return fade_length_preview(sheet_id, ctx, pos, *clip, *falling);
            }
            Gesture::FadeCurve { clip, falling } => {
                return fade_curve_preview(sheet_id, ctx, pos, *clip, *falling);
            }
            Gesture::Elastic { clip, at, slide } => {
                let to = *at + (f64::from(pos.x - self.press.x) / ctx.scale.ppf).round() as i64;
                return elastic_preview(*clip, *at, to, *slide);
            }
            _ => {}
        }
        let under = match hit_rows(ctx.project, sheet_id, ctx.rows, &ctx.scale, pos).1 {
            Hit::Clip(id) | Hit::Slip(id) | Hit::Edge(id, _) => Some(id),
            _ => None,
        };
        match (&self.hover, &under) {
            (Some((h, _)), Some(u)) if h == u => {}
            (_, Some(u)) => self.hover = Some((*u, now)),
            (_, None) => self.hover = None,
        }
        let hovered = |id: ClipId| {
            self.hover
                .as_ref()
                .filter(|(h, _)| *h == id)
                .map_or(Duration::ZERO, |(_, since)| now.duration_since(*since))
        };
        match &self.gesture {
            Gesture::Scrub { drag_content, from } => {
                let end = ctx.project.end(sheet_id);
                let frame = if *drag_content {
                    (from + f64::from(self.press.x - pos.x) / ctx.scale.ppf).round() as i64
                } else {
                    ctx.scale.under(pos.x)
                };
                let (frame, snapped) = ctx.snapped(sheet_id, frame.clamp(0, end));
                Preview {
                    seek: Some(frame.clamp(0, end)),
                    snapped,
                    ..Preview::default()
                }
            }
            Gesture::Move {
                clips,
                from,
                start,
                len,
                ..
            } if self.keys.shift && ctx.edit_page => {
                track_preview(sheet_id, ctx, pos, clips, *from, (*start, *len))
            }
            Gesture::Move {
                clips,
                from,
                grab,
                start,
                len,
                least,
            } => move_preview(
                sheet_id,
                ctx,
                pos,
                clips,
                *from,
                *grab,
                (*start, *len, *least),
                &under,
                &hovered,
            ),
            Gesture::Media {
                media,
                range,
                video_only,
                audio_only,
                audio_stream,
                rest,
                ..
            } => {
                let all: Vec<(MediaId, (i64, i64))> = std::iter::once((*media, *range))
                    .chain(rest.iter().copied())
                    .collect();
                media_preview(
                    sheet_id,
                    ctx,
                    (pos, self.keys),
                    &all,
                    (*video_only, *audio_only),
                    *audio_stream,
                    &under,
                    &hovered,
                )
            }
            Gesture::Compound {
                compound,
                len,
                nested,
                ..
            } => compound_preview(
                sheet_id,
                ctx,
                (pos, self.keys),
                (*compound, *nested),
                *len,
                &under,
                &hovered,
            ),
            Gesture::Bin { .. }
            | Gesture::Volume { .. }
            | Gesture::Key { .. }
            | Gesture::NewKey { .. }
            | Gesture::KeyHandle { .. }
            | Gesture::FadeLength { .. }
            | Gesture::FadeCurve { .. }
            | Gesture::Elastic { .. } => Preview::default(),

            Gesture::Subtitles { media, cues } => {
                subtitles_preview(sheet_id, ctx, pos, *media, cues)
            }
            Gesture::Title { template, len } => block_preview(
                sheet_id,
                ctx,
                pos,
                *len,
                Block::Title(Box::new(template.titles_add())),
            ),
            Gesture::Generator {
                kind,
                settings,
                len,
                ..
            } => block_preview(sheet_id, ctx, pos, *len, Block::Generator(*kind, settings)),
            Gesture::Adjustment { len } => {
                block_preview(sheet_id, ctx, pos, *len, Block::Adjustment)
            }
            Gesture::Transition { kind, .. } => transition_preview(sheet_id, ctx, pos, kind),
            Gesture::AudioTransition { kind, .. } => {
                audio_transition_preview(sheet_id, ctx, pos, *kind)
            }
            Gesture::Effect { kind, .. } => effect_preview(sheet_id, ctx, pos, *kind),
            Gesture::AudioPlugin { format, id, .. } => {
                audio_plugin_preview(sheet_id, ctx, pos, *format, id)
            }
            Gesture::Look { name } => look_preview(sheet_id, ctx, pos, name),
            Gesture::Trim {
                clip,
                edge,
                from,
                ripple,
            } => {
                let (clip, edge, from, ripple) = (*clip, *edge, *from, *ripple);
                self.trim_preview(sheet_id, ctx, pos, now, clip, edge, from, ripple)
            }
            Gesture::RateStretch {
                clip,
                edge,
                from,
                ripple,
            } => {
                let (clip, target) = (*clip, (*edge, *from, *ripple));
                self.rate_stretch_preview(sheet_id, ctx, pos, now, clip, target)
            }
            Gesture::RangeSelect { anchor, additive } => range_select_preview(
                sheet_id,
                ctx,
                pos,
                *anchor,
                *additive,
                &self.selected_ranges,
            ),
            Gesture::Roll { outgoing, from } => roll_preview(
                sheet_id,
                ctx,
                *from + moved(ctx, self.press, pos),
                *outgoing,
                *from,
            ),
            Gesture::Edits {
                edits, lead, each, ..
            } => {
                let target = lead.at + moved(ctx, self.press, pos);
                edits_preview(sheet_id, ctx, target, (edits, *lead), *each)
            }
            Gesture::Slip { clips } => slip_preview(sheet_id, ctx, pos, self.press, clips),
            Gesture::Slide { clip, clips, room } => {
                slide_preview(sheet_id, ctx, pos, self.press, *clip, clips, *room)
            }
            Gesture::GapTrim { track, gap, edge } => {
                let from = if *edge == Edge::Head { gap.0 } else { gap.1 };
                gap_preview(
                    sheet_id,
                    ctx,
                    from + moved(ctx, self.press, pos),
                    *track,
                    *gap,
                    *edge,
                )
            }
            Gesture::Fade {
                track,
                at,
                end,
                before,
                after,
                sound,
            } => {
                let d = moved(ctx, self.press, pos);
                let grow = if *end { d } else { -d };
                let room = bridge::ask()
                    .dissolve_room(ctx.project, sheet_id, *track, *at)
                    .unwrap_or((*before, *after));
                let (b, a) =
                    crate::panels::timeline::trim_strips::grown(*before, *after, grow, room);
                let edge = if *end { a - after } else { before - b };
                let track_obj = ctx.project.tracks(sheet_id).by_id(*track);
                let is_audio = track_obj.is_some_and(|t| t.kind == TrackKind::Audio);
                let existing =
                    track_obj.and_then(|t| super::geometry::track_transition(ctx.project, t, *at));
                Preview {
                    request: ((b, a) != (*before, *after))
                        .then(|| {
                            track_obj?;
                            let params = if is_audio {
                                let kind =
                                    existing.map(super::fades::audio_kind).unwrap_or_default();
                                super::fades::resized_audio(*track, *at, (b, a), kind)
                            } else {
                                let kind = existing.map(super::fades::kind).unwrap_or_default();
                                super::fades::resized(*track, *at, (b, a), *sound, &kind)
                            };
                            Some(Request::Edit(EditCommand::EditDissolve(params)))
                        })
                        .flatten(),
                    delta: Some((edge, Some(b + a))),
                    ghost: Some((at - b, at + a)),
                    row: Some((*track).into()),
                    ..Preview::default()
                }
            }
            Gesture::AudioRoll { clip, edge, from } => audio_roll_preview(
                sheet_id,
                ctx,
                *from + moved(ctx, self.press, pos),
                *clip,
                *edge,
                *from,
            ),
            Gesture::Marquee {
                edits: false,
                additive,
            } => marquee_preview(sheet_id, ctx, self.press, pos, *additive),
            Gesture::Marquee { edits: true, .. } => edits_marquee(sheet_id, ctx, self.press, pos),
            Gesture::CueMove {
                cues,
                from,
                grab,
                start,
                len,
            } => cue_move_preview(sheet_id, ctx, pos, cues, *from, *grab, (*start, *len)),
            Gesture::CueTrim { cue, edge, from } => cue_trim_preview(
                sheet_id,
                ctx,
                *from + moved(ctx, self.press, pos),
                *cue,
                *edge,
            ),
            Gesture::Marker { id, from } => {
                let (to, snapped) = ctx.snapped(sheet_id, ctx.scale.boundary(pos.x).max(0));
                Preview {
                    request: (to != *from).then_some(Request::Timeline(
                        TimelineCommand::MarkersMove {
                            marker: *id,
                            to: TimeSpec::Frames(to),
                        },
                    )),
                    snapped,
                    delta: Some((to - from, None)),
                    marker: Some((*id, to)),
                    ..Preview::default()
                }
            }
            Gesture::PreviewMark { media, implied } => {
                let (f, snapped) = ctx.snapped(sheet_id, ctx.scale.boundary(pos.x).max(0));
                let Some(m) = ctx.project.media(*media) else {
                    return Preview::default();
                };
                let Some(set) = retimed(ctx.project, sheet_id, m, &m.marks, implied.at(f)) else {
                    return Preview::default();
                };
                let mut marks = m.marks.clone();
                let mut req = MediaMarksSet {
                    media: Some(*media),
                    ..MediaMarksSet::default()
                };
                let old = match set.is_in() {
                    true => {
                        req.mark_in = Some(TimeSpec::Frames(set.frame()));
                        marks.mark_in.replace(set.frame())
                    }
                    false => {
                        req.out = Some(TimeSpec::Frames(set.frame()));
                        marks.mark_out.replace(set.frame())
                    }
                };
                Preview {
                    request: (old != Some(set.frame()))
                        .then_some(Request::Media(MediaCommand::MediaMarksSet(req))),
                    snapped,
                    source_marks: Some((*media, marks)),
                    ..Preview::default()
                }
            }
            Gesture::Mark { is_in, from, part } => {
                let (f, snapped) = ctx.snapped(sheet_id, ctx.scale.boundary(pos.x).max(0));
                let marks = ctx.project.marks(sheet_id);
                let pair = marks.of(part.unwrap_or(MarkPart::Video));
                let f = if *is_in {
                    pair.mark_out.map_or(f, |o| f.min(o - 1))
                } else {
                    pair.mark_in.map_or(f.max(1), |i| f.max(i + 1))
                };
                let moved = match is_in {
                    true => marks.with(*part, Some(Some(f)), None),
                    false => marks.with(*part, None, Some(Some(f))),
                };
                let (mark_in, out) = if *is_in {
                    (Some(TimeSpec::Frames(f)), None)
                } else {
                    (None, Some(TimeSpec::Frames(f)))
                };
                Preview {
                    request: (f != *from).then_some(Request::Timeline(TimelineCommand::MarksSet {
                        part: *part,
                        mark_in,
                        out,
                        duration: None,
                    })),
                    snapped,
                    marks: Some(moved),
                    ..Preview::default()
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn trim_preview(
        &mut self,
        sheet_id: &SheetId,
        ctx: &Ctx,
        pos: Pos2,
        now: Instant,
        id: ClipId,
        edge: Edge,
        from: i64,
        how: Ripple,
    ) -> Preview {
        let (Some(c), Some(t)) = (ctx.clip(sheet_id, id), ctx.track_of(sheet_id, id)) else {
            return Preview::default();
        };
        let how = effective_ripple(ctx.project, how, self.ripple_flipped);
        let ripple = how.rippling(ctx.project, sheet_id, id);
        let row = Some(PreviewRow::Track(DropTarget::Track(t.id)));
        let (target, snapped) = ctx.snapped(sheet_id, from + moved(ctx, self.press, pos));
        let (lo, hi) = filmstrip::trim_reach(ctx.project, sheet_id, &[id], edge, ctx.alone, ripple);
        let mut delta = (target - from).clamp(lo, hi);
        let mut blocked = false;
        if !ripple && ctx.safe_edit {
            let i = t.index_of(c.id).unwrap_or(0);
            let limit = match edge {
                Edge::Tail => t
                    .clips
                    .get(i + 1)
                    .map(|n| n.start - c.end())
                    .filter(|&room| delta > room),
                Edge::Head => i
                    .checked_sub(1)
                    .map(|p| t.clips.at(p).end() - c.start)
                    .filter(|&room| delta < room),
            };
            match limit {
                Some(room) => {
                    let since = *self.blocked_since.get_or_insert(now);
                    if now.duration_since(since) < SAFE_EDIT_HOLD {
                        delta = room;
                        blocked = true;
                    }
                }
                None => self.blocked_since = None,
            }
        }
        let duration = match edge {
            Edge::Head => c.duration - delta,
            Edge::Tail => c.duration + delta,
        };
        let ghost = match (edge, ripple) {
            (Edge::Head, true) => (c.start, c.start + duration),
            (Edge::Head, false) => (c.start + delta, c.end()),
            (Edge::Tail, _) => (c.start, c.start + duration),
        };
        let mut trim = EditTrim {
            by: Some(TimeSpec::Frames(delta)),
            ..EditTrim::new(ClipRef::Id(id), edge)
        };
        match how {
            Ripple::Setting if ctx.project.settings.ripple_on && !ripple => {
                trim.ripple = Some(false);
            }
            _ => how.apply(&mut trim),
        }
        Preview {
            request: (delta != 0).then_some(Request::Edit(EditCommand::EditTrim(trim))),
            ghost: Some(ghost),
            snapped,
            delta: Some((delta, Some(duration))),
            blocked,
            row,
            ..Preview::default()
        }
    }

    fn rate_stretch_preview(
        &mut self,
        sheet_id: &SheetId,
        ctx: &Ctx,
        pos: Pos2,
        now: Instant,
        id: ClipId,
        (edge, from, how): (Edge, i64, Ripple),
    ) -> Preview {
        let (Some(c), Some(t)) = (ctx.clip(sheet_id, id), ctx.track_of(sheet_id, id)) else {
            return Preview::default();
        };
        let how = effective_ripple(ctx.project, how, self.ripple_flipped);
        let ripple = how.rippling(ctx.project, sheet_id, id);
        let stretch =
            lookup::speed::Stretch::of(ctx.project, sheet_id, id, edge, (ctx.alone, ripple)).ok();
        let Some(stretch) = stretch.filter(|_| paced(ctx.project, &c)) else {
            return Preview::default();
        };
        let (raw, snapped) = ctx.snapped(sheet_id, from + moved(ctx, self.press, pos));
        let mut raw_target = match edge {
            Edge::Head if !ripple => raw.max(0),
            _ => raw,
        };
        let mut blocked = false;
        if !ripple && ctx.safe_edit {
            let i = t.index_of(c.id).unwrap_or(0);
            let limit = match edge {
                Edge::Tail => t
                    .clips
                    .get(i + 1)
                    .map(|n| n.start)
                    .filter(|&room| raw_target > room),
                Edge::Head => i
                    .checked_sub(1)
                    .map(|p| t.clips.at(p).end())
                    .filter(|&room| raw_target < room),
            };
            match limit {
                Some(room) => {
                    let since = *self.blocked_since.get_or_insert(now);
                    if now.duration_since(since) < SAFE_EDIT_HOLD {
                        raw_target = room;
                        blocked = true;
                    }
                }
                None => self.blocked_since = None,
            }
        }
        let lead = &stretch.lead;
        let (least, most) = rate_stretch_bounds(lead);
        let most = match edge {
            Edge::Head if !ripple => most.min(lead.end()).max(1),
            _ => most,
        };
        let length = stretch.length(raw_target).clamp(least.min(most), most);
        let (start, end) = (
            stretch.place(c.start, length),
            stretch.place(c.end(), length),
        );
        let (target, duration) = match edge {
            Edge::Head => (start, end - start),
            Edge::Tail => (end, end - start),
        };
        let ghost = match (edge, ripple) {
            (Edge::Head, true) => (c.start, c.start + duration),
            _ => (start, end),
        };
        let cur_pct = lead.constant_speed().unwrap_or(1.0).abs() * 100.0;
        let pct = cur_pct * (lead.duration as f64 / length as f64);
        let mut stretch_cmd = EditRateStretch::new(ClipRef::Id(id), edge, TimeSpec::Frames(target));
        match how {
            Ripple::Setting if ctx.project.settings.ripple_on && !ripple => {
                stretch_cmd.ripple = Some(false);
            }
            Ripple::Setting => {}
            Ripple::Off => stretch_cmd.ripple = Some(false),
            Ripple::Across => stretch_cmd.across = true,
        }
        Preview {
            request: (length != lead.duration)
                .then_some(Request::Edit(EditCommand::EditRateStretch(stretch_cmd))),
            ghost: Some(ghost),
            snapped,
            blocked,
            delta: Some((target - from, Some(duration))),
            row: Some(t.id.into()),
            note: Some(format!("{pct:.0}%")),
            ..Preview::default()
        }
    }

    pub(super) fn finish(
        &mut self,
        sheet_id: &SheetId,
        pos: Pos2,
        now: Instant,
        ctx: &Ctx,
    ) -> Option<Request> {
        self.update(sheet_id, pos, now, ctx).request
    }
}

use vidcut_project::lookup::speed::rate_stretch_bounds;

pub(super) fn effective_ripple(p: &Project, how: Ripple, flipped: bool) -> Ripple {
    if !flipped {
        return how;
    }
    match how {
        Ripple::Off => Ripple::Across,
        Ripple::Across => Ripple::Off,
        Ripple::Setting => {
            if p.settings.ripple_on {
                Ripple::Off
            } else {
                Ripple::Across
            }
        }
    }
}

fn range_select_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    pos: Pos2,
    anchor: i64,
    additive: bool,
    existing: &[vidcut_commands::FrameRange],
) -> Preview {
    let (to, snapped) = ctx.snapped(sheet_id, ctx.scale.boundary(pos.x).max(0));
    let (start, end) = if anchor <= to {
        (anchor, to)
    } else {
        (to, anchor)
    };
    let mut ranges = if additive {
        existing.to_vec()
    } else {
        Vec::new()
    };
    if start < end {
        ranges.push(vidcut_commands::FrameRange { start, end });
    }
    let merged = vidcut_commands::FrameRange::coalesce(ranges);
    let specs: Vec<RangeSpec> = merged
        .iter()
        .map(|r| RangeSpec {
            start: TimeSpec::Frames(r.start),
            end: RangeEnd::At(TimeSpec::Frames(r.end)),
        })
        .collect();
    Preview {
        request: (start < end).then_some(Request::Timeline(TimelineCommand::SelectionSet(
            SelectionSet {
                ranges: Some(specs),
                ..SelectionSet::default()
            },
        ))),
        range: (start < end).then_some((start, end)),
        snapped,
        ..Preview::default()
    }
}

fn drop_track_ref(dest: DropTarget, p: &Project, sheet_id: &SheetId) -> Option<TrackRef> {
    match dest {
        DropTarget::Track(id) => p.tracks(sheet_id).by_id(id).map(|t| TrackRef::Id(t.id)),
        DropTarget::New(kind) => {
            TrackSlot::new(kind, p.tracks_of(sheet_id, kind).len() + 1).map(TrackRef::Slot)
        }
    }
}

fn subtitle_drop_ref(
    dest: SubtitleDropTarget,
    p: &Project,
    sheet_id: &SheetId,
) -> Option<SubtitleTrackRef> {
    match dest {
        SubtitleDropTarget::Track(id) => p
            .subtitle_by_id(sheet_id, id)
            .map(|t| SubtitleTrackRef::Id(t.id)),
        SubtitleDropTarget::New => {
            SubtitleSlot::new(p.subtitles(sheet_id).len() + 1).map(SubtitleTrackRef::Slot)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn move_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    pos: Pos2,
    clips: &[ClipId],
    from: TrackId,
    grab: f64,
    (start, len, least): (i64, i64, LeastStart),
    under: &Option<ClipId>,
    hovered: &dyn Fn(ClipId) -> Duration,
) -> Preview {
    let Some(dest) = ctx.rows.target(pos.y).filter(|_| ctx.rows.reaches(pos)) else {
        return Preview::default();
    };
    if let &[clip] = clips
        && (dest == DropTarget::Track(from) || ctx.clip(sheet_id, clip).is_none())
        && (dest
            .track()
            .is_some_and(|id| in_drop_row(ctx.project, sheet_id, ctx.rows, id, pos.y))
            || raises(sheet_id, ctx, clip))
    {
        return raise_preview(sheet_id, ctx, pos, clip, (from, dest), grab, (start, len));
    }
    let one_track = clips
        .iter()
        .all(|&c| ctx.track_of(sheet_id, c).is_some_and(|t| t.id == from));
    let dest = if one_track {
        dest
    } else {
        DropTarget::Track(from)
    };
    if dest.kind(ctx.project, sheet_id) == Some(TrackKind::Audio)
        && clips
            .iter()
            .any(|&c| ctx.clip(sheet_id, c).is_some_and(|c| c.video))
    {
        return Preview::default();
    }
    let same_track = dest == DropTarget::Track(from);
    let least = if same_track {
        least.along
    } else {
        least.across
    };
    let delta = (ctx.scale.frame(pos.x) - grab).round() as i64;
    let raw = (start + delta).max(least);
    let (ghost, snapped) = match ctx.snap {
        Some(s) => s.snap_block(ctx.project, sheet_id, raw, len, &ctx.scale, SNAP_PX),
        None => (raw, None),
    };
    let ghost = ghost.max(least);
    let row = Some(dest.into());
    let elsewhere = if same_track {
        None
    } else {
        let Some(track) = drop_track_ref(dest, ctx.project, sheet_id) else {
            return Preview::default();
        };
        Some(track)
    };
    let clip_refs = OneOrMany::Many(clips.iter().copied().map(ClipRef::Id).collect());
    let Some(t) = ctx.v1(sheet_id) else {
        return Preview::default();
    };
    let from_main = from == t.id;
    if dest == DropTarget::Track(t.id) && !ctx.edit_page {
        let own = |f: i64| from_main && (f == start || f == start + len);
        let end = t.end();
        if let Some(e) = edit_near(t, &ctx.scale, pos.x, DROP_EDIT_PX).filter(|&e| !own(e)) {
            return Preview {
                request: Some(Request::Edit(EditCommand::EditMove(EditMove {
                    track: elsewhere,
                    ..EditMove::new(clip_refs, TimeSpec::Frames(e))
                }))),
                target: Target::Insert(e),
                ghost: Some((e, e + len)),
                row,
                ..Preview::default()
            };
        }
        let on_main = under
            .filter(|u| !clips.contains(u))
            .filter(|&u| ctx.track_of(sheet_id, u).is_some_and(|x| x.id == t.id));
        if let Some(id) = on_main {
            if from_main && clips.len() == 1 && hovered(id) < HOVER {
                let target = ctx
                    .clip(sheet_id, id)
                    .map_or((ghost, ghost + len), |c| (c.start, c.end()));
                return Preview {
                    request: Some(Request::Edit(EditCommand::EditReplace {
                        clip: ClipRef::Id(clips[0]),
                        onto: ClipRef::Id(id),
                    })),
                    target: Target::Replace(id),
                    ghost: Some((target.0, target.0 + len)),
                    row,
                    ..Preview::default()
                };
            }
            return overwrite_move(clip_refs, ghost, len, snapped, dest, &elsewhere, false);
        }
        if from_main && ghost == start {
            return Preview {
                ghost: Some((start, start + len)),
                snapped,
                row,
                ..Preview::default()
            };
        }
        if pos.x > ctx.scale.xf(end) + DROP_EDIT_PX && ctx.project.settings.ripple_on {
            if from_main && start + len >= end {
                return Preview {
                    ghost: Some((start, start + len)),
                    row,
                    ..Preview::default()
                };
            }
            return Preview {
                request: Some(Request::Edit(EditCommand::EditMove(EditMove {
                    track: elsewhere,
                    ..EditMove::new(clip_refs, TimeSpec::Frames(end))
                }))),
                target: Target::Append,
                ghost: Some((end, end + len)),
                row,
                ..Preview::default()
            };
        }
        return overwrite_move(clip_refs, ghost, len, snapped, dest, &elsewhere, false);
    }
    if elsewhere.is_none() && ghost == start {
        return Preview {
            ghost: Some((start, start + len)),
            snapped,
            row,
            ..Preview::default()
        };
    }
    overwrite_move(
        clip_refs,
        ghost,
        len,
        snapped,
        dest,
        &elsewhere,
        ctx.edit_page,
    )
}

fn track_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    pos: Pos2,
    clips: &[ClipId],
    from: TrackId,
    (start, len): (i64, i64),
) -> Preview {
    let (p, end) = (ctx.project, start + len);
    let dest = ctx.rows.target(pos.y).filter(|_| ctx.rows.reaches(pos));
    let from = p.tracks(sheet_id).by_id(from);
    let Some((dest, from)) = dest.zip(from) else {
        return Preview::default();
    };
    let to = match dest {
        DropTarget::Track(id) => p.tracks(sheet_id).by_id(id).map(|t| t.number()),
        DropTarget::New(kind) => Some(p.tracks_of(sheet_id, kind).len() + 1),
    };
    let Some(to) = to.filter(|_| dest.kind(p, sheet_id) == Some(from.kind)) else {
        return Preview::default();
    };
    let by = to as i32 - from.number() as i32;
    let Ok(changes) = lookup::tracks::track_changes(p, sheet_id, clips, by, ctx.alone) else {
        return Preview::default();
    };
    let grabbed = (changes.iter()).find(|c| {
        ctx.track_of(sheet_id, c.clip)
            .is_some_and(|t| t.id == from.id)
    });
    let row = match grabbed {
        Some(c) => match p.tracks_of(sheet_id, c.kind).get(c.number - 1) {
            Some(&ti) => DropTarget::Track(p.tracks(sheet_id).at(ti).id),
            None => DropTarget::New(c.kind),
        },
        None => DropTarget::Track(from.id),
    };
    let still = Preview {
        ghost: Some((start, end)),
        row: Some(row.into()),
        ..Preview::default()
    };
    if changes.is_empty() {
        return still;
    }
    Preview {
        request: Some(Request::Edit(EditCommand::EditChangeTrack {
            clips: OneOrMany::Many(clips.iter().copied().map(ClipRef::Id).collect()),
            by,
            alone: false,
        })),
        target: Target::Overwrite(start, end),
        ..still
    }
}

fn raises(sheet_id: &SheetId, ctx: &Ctx, clip: ClipId) -> bool {
    let Some(c) = ctx.clip(sheet_id, clip) else {
        return ctx.project.any_clip(sheet_id, clip).is_some();
    };
    let Some(t) = ctx.track_of(sheet_id, clip) else {
        return false;
    };
    let lone = c.link.is_none() || ctx.alone;
    let covered = !ctx.rows.layers && vidcut_project::layers::covered(t, c);
    t.kind == vidcut_project::model::TrackKind::Audio && ((ctx.rows.layered && lone) || covered)
}

fn raise_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    pos: Pos2,
    clip: ClipId,
    (from, dest): (TrackId, DropTarget),
    grab: f64,
    (start, len): (i64, i64),
) -> Preview {
    let keep_row = ctx.rows.layers
        && !dest
            .track()
            .is_some_and(|id| in_drop_row(ctx.project, sheet_id, ctx.rows, id, pos.y));
    if dest != DropTarget::Track(from) {
        return Preview::default();
    }
    let delta = (ctx.scale.frame(pos.x) - grab).round() as i64;
    let raw = (start + delta).max(0);
    let (at, snapped) = match ctx.snap {
        Some(s) => s.snap_block(ctx.project, sheet_id, raw, len, &ctx.scale, SNAP_PX),
        None => (raw, None),
    };
    let at = at.max(0);
    Preview {
        request: Some(Request::Edit(EditCommand::EditRaise {
            clip: ClipRef::Id(clip),
            at: Some(TimeSpec::Frames(at)),
            keep_row,
        })),
        target: Target::Overwrite(at, at + len),
        ghost: Some((at, at + len)),
        snapped,
        row: Some(dest.into()),
        ..Preview::default()
    }
}

fn overwrite_move(
    clips: OneOrMany<ClipRef>,
    ghost: i64,
    len: i64,
    snapped: Option<i64>,
    dest: DropTarget,
    track: &Option<TrackRef>,
    gap: bool,
) -> Preview {
    Preview {
        request: Some(Request::Edit(EditCommand::EditMove(EditMove {
            mode: MoveMode::Overwrite,
            track: track.clone(),
            gap,
            ..EditMove::new(clips, TimeSpec::Frames(ghost))
        }))),
        target: Target::Overwrite(ghost, ghost + len),
        ghost: Some((ghost, ghost + len)),
        snapped,
        row: Some(dest.into()),
        ..Preview::default()
    }
}

fn subtitles_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    pos: Pos2,
    media: MediaId,
    cues: &[(i64, i64)],
) -> Preview {
    let Some(dest) = ctx
        .rows
        .subtitle_target(ctx.project, sheet_id, pos.y)
        .filter(|_| ctx.rows.reaches(pos))
    else {
        return Preview::default();
    };
    let Some(track) = subtitle_drop_ref(dest, ctx.project, sheet_id) else {
        return Preview::default();
    };
    let len = cues.iter().map(|c| c.1).max().unwrap_or(1).max(1);
    let raw = ctx.scale.boundary(pos.x).max(0);
    let (at, snapped) = match ctx.snap {
        Some(s) => s.snap_block(ctx.project, sheet_id, raw, len, &ctx.scale, SNAP_PX),
        None => (raw, None),
    };
    let at = at.max(0);
    Preview {
        request: Some(Request::Subtitles(SubtitlesCommand::SubtitlesImport(
            SubtitlesImport {
                media: Some(media),
                track: Some(track),
                at: Some(TimeSpec::Frames(at)),
                ..SubtitlesImport::default()
            },
        ))),
        ghost: Some((at, at + len)),
        cues: cues.iter().map(|&(a, b)| (at + a, at + b)).collect(),
        snapped,
        row: Some(dest.into()),
        ..Preview::default()
    }
}

enum Block<'a> {
    Title(Box<TitlesAdd>),
    Generator(GeneratorKind, &'a GeneratorSettings),
    Adjustment,
}

fn block_preview(sheet_id: &SheetId, ctx: &Ctx, pos: Pos2, len: i64, block: Block<'_>) -> Preview {
    let Some(dest) = ctx
        .rows
        .target(pos.y)
        .filter(|_| ctx.rows.reaches(pos))
        .filter(|d| d.kind(ctx.project, sheet_id) == Some(TrackKind::Video))
    else {
        return Preview::default();
    };
    let raw = ctx.scale.boundary(pos.x).max(0);
    let (at, snapped) = match ctx.snap {
        Some(s) => s.snap_block(ctx.project, sheet_id, raw, len, &ctx.scale, SNAP_PX),
        None => (raw, None),
    };
    let at = at.max(0);
    let track = match dest {
        DropTarget::Track(id) if ctx.project.tracks(sheet_id).by_id(id).is_some() => {
            Some(TrackRef::Id(id))
        }
        _ => None,
    };
    let duration = Some(TimeSpec::Frames(len));
    let at_spec = Some(TimeSpec::Frames(at));
    let req = match block {
        Block::Title(mut add) => {
            add.at = at_spec;
            add.duration = duration;
            add.gap = ctx.edit_page;
            add.track = track;
            Request::Picture(PictureCommand::TitlesAdd(*add))
        }
        Block::Generator(kind, settings) => {
            Request::Picture(PictureCommand::GeneratorsAdd(GeneratorsAdd {
                settings: settings.clone(),
                at: at_spec,
                duration,
                track,
                gap: ctx.edit_page,
                ..GeneratorsAdd::new(kind)
            }))
        }
        Block::Adjustment => Request::Edit(EditCommand::AdjustmentAdd {
            at: at_spec,
            duration,
            track,
            gap: ctx.edit_page,
        }),
    };
    Preview {
        request: Some(req),
        target: Target::Overwrite(at, at + len),
        ghost: Some((at, at + len)),
        snapped,
        row: Some(dest.into()),
        ..Preview::default()
    }
}

fn transition_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    pos: Pos2,
    kind: &PictureTransition,
) -> Preview {
    let Some(track) = ctx
        .rows
        .at(pos.y)
        .filter(|_| ctx.rows.area.contains(pos))
        .and_then(|r| r.track.track())
        .and_then(|id| ctx.project.tracks(sheet_id).by_id(id))
        .filter(|t| t.kind == TrackKind::Video)
    else {
        return Preview::default();
    };
    let track_ref = Some(TrackRef::Id(track.id));
    if let Some(at) = transition_over(ctx.project, track, &ctx.scale, pos.x) {
        return Preview {
            request: Some(Request::Edit(EditCommand::EditTransition(EditTransition {
                at: Some(TimeSpec::Frames(at)),
                track: track_ref,
                transition: Some(kind.clone()),
                ..EditTransition::default()
            }))),
            ghost: transition_span(ctx.project, track, at),
            row: Some(track.id.into()),
            ..Preview::default()
        };
    }
    let Some(at) = clip_edge_near(track, &ctx.scale, pos.x, TRANSITION_EDGE_PX) else {
        return Preview::default();
    };
    let dx = pos.x - ctx.scale.xf(at);
    let align = if dx.abs() <= TRANSITION_CENTER_PX {
        model::Align::Center
    } else if dx < 0.0 {
        model::Align::End
    } else {
        model::Align::Start
    };
    let length = lookup::transition::default_length(ctx.project, kind);
    let shape = lookup::transition::Shape::Length(length, align);
    let Some((before, after)) =
        bridge::ask().dissolve_sides(ctx.project, sheet_id, track.id, at, shape)
    else {
        return Preview::default();
    };
    Preview {
        request: Some(Request::Edit(EditCommand::EditDissolve(EditDissolve {
            at: Some(TimeSpec::Frames(at)),
            track: track_ref,
            align,
            transition: kind.clone(),
            sound: false,
            ..EditDissolve::default()
        }))),
        ghost: Some((at - before, at + after)),
        row: Some(track.id.into()),
        ..Preview::default()
    }
}

fn audio_transition_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    pos: Pos2,
    kind: AudioTransition,
) -> Preview {
    let Some(track) = ctx
        .rows
        .at(pos.y)
        .filter(|_| ctx.rows.area.contains(pos))
        .and_then(|r| r.track.track())
        .and_then(|id| ctx.project.tracks(sheet_id).by_id(id))
        .filter(|t| t.kind == TrackKind::Audio && !t.locked)
    else {
        return Preview::default();
    };
    let track_ref = Some(TrackRef::Id(track.id));
    if let Some(at) = transition_over(ctx.project, track, &ctx.scale, pos.x) {
        return Preview {
            request: Some(Request::Edit(EditCommand::EditTransition(EditTransition {
                at: Some(TimeSpec::Frames(at)),
                track: track_ref,
                audio_transition: Some(kind),
                ..EditTransition::default()
            }))),
            ghost: transition_span(ctx.project, track, at),
            row: Some(track.id.into()),
            ..Preview::default()
        };
    }
    let Some(at) = clip_edge_near(track, &ctx.scale, pos.x, TRANSITION_EDGE_PX) else {
        return Preview::default();
    };
    let dx = pos.x - ctx.scale.xf(at);
    let align = if dx.abs() <= TRANSITION_CENTER_PX {
        model::Align::Center
    } else if dx < 0.0 {
        model::Align::End
    } else {
        model::Align::Start
    };
    let length = lookup::transition::default_audio_length(ctx.project);
    let shape = lookup::transition::Shape::Length(length, align);
    let Some((before, after)) =
        bridge::ask().dissolve_sides(ctx.project, sheet_id, track.id, at, shape)
    else {
        return Preview::default();
    };
    Preview {
        request: Some(Request::Edit(EditCommand::EditDissolve(EditDissolve {
            at: Some(TimeSpec::Frames(at)),
            track: track_ref,
            align,
            picture: false,
            sound: true,
            audio_transition: Some(kind),
            ..EditDissolve::default()
        }))),
        ghost: Some((at - before, at + after)),
        row: Some(track.id.into()),
        ..Preview::default()
    }
}

fn effect_preview(sheet_id: &SheetId, ctx: &Ctx, pos: Pos2, kind: EffectType) -> Preview {
    let Some(track) = ctx
        .rows
        .at(pos.y)
        .filter(|_| ctx.rows.area.contains(pos))
        .and_then(|r| r.track.track())
        .and_then(|id| ctx.project.tracks(sheet_id).by_id(id))
        .filter(|t| t.kind == TrackKind::Video && !t.locked)
    else {
        return Preview::default();
    };
    let Some(c) = track
        .clip_at(ctx.scale.under(pos.x))
        .map(|i| track.clips.at(i))
        .filter(|c| lookup::picture::takes_effects(c))
    else {
        return Preview::default();
    };
    Preview {
        request: Some(Request::Picture(PictureCommand::EffectsAdd {
            clips: OneOrMany::One(ClipRef::Id(c.id)),
            kind,
        })),
        ghost: Some((c.start, c.end())),
        row: Some(track.id.into()),
        ..Preview::default()
    }
}

fn audio_plugin_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    pos: Pos2,
    format: vidcut_project::model::PluginFormat,
    id: &str,
) -> Preview {
    let Some(track) = ctx
        .rows
        .at(pos.y)
        .filter(|_| ctx.rows.area.contains(pos))
        .and_then(|r| r.track.track())
        .and_then(|id| ctx.project.tracks(sheet_id).by_id(id))
        .filter(|t| t.kind == TrackKind::Audio && !t.locked)
    else {
        return Preview::default();
    };
    let Some(c) = track
        .clip_at(ctx.scale.under(pos.x))
        .map(|i| track.clips.at(i))
        .filter(|c| c.audio.is_some())
    else {
        return Preview::default();
    };
    Preview {
        request: Some(Request::Picture(PictureCommand::PluginsAdd(
            vidcut_commands::PluginsAdd {
                format: Some(format),
                ..vidcut_commands::PluginsAdd::new(OneOrMany::One(ClipRef::Id(c.id)), id)
            },
        ))),
        ghost: Some((c.start, c.end())),
        row: Some(track.id.into()),
        ..Preview::default()
    }
}

fn look_preview(sheet_id: &SheetId, ctx: &Ctx, pos: Pos2, name: &str) -> Preview {
    let Some(sub_id) = ctx
        .rows
        .at(pos.y)
        .filter(|_| (ctx.rows.area.left() - super::HEADER..ctx.rows.area.left()).contains(&pos.x))
        .and_then(|r| r.track.subtitle())
    else {
        return Preview::default();
    };
    if ctx
        .project
        .subtitle_by_id(sheet_id, sub_id)
        .is_none_or(|s| s.locked)
    {
        return Preview::default();
    }
    Preview {
        request: Some(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
            look: Some(name.to_owned()),
            ..TrackSet::new(AnyTrackRef::from(sub_id))
        }))),
        row: Some(sub_id.into()),
        ..Preview::default()
    }
}

fn kinds(ctx: &Ctx, keys: Modifiers, only: (bool, bool)) -> (bool, bool) {
    match ctx.edit_page {
        true if keys.alt => (true, false),
        true if keys.shift && !keys.command => (false, true),
        _ => only,
    }
}

pub(super) fn media_mismatch_note(
    p: &Project,
    media: &Media,
    audio_stream: Option<u32>,
    video_only: bool,
    audio_only: bool,
) -> Option<String> {
    let mut parts = Vec::new();
    let no_video = audio_only || audio_stream.is_some();
    if !no_video && let Some(v) = &media.info.video {
        let tl_fps = p.fps();
        if !v.still && v.fps != tl_fps {
            parts.push(format!("{} vs {} fps", v.fps.decimal(), tl_fps.decimal()));
        }
        let (tw, th) = (p.width(), p.height());
        let (w, h) = v.display_size();
        if w != tw || h != th {
            parts.push(format!("{w}x{h} vs {tw}x{th}"));
        }
    }
    let stream = (!video_only)
        .then(|| {
            audio_stream
                .and_then(|i| media.info.audio.get(i as usize))
                .or_else(|| media.info.audio.first())
        })
        .flatten();
    if let Some(a) = stream
        && a.sample_rate > 0
        && a.sample_rate != p.settings.sample_rate
    {
        parts.push(format!(
            "{} vs {} kHz",
            crate::controls::text::format_khz(a.sample_rate),
            crate::controls::text::format_khz(p.settings.sample_rate),
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

#[allow(clippy::too_many_arguments)]
fn media_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    (pos, keys): (Pos2, Modifiers),
    all: &[(MediaId, (i64, i64))],
    only: (bool, bool),
    audio_stream: Option<u32>,
    under: &Option<ClipId>,
    hovered: &dyn Fn(ClipId) -> Duration,
) -> Preview {
    let (mut video_only, mut audio_only) = kinds(ctx, keys, only);
    if audio_stream.is_some() {
        video_only = false;
        audio_only = true;
    }
    let has_part = |&&(media, _): &&(MediaId, (i64, i64))| {
        ctx.project.media(media).is_some_and(|m| {
            (!video_only || m.info.video.is_some()) && (!audio_only || !m.info.audio.is_empty())
        })
    };
    let with_part: Vec<_> = all.iter().filter(has_part).copied().collect();
    let all = match with_part.is_empty() {
        true => all,
        false => &with_part,
    };
    let items: Vec<(SourceParams, i64)> = (all.iter())
        .map(|&(media, range)| {
            let split = split_whole(ctx.project, media, range);
            let span = split.map_or(range, |m| {
                lookup::parts::marked(ctx.project, m, video_only, audio_only).0
            });
            let len = match ctx.project.media(media) {
                Some(m) => {
                    let ((a, b), _) = ctx.project.on_timeline(m, span);
                    b - a
                }
                None => range.1 - range.0,
            };
            let source = SourceParams {
                media: Some(media),
                range: split.is_none().then_some(RangeSpec {
                    start: TimeSpec::Frames(range.0),
                    end: RangeEnd::At(TimeSpec::Frames(range.1)),
                }),
                video_only,
                audio_only,
                audio_stream,
                ..SourceParams::default()
            };
            (source, len)
        })
        .collect();
    let has_video = !audio_only
        && (all.iter())
            .any(|&(media, _)| (ctx.project.media(media)).is_some_and(|m| m.info.video.is_some()));
    let mut pv = source_preview(sheet_id, ctx, (pos, keys), items, has_video, under, hovered);
    pv.note = all
        .first()
        .and_then(|&(id, _)| ctx.project.media(id))
        .and_then(|m| media_mismatch_note(ctx.project, m, audio_stream, video_only, audio_only));
    pv
}

fn compound_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    (pos, keys): (Pos2, Modifiers),
    (compound, nested): (TimelineId, bool),
    len: i64,
    under: &Option<ClipId>,
    hovered: &dyn Fn(ClipId) -> Duration,
) -> Preview {
    let (video_only, audio_only) = kinds(ctx, keys, (false, false));
    let has_video = !audio_only
        && ctx
            .project
            .played(compound)
            .is_some_and(|k| k.has_picture() || !k.has_sound());
    let mut source = compound_source(compound, nested);
    source.video_only = video_only;
    source.audio_only = audio_only;
    source_preview(
        sheet_id,
        ctx,
        (pos, keys),
        vec![(source, len)],
        has_video,
        under,
        hovered,
    )
}

fn picture_and_sound(p: &Project, source: &SourceParams) -> bool {
    if source.video_only || source.audio_only {
        return false;
    }
    let timeline = source.compound.as_ref().or(source.timeline.as_ref());
    let tid = match timeline {
        Some(TimelineRef::Id(id)) => Some(*id),
        _ => None,
    };
    match (source.media, tid) {
        (Some(m), _) => p
            .media(m)
            .is_some_and(|m| m.info.video.is_some() && !m.info.audio.is_empty()),
        (None, Some(k)) => p
            .played(k)
            .is_some_and(|k| k.has_picture() && k.has_sound()),
        _ => false,
    }
}

fn page_drop(
    sheet_id: &SheetId,
    ctx: &Ctx,
    (pos, keys): (Pos2, Modifiers),
    items: Vec<(SourceParams, i64)>,
    dest: DropTarget,
) -> Preview {
    let p = ctx.project;
    let is_audio = dest.kind(p, sheet_id) == Some(TrackKind::Audio);
    if is_audio && items.iter().all(|(s, _)| s.video_only) {
        return Preview::default();
    }
    let Some(dest_ref) = drop_track_ref(dest, p, sheet_id) else {
        return Preview::default();
    };
    let len: i64 = items.iter().map(|(_, l)| l).sum();
    let raw = ctx.scale.boundary(pos.x).max(0);
    let (at, snapped) = match ctx.snap {
        Some(s) => s.snap_block(ctx.project, sheet_id, raw, len, &ctx.scale, SNAP_PX),
        None => (raw, None),
    };
    let part = match is_audio {
        true => MarkPart::Audio,
        false => MarkPart::Video,
    };
    let lead = (items.first())
        .filter(|(s, _)| s.range.is_none())
        .and_then(|(s, _)| Some((s, p.media(s.media?)?)))
        .map_or(0, |(s, m)| {
            lookup::parts::lead(p, m, part, s.video_only, s.audio_only)
        });
    let at = at.max(0) - lead;
    let insert = keys.command && keys.shift;
    let layered = !insert
        && ctx.rows.layered
        && dest
            .track()
            .is_some_and(|id| in_drop_row(p, sheet_id, ctx.rows, id, pos.y));
    let number = match dest {
        DropTarget::Track(id) => p.tracks(sheet_id).by_id(id).map_or(1, |t| t.number()),
        DropTarget::New(k) => p.tracks_of(sheet_id, k).len() + 1,
    };
    let on_top = dest == DropTarget::New(TrackKind::Video);
    let paired = TrackSlot::new(TrackKind::Audio, number)
        .is_some_and(|s| p.tracks(sheet_id).by_slot(s).is_some());
    let after = TrackSlot::new(
        TrackKind::Audio,
        p.tracks_of(sheet_id, TrackKind::Audio).len() + 1,
    );
    let mut next = at;
    let mut commands = Vec::with_capacity(items.len());
    for (mut source, l) in items {
        let both = picture_and_sound(p, &source);
        let track = if is_audio && both {
            let Some(slot) = TrackSlot::new(TrackKind::Video, number) else {
                return Preview::default();
            };
            match p.tracks(sheet_id).by_slot(slot) {
                Some(v) => TrackRef::Id(v.id),
                None => TrackRef::Slot(slot),
            }
        } else {
            dest_ref.clone()
        };
        source.track = Some(track);
        if on_top && both && !paired {
            let Some(slot) = after else {
                return Preview::default();
            };
            source
                .source_tracks
                .insert("A1".to_owned(), Some(TrackRef::Slot(slot)));
        }
        let frame = TimeSpec::Frames(next);
        next += l;
        commands.push(Request::Edit(if insert {
            EditCommand::EditInsert(EditInsert {
                source,
                use_marks: false,
                across: true,
                ..EditInsert::new(frame)
            })
        } else {
            EditCommand::EditOverwrite(EditOverwrite {
                source,
                at: Some(frame),
                use_marks: false,
                layered,
            })
        }));
    }
    let target = match insert {
        true => Target::Insert(at),
        false => Target::Overwrite(at, at + len),
    };
    Preview {
        request: one_or_all(commands),
        target,
        ghost: Some((at, at + len)),
        snapped,
        row: Some(dest.into()),
        ..Preview::default()
    }
}

pub(crate) use crate::controls::edit_sel::{compound_source, split_whole};

pub(crate) fn overlay_drag(g: &Gesture) -> Option<crate::controls::edit_source::OverlayDrag> {
    match g {
        Gesture::Media {
            media,
            range,
            rest,
            grab,
            ..
        } => std::iter::once((*media, *range))
            .chain(rest.iter().copied())
            .nth(*grab)
            .map(|(m, r)| crate::controls::edit_source::OverlayDrag::Media(m, r)),
        Gesture::Compound {
            compound, nested, ..
        } => Some(crate::controls::edit_source::OverlayDrag::Compound {
            compound: *compound,
            nested: *nested,
        }),
        _ => None,
    }
}

fn source_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    (pos, keys): (Pos2, Modifiers),
    items: Vec<(SourceParams, i64)>,
    has_video: bool,
    under: &Option<ClipId>,
    hovered: &dyn Fn(ClipId) -> Duration,
) -> Preview {
    let Some(mut dest) = ctx.rows.target(pos.y).filter(|_| ctx.rows.reaches(pos)) else {
        return Preview::default();
    };
    if !has_video && dest.kind(ctx.project, sheet_id) == Some(TrackKind::Video) {
        let audio = ctx.project.tracks_of(sheet_id, TrackKind::Audio);
        dest = audio
            .first()
            .map_or(DropTarget::New(TrackKind::Audio), |&i| {
                DropTarget::Track(ctx.project.tracks(sheet_id).at(i).id)
            });
    }
    if ctx.edit_page {
        return page_drop(sheet_id, ctx, (pos, keys), items, dest);
    }
    let (Some(t), Some((mut source, len))) = (ctx.v1(sheet_id), items.into_iter().next()) else {
        return Preview::default();
    };
    let row = Some(dest.into());
    if dest != DropTarget::Track(t.id) {
        let Some(track) = drop_track_ref(dest, ctx.project, sheet_id) else {
            return Preview::default();
        };
        let raw = ctx.scale.boundary(pos.x).max(0);
        let (at, snapped) = match ctx.snap {
            Some(s) => s.snap_block(ctx.project, sheet_id, raw, len, &ctx.scale, SNAP_PX),
            None => (raw, None),
        };
        let at = at.max(0);
        source.track = Some(track);
        let layered = ctx.rows.layered
            && (ctx.rows.audio_page
                || dest
                    .track()
                    .is_some_and(|id| in_drop_row(ctx.project, sheet_id, ctx.rows, id, pos.y)));
        return Preview {
            request: Some(Request::Edit(EditCommand::EditOverwrite(EditOverwrite {
                source,
                at: Some(TimeSpec::Frames(at)),
                use_marks: false,
                layered,
            }))),
            target: Target::Overwrite(at, at + len),
            ghost: Some((at, at + len)),
            snapped,
            row,
            ..Preview::default()
        };
    }
    let end = t.end();
    if t.clips.is_empty() || pos.x > ctx.scale.xf(end) + DROP_EDIT_PX {
        return Preview {
            request: Some(Request::Edit(EditCommand::EditAppend {
                source,
                keep_marks: true,
                across: false,
            })),
            target: Target::Append,
            ghost: Some((end, end + len)),
            row,
            ..Preview::default()
        };
    }
    let first = t.clips.at(0).start;
    if pos.x < ctx.scale.xf(first) - DROP_EDIT_PX {
        return Preview {
            request: Some(Request::Edit(EditCommand::EditInsert(EditInsert {
                source,
                ..EditInsert::new(TimeSpec::Frames(first))
            }))),
            target: Target::Insert(first),
            ghost: Some((first, first + len)),
            row,
            ..Preview::default()
        };
    }
    if let Some(e) = edit_near(t, &ctx.scale, pos.x, DROP_EDIT_PX) {
        return Preview {
            request: Some(Request::Edit(EditCommand::EditInsert(EditInsert {
                source,
                ..EditInsert::new(TimeSpec::Frames(e))
            }))),
            target: Target::Insert(e),
            ghost: Some((e, e + len)),
            row,
            ..Preview::default()
        };
    }
    if let Some(id) = *under
        && let Some(c) = ctx
            .clip(sheet_id, id)
            .filter(|_| ctx.track_of(sheet_id, id).is_some_and(|x| x.id == t.id))
    {
        if !ctx.edit_page && hovered(id) < HOVER {
            return Preview {
                request: Some(Request::Edit(EditCommand::EditRippleOverwrite(
                    EditRippleOverwrite {
                        source,
                        at: Some(TimeSpec::Frames(c.start)),
                        use_marks: false,
                        keep_marks: false,
                    },
                ))),
                target: Target::Replace(id),
                ghost: Some((c.start, c.start + len)),
                row,
                ..Preview::default()
            };
        }
        let raw = ctx.scale.boundary(pos.x).max(0);
        let (at, snapped) = match ctx.snap {
            Some(s) => s.snap_block(ctx.project, sheet_id, raw, len, &ctx.scale, SNAP_PX),
            None => (raw, None),
        };
        return Preview {
            request: Some(Request::Edit(EditCommand::EditOverwrite(EditOverwrite {
                source,
                at: Some(TimeSpec::Frames(at)),
                use_marks: false,
                layered: false,
            }))),
            target: Target::Overwrite(at, at + len),
            ghost: Some((at, at + len)),
            snapped,
            row,
            ..Preview::default()
        };
    }
    let at = ctx.scale.boundary(pos.x).max(0);
    Preview {
        request: Some(Request::Edit(EditCommand::EditOverwrite(EditOverwrite {
            source,
            at: Some(TimeSpec::Frames(at)),
            use_marks: false,
            layered: false,
        }))),
        target: Target::Overwrite(at, at + len),
        ghost: Some((at, at + len)),
        row,
        ..Preview::default()
    }
}

fn tenth(gain_db: f64) -> f64 {
    let g = (gain_db * 10.0).round() / 10.0;
    if g == 0.0 { 0.0 } else { g }
}

fn kept(gain_db: f64) -> f64 {
    let g = (gain_db * 1e6).round() / 1e6;
    if g == 0.0 { 0.0 } else { g }
}

fn band_of(sheet_id: &SheetId, ctx: &Ctx, clip: ClipId) -> Option<Rect> {
    let c = ctx.clip(sheet_id, clip)?;
    let r = ctx.rows.get_track(ctx.track_of(sheet_id, clip)?.id)?;
    sound_band(&r.rect, &ctx.scale, c)
}

fn one_or_all(mut commands: Vec<Request>) -> Option<Request> {
    match commands.len() {
        0 => None,
        1 => commands.pop(),
        _ => Some(Request::Project(ProjectCommand::Apply {
            commands,
            label: None,
        })),
    }
}

fn segment(c: Timed<&Clip>, at: f64) -> Vec<i64> {
    let keys = c.audio.as_ref().map_or(&[][..], |a| &a.gain_keys[..]);
    let mut timed: Vec<(f64, i64)> = keys
        .iter()
        .map(|k| (c.key_time(k.frame), k.frame))
        .collect();
    timed.sort_by(|a, b| a.0.total_cmp(&b.0));
    let i = timed.partition_point(|(t, _)| *t <= at);
    match i {
        0 => timed.first().map(|k| vec![k.1]).unwrap_or_default(),
        i if i == timed.len() => vec![timed[i - 1].1],
        i => vec![timed[i - 1].1, timed[i].1],
    }
}

fn raised(keys: &[Keyframe], frames: Option<&[i64]>, by: f64) -> Vec<Keyframe> {
    keys.iter()
        .map(|k| {
            let picked = frames.is_none_or(|f| f.contains(&k.frame));
            Keyframe {
                value: if picked {
                    kept((k.value + by).clamp(*GAIN.start(), *GAIN.end()))
                } else {
                    k.value
                },
                ..*k
            }
        })
        .collect()
}

fn volume_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    clips: &[ClipId],
    clip: ClipId,
    level: f64,
    at: f64,
) -> Preview {
    let Some(c) = ctx.clip(sheet_id, clip) else {
        return Preview::default();
    };
    let Some(base) = c.gain_at(at) else {
        return Preview::default();
    };
    let to = Some(tenth(volume_gain(level)))
        .filter(|&g| g != tenth(base))
        .unwrap_or(base);
    let by = to - base;
    let (mut flat, mut keys, mut commands) = (Vec::new(), Vec::new(), Vec::new());
    let keyed = c.audio.as_ref().is_some_and(|a| a.is_keyed());
    for &id in clips.iter().filter(|&&id| id == clip || !keyed) {
        let Some(a) = ctx.clip(sheet_id, id).and_then(|c| c.clip.audio.as_ref()) else {
            continue;
        };
        if a.is_keyed() {
            if by == 0.0 {
                continue;
            }
            let frames = (id == clip).then(|| segment(c, at));
            keys.push((id, raised(&a.gain_keys, frames.as_deref(), by)));
            commands.push(Request::Picture(PictureCommand::KeyframesSet(
                KeyframesSet {
                    by: Some(KeyValue::Scalar(kept(by))),
                    ..KeyframesSet::new(KeyframesPick {
                        frames: frames.map(OneOrMany::Many),
                        ..KeyframesPick::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(id))))
                    })
                },
            )));
            continue;
        }
        let g = match a.gain_db {
            _ if id == clip => to,
            g if by == 0.0 => g,
            g => kept((g + by).clamp(*GAIN.start(), *GAIN.end())),
        };
        flat.push((id, g));
        if g != a.gain_db {
            commands.push(Request::Edit(EditCommand::ClipSet(ClipSet {
                gain_db: Some(g),
                ..ClipSet::new(OneOrMany::One(ClipRef::Id(id)))
            })));
        }
    }
    let y = band_of(sheet_id, ctx, clip).and_then(|band| volume_y(band, to));
    Preview {
        request: one_or_all(commands),
        gains: Some(Gains {
            clips: flat,
            keys,
            picked: Vec::new(),
            shown: to,
            y,
        }),
        ..Preview::default()
    }
}

fn key_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    (press, pos): (Pos2, Pos2),
    across: Option<bool>,
    clip: ClipId,
    frame: i64,
    keys: &[(ClipId, i64)],
) -> Preview {
    let (Some(c), Some(band)) = (ctx.clip(sheet_id, clip), band_of(sheet_id, ctx, clip)) else {
        return Preview::default();
    };
    let Some(k) = c
        .audio
        .as_ref()
        .and_then(|a| a.gain_keys.iter().find(|k| k.frame == frame))
        .copied()
    else {
        return Preview::default();
    };
    let (mut dx, mut dy) = (pos.x - press.x, pos.y - press.y);
    match across {
        Some(true) => dy = 0.0,
        Some(false) => dx = 0.0,
        None => {}
    }
    let level =
        (volume_level(k.value) - f64::from(dy) / f64::from(volume_span(band))).clamp(0.0, 1.0);
    let to = Some(tenth(volume_gain(level)))
        .filter(|&g| g != tenth(k.value))
        .unwrap_or(k.value);
    let dv = to - k.value;
    let mut per: Vec<(Timed<&Clip>, Vec<i64>)> = Vec::new();
    for &(id, f) in keys {
        let Some(c) = ctx.clip(sheet_id, id) else {
            continue;
        };
        match per.iter_mut().find(|(x, _)| x.id == id) {
            Some((_, v)) => v.push(f),
            None => per.push((c, vec![f])),
        }
    }
    let fits = |dt: i64| {
        per.iter().all(|(c, moving)| {
            let all = c.audio.as_ref().map_or(&[][..], |a| &a.gain_keys[..]);
            let still: Vec<i64> = all
                .iter()
                .map(|k| k.frame)
                .filter(|f| !moving.contains(f))
                .collect();
            let mut new: Vec<i64> = moving.iter().map(|&f| f + dt).collect();
            let kept_order = moving.iter().zip(&new).all(|(&f, &n)| {
                let lo = still.iter().filter(|&&s| s < f).max();
                let hi = still.iter().filter(|&&s| s > f).min();
                lo.is_none_or(|&l| l < n) && hi.is_none_or(|&h| n < h)
            });
            new.sort_unstable();
            kept_order && new.windows(2).all(|w| w[0] < w[1])
        })
    };
    let mut dt = (f64::from(dx) / ctx.scale.ppf).round() as i64;
    while dt != 0 && !fits(dt) {
        dt -= dt.signum();
    }
    let (mut commands, mut shown, mut picked) = (Vec::new(), Vec::new(), Vec::new());
    for (c, moving) in &per {
        picked.extend(moving.iter().map(|&f| (c.id, f + dt)));
        let Some(a) = c.audio.as_ref() else {
            continue;
        };
        let mut next = a.gain_keys.clone();
        vidcut_project::keyframes::reshape(&mut next, |marked| {
            for (k, _) in marked.iter_mut().filter(|(k, _)| moving.contains(&k.frame)) {
                k.value = kept((k.value + dv).clamp(*GAIN.start(), *GAIN.end()));
                k.frame += dt;
            }
        });
        if dv != 0.0 {
            commands.push(Request::Picture(PictureCommand::KeyframesSet(
                KeyframesSet {
                    by: Some(KeyValue::Scalar(kept(dv))),
                    ..KeyframesSet::new(KeyframesPick {
                        frames: Some(OneOrMany::Many(moving.clone())),
                        ..KeyframesPick::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(c.id))))
                    })
                },
            )));
        }
        if dt != 0 {
            commands.push(Request::Picture(PictureCommand::KeyframesMove {
                target: KeyframesPick {
                    frames: Some(OneOrMany::Many(moving.clone())),
                    ..KeyframesPick::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(c.id))))
                },
                by: Some(dt),
                to: None,
            }));
        }
        shown.push((c.id, next));
    }
    Preview {
        request: one_or_all(commands),
        gains: Some(Gains {
            clips: Vec::new(),
            keys: shown,
            picked,
            shown: to,
            y: volume_y(band, to),
        }),
        ..Preview::default()
    }
}

fn new_key_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    (press, pos): (Pos2, Pos2),
    across: Option<bool>,
    clip: ClipId,
) -> Preview {
    let (Some(c), Some(band)) = (ctx.clip(sheet_id, clip), band_of(sheet_id, ctx, clip)) else {
        return Preview::default();
    };
    let Some(a) = c.audio.as_ref() else {
        return Preview::default();
    };
    let first = ctx.scale.under(press.x).clamp(c.start, c.end() - 1);
    let Some(base) = c.gain_at(first as f64) else {
        return Preview::default();
    };
    let (mut dx, mut dy) = (pos.x - press.x, pos.y - press.y);
    match across {
        Some(true) => dy = 0.0,
        Some(false) => dx = 0.0,
        None => {}
    }
    let at = (first + (f64::from(dx) / ctx.scale.ppf).round() as i64).clamp(c.start, c.end() - 1);
    let level = (volume_level(base) - f64::from(dy) / f64::from(volume_span(band))).clamp(0.0, 1.0);
    let to = tenth(volume_gain(level));
    let frame = c.content_at(at);
    let mut next: Vec<Keyframe> = a
        .gain_keys
        .iter()
        .filter(|k| k.frame != frame)
        .copied()
        .collect();
    next.push(Keyframe {
        frame,
        value: to,
        ..Keyframe::default()
    });
    next.sort_by_key(|k| k.frame);
    Preview {
        request: Some(Request::Picture(PictureCommand::KeyframesAdd(
            KeyframesAdd {
                at: Some(TimeSpec::Frames(at)),
                value: Some(KeyValue::Scalar(kept(to))),
                ..KeyframesAdd::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(clip))))
            },
        ))),
        gains: Some(Gains {
            clips: Vec::new(),
            keys: vec![(c.id, next)],
            picked: vec![(c.id, frame)],
            shown: to,
            y: volume_y(band, to),
        }),
        ..Preview::default()
    }
}

fn fade_set(
    c: &Clip,
    falling: bool,
    fade: Option<SoundFade>,
    set: Option<SoundFadeSet>,
) -> Preview {
    let Some(a) = c.audio.as_ref() else {
        return Preview::default();
    };
    let (mut fade_in, mut fade_out) = (a.fade_in, a.fade_out);
    let (old, slot) = if falling {
        (a.fade_out, &mut fade_out)
    } else {
        (a.fade_in, &mut fade_in)
    };
    *slot = fade;
    let mut clip_set = ClipSet::new(OneOrMany::One(ClipRef::Id(c.id)));
    if falling {
        clip_set.fade_out = Some(set);
    } else {
        clip_set.fade_in = Some(set);
    }
    Preview {
        request: (fade != old).then_some(Request::Edit(EditCommand::ClipSet(clip_set))),
        fades: Some(Fades {
            clip: c.id,
            fade_in,
            fade_out,
        }),
        ..Preview::default()
    }
}

fn fade_length_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    pos: Pos2,
    clip: ClipId,
    falling: bool,
) -> Preview {
    let Some(c) = ctx.clip(sheet_id, clip) else {
        return Preview::default();
    };
    let Some(a) = c.audio.as_ref() else {
        return Preview::default();
    };
    let at = ctx.scale.frame(pos.x);
    let (to, other) = if falling {
        (c.end() as f64 - at, a.fade_in)
    } else {
        (at - c.start as f64, a.fade_out)
    };
    let room = c.duration as f64 - other.map_or(0.0, |f| f.frames);
    let frames = to.round().clamp(0.0, room.max(0.0));
    let old = if falling { a.fade_out } else { a.fade_in };
    if frames <= 0.0 {
        return fade_set(&c, falling, None, None);
    }
    let fade = old.map_or(SoundFade::linear(frames), |f| SoundFade { frames, ..f });
    fade_set(
        &c,
        falling,
        Some(fade),
        Some(SoundFadeSet {
            frames: Some(frames),
            ..SoundFadeSet::default()
        }),
    )
}

fn elastic_preview(clip: ClipId, at: i64, to: i64, slide: bool) -> Preview {
    if to == at {
        return Preview::default();
    }
    Preview {
        request: Some(Request::Edit(EditCommand::SpeedMove {
            clips: OneOrMany::One(ClipRef::Id(clip)),
            at: TimeSpec::Frames(at),
            to: TimeSpec::Frames(to),
            slide,
        })),
        elastic: Some(Elastic {
            clip,
            at,
            to,
            slide,
        }),
        ..Preview::default()
    }
}

fn fade_curve_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    pos: Pos2,
    clip: ClipId,
    falling: bool,
) -> Preview {
    let (Some(c), Some(band)) = (ctx.clip(sheet_id, clip), band_of(sheet_id, ctx, clip)) else {
        return Preview::default();
    };
    let Some(old) = c
        .audio
        .as_ref()
        .and_then(|a| if falling { a.fade_out } else { a.fade_in })
    else {
        return Preview::default();
    };
    let (x0, x1) = fade_span(&ctx.scale, c, falling);
    let along = (f64::from(pos.x) - x0) / (x1 - x0).max(1.0);
    let (lo, hi) = (*X_POINT.start(), *X_POINT.end());
    let x_point = (along * 100.0).round().clamp(lo, hi);
    let gain = fade_gain(band, pos.y).max(1e-6);
    let (lo, hi) = (*X_LEVEL.start(), *X_LEVEL.end());
    let x_level = (60.0 * gain.log2()).round().clamp(lo, hi);
    let fade = SoundFade {
        x_level,
        x_point,
        ..old
    };
    fade_set(
        &c,
        falling,
        Some(fade),
        Some(SoundFadeSet {
            x_level: Some(x_level),
            x_point: Some(x_point),
            ..SoundFadeSet::default()
        }),
    )
}

fn handle_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    pos: Pos2,
    clip: ClipId,
    frame: i64,
    out: bool,
) -> Preview {
    let (Some(c), Some(band)) = (ctx.clip(sheet_id, clip), band_of(sheet_id, ctx, clip)) else {
        return Preview::default();
    };
    let keys = c.audio.as_ref().map_or(&[][..], |a| &a.gain_keys[..]);
    let Some(i) = keys.iter().position(|k| k.frame == frame) else {
        return Preview::default();
    };
    let other = if out {
        keys.get(i + 1)
    } else {
        i.checked_sub(1).and_then(|j| keys.get(j))
    };
    let Some(other) = other else {
        return Preview::default();
    };
    let k = keys[i];
    let len = (other.frame - k.frame).abs() as f64;
    let along = c.key_at(ctx.scale.frame(pos.x)) - k.frame as f64;
    let frames = if out {
        along.clamp(0.0, len)
    } else {
        along.clamp(-len, 0.0)
    };
    let value = tenth(volume_gain(level_at(band, pos.y)) - k.value);
    let h = Handle {
        frames: (frames * 100.0).round() / 100.0,
        value,
    };
    let mut next = keys.to_vec();
    let side = if out {
        &mut next[i].out_handle
    } else {
        &mut next[i].in_handle
    };
    let changed = *side != Some(h);
    *side = Some(h);
    let mut set = KeyframesSet::new(KeyframesPick {
        frames: Some(OneOrMany::One(frame)),
        ..KeyframesPick::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(clip))))
    });
    if out {
        set.out_handle = Some(Some(h));
    } else {
        set.in_handle = Some(Some(h));
    }
    Preview {
        request: changed.then_some(Request::Picture(PictureCommand::KeyframesSet(set))),
        gains: Some(Gains {
            clips: Vec::new(),
            keys: vec![(clip, next)],
            picked: Vec::new(),
            shown: k.value + value,
            y: Some(pos.y),
        }),

        ..Preview::default()
    }
}

fn moved(ctx: &Ctx, press: Pos2, pos: Pos2) -> i64 {
    (f64::from(pos.x - press.x) / ctx.scale.ppf).round() as i64
}

fn roll_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    target: i64,
    outgoing: ClipId,
    from: i64,
) -> Preview {
    let (Some(t), Some(a)) = (
        ctx.track_of(sheet_id, outgoing),
        ctx.clip(sheet_id, outgoing),
    ) else {
        return Preview::default();
    };
    if t.clips.starting(a.end()).is_none() {
        return Preview::default();
    }
    let (target, snapped) = ctx.snapped(sheet_id, target);
    let (lo, hi) = bridge::ask().roll_reach(ctx.project, sheet_id, outgoing, ctx.alone);
    let delta = (target - from).clamp(lo, hi);
    Preview {
        request: (delta != 0).then_some(Request::Edit(EditCommand::EditRoll {
            clip: ClipRef::Id(outgoing),
            edge: Edge::Tail,
            by: TimeSpec::Frames(delta),
            alone: false,
        })),
        snapped,
        delta: Some((delta, None)),
        ghost: Some((a.start, a.end() + delta)),
        row: Some(t.id.into()),
        ..Preview::default()
    }
}

fn edits_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    target: i64,
    (edits, lead): (&[EditSel], EditSel),
    each: bool,
) -> Preview {
    let Ok(plan) = Plan::new(ctx.project, sheet_id, edits, lead, ctx.alone, ctx.ripple) else {
        return Preview::default();
    };
    let (target, snapped) = ctx.snapped(sheet_id, target);
    let want = target - lead.at;
    let share = |by: i64| match each {
        true => plan.each(by),
        false => plan.shared(ctx.project, sheet_id, by, ctx.ripple),
    };
    let fits = |by: i64| {
        by.abs() <= want.abs() && applied(ctx.project, &share(by), ctx.alone, ctx.ripple).is_ok()
    };
    let by = match want {
        0 => 0,
        w if fits(w) => w,
        w => lookup::furthest(0, w.signum(), fits),
    };
    let trims = match by {
        0 => Vec::new(),
        _ => share(by),
    };
    Preview {
        request: super::edits::request(&trims, ctx.ripple),
        snapped,
        delta: Some((by, None)),
        row: Some(lead.track.into()),
        trims,
        alone: ctx.alone,
        ripple: ctx.ripple,
        ..Preview::default()
    }
}

fn slip_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    pos: Pos2,
    press: Pos2,
    clips: &[ClipId],
) -> Preview {
    let moved = (f64::from(pos.x - press.x) / ctx.scale.ppf).round() as i64;
    let clips = match ctx.alone {
        true => clips.to_vec(),
        false => lookup::linked::leads(ctx.project, sheet_id, clips),
    };
    let (lo, hi) = filmstrip::slip_reach(ctx.project, sheet_id, &clips, ctx.alone);
    let by = (-moved).clamp(lo, hi);
    let req = match clips.as_slice() {
        [] => None,
        _ if by == 0 => None,
        [one] => Some(Request::Edit(EditCommand::EditSlip {
            clip: ClipRef::Id(*one),
            by: TimeSpec::Frames(by),
            alone: false,
        })),
        many => Some(Request::Project(ProjectCommand::Apply {
            commands: many
                .iter()
                .map(|&c| {
                    Request::Edit(EditCommand::EditSlip {
                        clip: ClipRef::Id(c),
                        by: TimeSpec::Frames(by),
                        alone: false,
                    })
                })
                .collect(),
            label: Some(format!("slip {} clips", many.len())),
        })),
    };
    Preview {
        request: req,
        delta: Some((by, None)),
        ..Preview::default()
    }
}

fn slide_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    pos: Pos2,
    press: Pos2,
    clip: ClipId,
    clips: &[ClipId],
    room: Option<(i64, i64)>,
) -> Preview {
    let (Some(c), Some(t)) = (ctx.clip(sheet_id, clip), ctx.track_of(sheet_id, clip)) else {
        return Preview::default();
    };
    let Some((least, most)) = room else {
        return Preview::default();
    };
    let moved = (f64::from(pos.x - press.x) / ctx.scale.ppf).round() as i64;
    let by = moved.clamp(least, most);
    Preview {
        request: (by != 0).then(|| {
            Request::Edit(EditCommand::EditSlide {
                clips: OneOrMany::Many(clips.iter().copied().map(ClipRef::Id).collect()),
                by: TimeSpec::Frames(by),
                alone: false,
                attached: false,
            })
        }),
        ghost: Some((c.start + by, c.end() + by)),
        delta: Some((by, None)),
        row: Some(t.id.into()),
        ..Preview::default()
    }
}

fn gap_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    target: i64,
    track: TrackId,
    (a, b): (i64, i64),
    edge: Edge,
) -> Preview {
    if ctx.project.tracks(sheet_id).by_id(track).is_none() {
        return Preview::default();
    }
    let (at, side) = match edge {
        Edge::Head => (a, Side::In),
        Edge::Tail => (b, Side::Out),
    };
    let with: Vec<TrackId> = match ctx.alone {
        true => Vec::new(),
        false => linked_gaps(ctx.project, sheet_id, &EditSel { at, side, track })
            .iter()
            .map(|e| e.track)
            .collect(),
    };
    let room = shortest_gap(ctx.project, sheet_id, &with, edge, at)
        .map_or(b - a, |(_, room)| room.min(b - a));
    let (target, snapped) = ctx.snapped(sheet_id, target);
    let by = match edge {
        Edge::Head => (target - a).min(room),
        Edge::Tail => (target - b).max(-room),
    };
    let len = match edge {
        Edge::Head => b - a - by,
        Edge::Tail => b - a + by,
    };
    Preview {
        request: (by != 0).then_some(Request::Edit(EditCommand::EditRippleGap {
            track: TrackRef::Id(track),
            at: TimeSpec::Frames(a),
            edge,
            by: TimeSpec::Frames(by),
            with: with.into_iter().map(TrackRef::Id).collect(),
        })),
        ghost: Some((a, a + len)),
        snapped,
        delta: Some((by, Some(len))),
        row: Some(track.into()),
        ..Preview::default()
    }
}

fn audio_roll_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    target: i64,
    clip: ClipId,
    edge: Edge,
    from: i64,
) -> Preview {
    let Ok((least, most)) = lookup::audio_roll_room(ctx.project, sheet_id, clip, edge) else {
        return Preview::default();
    };
    let (target, snapped) = ctx.snapped(sheet_id, target);
    let delta = (target - from).clamp(least, most);
    Preview {
        request: (delta != 0).then_some(Request::Edit(EditCommand::EditAudioRoll {
            clip: ClipRef::Id(clip),
            edge,
            by: TimeSpec::Frames(delta),
        })),
        snapped,
        delta: Some((delta, None)),
        ..Preview::default()
    }
}

fn cue_move_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    pos: Pos2,
    cues: &[CueId],
    from: SubtitleTrackId,
    grab: f64,
    (start, len): (i64, i64),
) -> Preview {
    let p = ctx.project;
    let one_track = cues.iter().all(|&c| {
        p.find_cue(sheet_id, c)
            .is_some_and(|(t, _)| p.subtitles(sheet_id)[t].id == from)
    });
    let dest = ctx
        .rows
        .at(pos.y)
        .and_then(|r| r.track.subtitle())
        .filter(|&id| one_track && p.subtitle_by_id(sheet_id, id).is_some_and(|s| !s.locked))
        .unwrap_or(from);
    let raw = (start + (ctx.scale.frame(pos.x) - grab).round() as i64).max(0);
    let (at, snapped) = match ctx.snap {
        Some(s) => s.snap_block(ctx.project, sheet_id, raw, len, &ctx.scale, SNAP_PX),
        None => (raw, None),
    };
    let by = at.max(0) - start;
    let track = (dest != from && p.subtitle_by_id(sheet_id, dest).is_some())
        .then_some(SubtitleTrackRef::Id(dest));
    Preview {
        request: (by != 0 || dest != from).then(|| {
            Request::Subtitles(SubtitlesCommand::SubtitlesMove {
                cues: OneOrMany::Many(cues.iter().copied().map(CueRef::Id).collect()),
                by: Some(TimeSpec::Frames(by)),
                to: None,
                track,
            })
        }),
        ghost: Some((start + by, start + by + len)),
        snapped,
        delta: Some((by, None)),
        row: Some(dest.into()),
        ..Preview::default()
    }
}

fn cue_trim_preview(sheet_id: &SheetId, ctx: &Ctx, target: i64, cue: CueId, edge: Edge) -> Preview {
    let Some((ti, ci)) = ctx.project.find_cue(sheet_id, cue) else {
        return Preview::default();
    };
    let track_id = ctx.project.subtitles(sheet_id)[ti].id;
    let c = &ctx.project.subtitles(sheet_id)[ti].cues[ci];
    let (target, snapped) = ctx.snapped(sheet_id, target);
    let (start, end) = match edge {
        Edge::Head => (target.clamp(0, c.end() - 1), c.end()),
        Edge::Tail => (c.start, target.max(c.start + 1)),
    };
    let delta = match edge {
        Edge::Head => start - c.start,
        Edge::Tail => end - c.end(),
    };
    let mut set = SubtitlesSet::new(CueRef::Id(cue));
    match edge {
        Edge::Head => set.start = Some(TimeSpec::Frames(start)),
        Edge::Tail => set.end = Some(TimeSpec::Frames(end)),
    }
    Preview {
        request: (delta != 0).then_some(Request::Subtitles(SubtitlesCommand::SubtitlesSet(set))),
        ghost: Some((start, end)),
        snapped,
        delta: Some((delta, Some(end - start))),
        row: Some(track_id.into()),
        ..Preview::default()
    }
}

fn marquee_preview(
    sheet_id: &SheetId,
    ctx: &Ctx,
    press: Pos2,
    pos: Pos2,
    additive: bool,
) -> Preview {
    let rect = Rect::from_two_pos(press, pos);
    let (a, b) = ctx.scale.visible(rect.left(), rect.right());
    let (mut clips, mut cues): (Vec<ClipId>, Vec<CueId>) = if additive {
        (ctx.selected.clips().to_vec(), ctx.selected.cues().to_vec())
    } else {
        (Vec::new(), Vec::new())
    };
    let kept: HashSet<ClipId> = clips.iter().copied().collect();
    for row in &ctx.rows.rows {
        if let Some(sub_id) = row.track.subtitle() {
            if let Some(t) = ctx.project.subtitle_by_id(sheet_id, sub_id) {
                for (c, r) in super::cues::placed(t, &ctx.scale, row.rect.rect) {
                    if r.intersects(rect) && !cues.contains(&c.id) {
                        cues.push(c.id);
                    }
                }
            }
            continue;
        }
        let Some(t) = row
            .track
            .track()
            .and_then(|id| ctx.project.tracks(sheet_id).by_id(id))
        else {
            continue;
        };
        if !rect.intersects(row.rect.rect) {
            continue;
        }
        for c in t.clips.within(a, b) {
            let (x0, x1) = (ctx.scale.xf(c.start), ctx.scale.xf(c.end()));
            if x0 < rect.right() && rect.left() < x1 && !kept.contains(&c.id) {
                clips.push(c.id);
            }
        }
    }
    Preview {
        request: Some(Request::Timeline(TimelineCommand::SelectionSet(
            SelectionSet {
                clips: Some(OneOrMany::Many(
                    clips.into_iter().map(ClipRef::Id).collect(),
                )),
                cues: Some(OneOrMany::Many(cues.into_iter().map(CueRef::Id).collect())),
                ..SelectionSet::default()
            },
        ))),
        marquee: Some(rect),
        ..Preview::default()
    }
}

fn edits_marquee(sheet_id: &SheetId, ctx: &Ctx, press: Pos2, pos: Pos2) -> Preview {
    let rect = Rect::from_two_pos(press, pos);
    let mut found: Vec<EditSel> = Vec::new();
    for row in &ctx.rows.rows {
        let Some(track) = row.track.track() else {
            continue;
        };
        let Some(t) = ctx.project.tracks(sheet_id).by_id(track) else {
            continue;
        };
        if !rect.intersects(row.rect.rect) {
            continue;
        }
        let (a, b) = ctx.scale.visible(rect.left(), rect.right());
        let near = t.clips.within(a - 1, b + 1);
        let mut cuts: Vec<i64> = near.iter().flat_map(|c| [c.start, c.end()]).collect();
        cuts.sort_unstable();
        cuts.dedup();
        for at in cuts {
            let x = ctx.scale.xf(at);
            if rect.left() <= x && x <= rect.right() {
                found.push(EditSel {
                    at,
                    side: Side::Both,
                    track,
                });
            }
        }
    }
    Preview {
        edits: Some(found),
        marquee: Some(rect),
        ..Preview::default()
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{pos2, vec2};
    use serde_json::json;
    use vidcut_project::model::{
        AudioInfo, Marks, Media, MediaInfo, Settings, Track, TrackKind, VideoInfo,
    };
    use vidcut_project::time::Rational;

    use super::*;

    fn media(id: MediaId, frames: i64) -> Media {
        Media {
            id,
            path: format!("/{id}.mp4").into(),
            name: id.to_string(),
            size: 0,
            mtime_ns: 0,
            imported_ms: 0,
            info: MediaInfo {
                format: "mov".into(),
                duration: frames as f64 / 25.0,
                start_time: 0.0,
                video: Some(VideoInfo {
                    codec: "h264".into(),
                    profile: None,
                    level: None,
                    width: 320,
                    height: 180,
                    sar: [1, 1],
                    pix_fmt: "yuv420p".into(),
                    fps: Rational::new(25, 1).unwrap(),
                    vfr: false,
                    first_pts: 0.0,
                    duration: frames as f64 / 25.0,
                    rotation: 0,
                    fields: None,
                    hdr: None,
                    still: false,
                    mastering: None,
                    light: None,
                    hdr10plus: false,
                    alpha: false,
                    dolby_vision: None,
                    raw: None,
                }),
                audio: vec![AudioInfo {
                    index: 0,
                    codec: "aac".into(),
                    sample_rate: 48_000,
                    channels: 2,
                    tracks: Default::default(),
                    first_pts: 0.0,
                    duration: frames as f64 / 25.0,
                }],
                timecode: None,
            },
            marks: Marks::default(),
            bin: String::new(),
            sequence: None,
            proxy: None,
            color: None,
            flags: Vec::new(),
            camera: None,
            reel: None,
            created: None,
            scene: None,
            shot: None,
            take: None,
            comment: None,
            color_space: Default::default(),
            input_lut: None,
            alpha_mode: Default::default(),
            upscale: Default::default(),
            left_out: Vec::new(),
            subclip: None,
            markers: Vec::new(),
            words: Vec::new(),
            fingerprint: None,
            subtitles: None,
            font: None,
            still_secs: None,
            removed: false,
            matte: None,
            remote_versions: Vec::new(),
        }
    }

    fn clip(
        id: ClipId,
        media: MediaId,
        start: i64,
        duration: i64,
        source_in: i64,
    ) -> vidcut_project::model::Timed {
        vidcut_project::model::Timed {
            start,
            clip: Clip {
                id,
                source: vidcut_project::model::ClipSource::Media(media),
                duration,
                source_in,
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

    fn project() -> Project {
        let mut p = Project::new(Settings {
            fps: Rational::new(25, 1).unwrap(),
            auto_format: false,
            ..Settings::default()
        });
        let (m1, m2) = (p.alloc_media_id(), p.alloc_media_id());
        p.media.push(media(m1, 500));
        p.media.push(media(m2, 300));
        p.tracks_mut(&p.open_sheet()).remove(0);
        let id = p.alloc_track_id();
        let (c1, c2, c3) = (p.alloc_clip_id(), p.alloc_clip_id(), p.alloc_clip_id());
        p.tracks_mut(&p.open_sheet()).insert(
            0,
            Track {
                clips: vec![
                    clip(c1, m1, 0, 100, 0),
                    clip(c2, m1, 100, 50, 200),
                    clip(c3, m1, 150, 100, 300),
                ]
                .into(),
                ..Track::new(id, TrackKind::Video)
            },
        );
        p
    }

    struct World {
        p: Project,
        snap: Snap,
        snapping: bool,
        safe_edit: bool,
        selected: Picks,
        rows: Rows,
    }

    fn rows(p: &Project) -> Rows {
        let v1 = p
            .tracks(&p.open_sheet())
            .id_of_slot(TrackSlot::MAIN)
            .unwrap();
        let mut rows = vec![super::super::geometry::Row {
            track: super::super::geometry::RowTrack::Track(v1),
            rect: super::super::geometry::TrackRect::new(
                Rect::from_min_size(pos2(0.0, 100.0), vec2(1000.0, 100.0)),
                0.3,
            ),
        }];
        let v2_slot = TrackSlot::new(TrackKind::Video, 2).unwrap();
        if let Some(v2) = p.tracks(&p.open_sheet()).id_of_slot(v2_slot) {
            rows.insert(
                0,
                super::super::geometry::Row {
                    track: super::super::geometry::RowTrack::Track(v2),
                    rect: super::super::geometry::TrackRect::new(
                        Rect::from_min_size(pos2(0.0, 40.0), vec2(1000.0, 50.0)),
                        0.3,
                    ),
                },
            );
        }
        Rows {
            rows,
            area: Rect::from_min_max(pos2(0.0, 26.0), pos2(1000.0, 260.0)),
            bands: super::super::geometry::Bands::default(),
            audio_page: false,
            layers: false,
            layered: false,
        }
    }

    impl World {
        fn new() -> Self {
            let p = project();
            Self {
                snap: Snap::default(),
                rows: rows(&p),
                p,
                snapping: false,
                safe_edit: false,
                selected: Picks::default(),
            }
        }

        fn track_id(&self, kind: TrackKind, number: usize) -> TrackId {
            let slot = TrackSlot::new(kind, number).unwrap();
            self.p
                .tracks(&self.p.open_sheet())
                .id_of_slot(slot)
                .unwrap()
        }

        fn v1(&self) -> TrackId {
            self.track_id(TrackKind::Video, 1)
        }

        fn v2(&self) -> TrackId {
            self.track_id(TrackKind::Video, 2)
        }

        fn a1(&self) -> TrackId {
            self.track_id(TrackKind::Audio, 1)
        }

        fn clip_id(&self, track: TrackId, index: usize) -> ClipId {
            self.p
                .tracks(&self.p.open_sheet())
                .by_id(track)
                .unwrap()
                .clips[index]
                .id
        }

        fn with_v2(specs: &[(i64, i64, i64)]) -> Self {
            let mut p = project();
            let m1 = p.media.iter().next().unwrap().id;
            let clips: Vec<Timed> = specs
                .iter()
                .map(|&(start, duration, source_in)| {
                    let id = p.alloc_clip_id();
                    clip(id, m1, start, duration, source_in)
                })
                .collect();
            let id = p.alloc_track_id();
            p.tracks_mut(&p.open_sheet()).insert(
                1,
                Track {
                    clips: clips.into(),
                    ..Track::new(id, TrackKind::Video)
                },
            );
            Self {
                snap: Snap::default(),
                rows: rows(&p),
                p,
                snapping: false,
                safe_edit: false,
                selected: Picks::default(),
            }
        }

        fn ctx(&self) -> Ctx<'_> {
            Ctx {
                project: &self.p,
                scale: Scale::fit(0.0, 1000.0, 500),
                rows: &self.rows,
                snap: self.snapping.then_some(&self.snap),
                safe_edit: self.safe_edit,
                alone: false,
                edit_page: false,
                ripple: Ripple::Setting,
                selected: &self.selected,
            }
        }

        fn drag(
            &self,
            gesture: Gesture,
            from: Pos2,
            path: &[Pos2],
            pause: Duration,
        ) -> Option<Request> {
            let ctx = self.ctx();
            let t0 = Instant::now();
            let mut d = Drag::new(gesture, from);
            let mut now = t0;
            for p in path {
                now += Duration::from_millis(16);
                d.update(&ctx.project.open_sheet(), *p, now, &ctx);
            }
            let end = *path.last().unwrap_or(&from);
            d.finish(&ctx.project.open_sheet(), end, now + pause, &ctx)
        }
    }

    fn mv(from: TrackId, clips: &[ClipId], grab_x: f32, start: i64, len: i64) -> Gesture {
        Gesture::Move {
            clips: clips.to_vec(),
            from,
            grab: f64::from(grab_x) / 2.0,
            start,
            len,
            least: LeastStart::default(),
        }
    }

    #[test]
    fn a_transition_card_on_the_cut_of_a_transition_changes_its_type() {
        let mut w = World::new();
        bridge::given(
            &mut w.p,
            json!([{ "method": "edit.dissolve", "params": {
                "track": "V1", "at": "100f", "length": "20f", "align": "center",
                "picture": true, "sound": false,
            }}]),
        );
        let wipe = PictureTransition::Wipe {
            wipe: vidcut_project::model::EdgeWipe::PLAIN,
        };
        let r = w.drag(
            Gesture::Transition {
                kind: wipe.clone(),
                label: "Edge Wipe",
            },
            pos2(200.0, 20.0),
            &[pos2(200.0, 150.0)],
            Duration::ZERO,
        );
        assert_eq!(
            r,
            Some(Request::Edit(EditCommand::EditTransition(EditTransition {
                at: Some(TimeSpec::Frames(100)),
                track: Some(TrackRef::Id(w.v1())),
                transition: Some(wipe),
                ..EditTransition::default()
            })))
        );
    }

    #[test]
    fn dragging_the_edge_of_a_wipe_keeps_it_a_wipe() {
        let mut w = World::new();
        let wipe = PictureTransition::Wipe {
            wipe: vidcut_project::model::EdgeWipe {
                angle: 90,
                ..vidcut_project::model::EdgeWipe::PLAIN
            },
        };
        bridge::given(
            &mut w.p,
            json!([{ "method": "edit.dissolve", "params": {
                "track": "V1", "at": "100f", "length": "20f", "align": "center",
                "picture": true, "sound": false, "transition": wipe,
            }}]),
        );
        let r = w.drag(
            Gesture::Fade {
                track: w.v1(),
                at: 100,
                end: true,
                before: 10,
                after: 10,
                sound: false,
            },
            pos2(220.0, 150.0),
            &[pos2(240.0, 150.0)],
            Duration::ZERO,
        );
        assert_eq!(
            r.map(|r| match r {
                Request::Edit(EditCommand::EditDissolve(d)) => d.transition,
                other => panic!("{other:?}"),
            }),
            Some(wipe)
        );
    }

    #[test]
    fn a_transition_card_left_of_an_edit_ends_on_it() {
        let w = World::new();
        let r = w.drag(
            Gesture::Transition {
                kind: PictureTransition::Dissolve,
                label: "Cross Dissolve",
            },
            pos2(185.0, 20.0),
            &[pos2(185.0, 150.0)],
            Duration::ZERO,
        );
        assert_eq!(
            r,
            Some(Request::Edit(EditCommand::EditDissolve(EditDissolve {
                at: Some(TimeSpec::Frames(100)),
                track: Some(TrackRef::Id(w.v1())),
                align: model::Align::End,
                transition: PictureTransition::Dissolve,
                sound: false,
                ..EditDissolve::default()
            })))
        );
    }

    #[test]
    fn a_transition_card_left_of_the_lanes_adds_nothing() {
        let w = World::new();
        let r = w.drag(
            Gesture::Transition {
                kind: PictureTransition::Dissolve,
                label: "Cross Dissolve",
            },
            pos2(-3.0, 20.0),
            &[pos2(-3.0, 150.0)],
            Duration::ZERO,
        );
        assert_eq!(r, None);
    }

    #[test]
    fn dropping_a_clip_on_an_edit_inserts_there() {
        let w = World::new();
        let v1 = w.v1();
        let c3 = w.clip_id(v1, 2);
        let r = w.drag(
            mv(v1, &[c3], 400.0, 150, 100),
            pos2(400.0, 150.0),
            &[pos2(250.0, 150.0), pos2(201.0, 150.0)],
            Duration::ZERO,
        );
        assert_eq!(
            r,
            Some(Request::Edit(EditCommand::EditMove(EditMove::new(
                OneOrMany::Many(vec![ClipRef::Id(c3)]),
                TimeSpec::Frames(100),
            ))))
        );
    }

    #[test]
    fn dropping_on_a_clip_replaces_it_and_hovering_overwrites() {
        let w = World::new();
        let v1 = w.v1();
        let (c1, c3) = (w.clip_id(v1, 0), w.clip_id(v1, 2));
        let quick = w.drag(
            mv(v1, &[c3], 400.0, 150, 100),
            pos2(400.0, 150.0),
            &[pos2(120.0, 150.0)],
            Duration::from_millis(100),
        );
        assert_eq!(
            quick,
            Some(Request::Edit(EditCommand::EditReplace {
                clip: ClipRef::Id(c3),
                onto: ClipRef::Id(c1),
            }))
        );
        let slow = w.drag(
            mv(v1, &[c3], 400.0, 150, 100),
            pos2(400.0, 150.0),
            &[pos2(120.0, 150.0)],
            HOVER,
        );
        assert_eq!(
            slow,
            Some(Request::Edit(EditCommand::EditMove(EditMove {
                mode: MoveMode::Overwrite,
                ..EditMove::new(OneOrMany::Many(vec![ClipRef::Id(c3)]), TimeSpec::Frames(10),)
            })))
        );
    }

    #[test]
    fn moves_snap_to_edges() {
        let mut w = World::new();
        let v1 = w.v1();
        let c2 = w.clip_id(v1, 1);
        w.snapping = true;
        w.snap = Snap::besides(&[c2]);
        let r = w.drag(
            mv(v1, &[c2], 250.0, 100, 50),
            pos2(250.0, 150.0),
            &[pos2(546.0, 150.0)],
            HOVER,
        );
        assert_eq!(
            r.as_ref().and_then(|v| match v {
                Request::Edit(EditCommand::EditMove(m)) => Some(&m.to),
                _ => None,
            }),
            Some(&TimeSpec::Frames(250)),
            "{r:?}"
        );
    }

    #[test]
    fn safe_edit_stops_at_the_neighbor_until_pushed() {
        let mut w = World::new();
        w.safe_edit = true;
        let g = Gesture::Trim {
            clip: w.clip_id(w.v1(), 1),
            edge: Edge::Tail,
            from: 150,
            ripple: Ripple::Off,
        };
        let ctx = w.ctx();
        let t0 = Instant::now();
        let mut d = Drag::new(g, pos2(300.0, 150.0));
        let p = d.update(&ctx.project.open_sheet(), pos2(330.0, 150.0), t0, &ctx);
        assert!(p.blocked);
        assert_eq!(p.request, None);
        let p = d.update(
            &ctx.project.open_sheet(),
            pos2(330.0, 150.0),
            t0 + SAFE_EDIT_HOLD,
            &ctx,
        );
        assert!(!p.blocked);
        match p.request {
            Some(Request::Edit(EditCommand::EditTrim(t))) => {
                assert_eq!(t.by, Some(TimeSpec::Frames(15)));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn media_drops_follow_the_cut_page_rules() {
        let w = World::new();
        let m2 = w.p.media.iter().nth(1).unwrap().id;
        let g = || Gesture::Media {
            media: m2,
            range: (0, 40),
            video_only: false,
            audio_only: false,
            audio_stream: None,
            rest: Vec::new(),
            grab: 0,
        };
        let at = |x: f32, pause: Duration| w.drag(g(), pos2(x, 150.0), &[pos2(x, 150.0)], pause);
        assert!(matches!(
            at(700.0, Duration::ZERO),
            Some(Request::Edit(EditCommand::EditAppend { .. }))
        ));
        match at(299.0, Duration::ZERO) {
            Some(Request::Edit(EditCommand::EditInsert(i))) => {
                assert_eq!(i.at, TimeSpec::Frames(150));
            }
            other => panic!("{other:?}"),
        }
        match at(400.0, Duration::ZERO) {
            Some(Request::Edit(EditCommand::EditRippleOverwrite(o))) => {
                assert_eq!((o.at, o.use_marks), (Some(TimeSpec::Frames(150)), false));
            }
            other => panic!("{other:?}"),
        }
        match at(400.0, HOVER) {
            Some(Request::Edit(EditCommand::EditOverwrite(o))) => {
                assert_eq!(o.at, Some(TimeSpec::Frames(200)));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_moved_clip_shows_on_its_own_track() {
        let w = World::with_v2(&[(300, 40, 0)]);
        let v2 = w.v2();
        let ctx = w.ctx();
        let mut d = Drag::new(
            Gesture::Move {
                clips: vec![w.clip_id(v2, 0)],
                from: v2,
                grab: 320.0,
                start: 300,
                len: 40,
                least: LeastStart::default(),
            },
            pos2(640.0, 60.0),
        );
        let pv = d.update(
            &ctx.project.open_sheet(),
            pos2(700.0, 60.0),
            Instant::now(),
            &ctx,
        );
        assert_eq!(
            (pv.row, pv.ghost),
            (
                Some(PreviewRow::Track(DropTarget::Track(v2))),
                Some((330, 370))
            )
        );
        assert_eq!(pv.target, Target::Overwrite(330, 370));
        assert!(matches!(
            pv.request,
            Some(Request::Edit(EditCommand::EditMove(ref m))) if m.track.is_none()
        ));
    }

    #[test]
    fn sound_alone_goes_on_an_audio_track() {
        let mut w = World::new();
        let m3 = w.p.alloc_media_id();
        let mut music = media(m3, 500);
        music.info.video = None;
        w.p.media.push(music);
        let g = Gesture::Media {
            media: m3,
            range: (0, 100),
            video_only: false,
            audio_only: false,
            audio_stream: None,
            rest: Vec::new(),
            grab: 0,
        };
        let r = w
            .drag(g, pos2(100.0, 150.0), &[pos2(100.0, 150.0)], Duration::ZERO)
            .unwrap();
        match r {
            Request::Edit(EditCommand::EditOverwrite(o)) => {
                let a1 = TrackSlot::new(TrackKind::Audio, 1).unwrap();
                assert_eq!(o.source.track, Some(TrackRef::Slot(a1)));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn marquee_selects_across_rows() {
        let w = World::with_v2(&[(40, 30, 0)]);
        let r = w
            .drag(
                Gesture::Marquee {
                    additive: false,
                    edits: false,
                },
                pos2(60.0, 30.0),
                &[pos2(120.0, 180.0)],
                Duration::ZERO,
            )
            .unwrap();
        match r {
            Request::Timeline(TimelineCommand::SelectionSet(s)) => {
                assert_eq!(
                    s.clips,
                    Some(OneOrMany::Many(vec![
                        ClipRef::Id(w.clip_id(w.v2(), 0)),
                        ClipRef::Id(w.clip_id(w.v1(), 0)),
                    ]))
                );
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn swiping_left_under_a_fixed_playhead_moves_on() {
        assert_eq!(swipe(100.0, -20.0, 4.0, true, 1000), 105.0);
    }

    #[test]
    fn swiping_left_on_the_upper_timeline_moves_back() {
        assert_eq!(swipe(100.0, -20.0, 4.0, false, 1000), 95.0);
    }

    #[test]
    fn a_swipe_keeps_less_than_a_frame() {
        assert_eq!(swipe(100.0, -1.0, 4.0, true, 1000), 100.25);
    }

    #[test]
    fn a_swipe_stops_at_the_end() {
        assert_eq!(swipe(998.0, -20.0, 4.0, true, 1000), 1000.0);
    }

    #[test]
    fn a_swipe_stops_at_the_start() {
        assert_eq!(swipe(2.0, 20.0, 4.0, true, 1000), 0.0);
    }

    fn audio_world() -> World {
        let mut w = World::new();
        let m1 = w.p.media.iter().next().unwrap().id;
        let (id1, id2) = (w.p.alloc_clip_id(), w.p.alloc_clip_id());
        let mut a1 = clip(id1, m1, 0, 100, 0);
        let mut a2 = clip(id2, m1, 100, 100, 200);
        a1.video = false;
        a1.audio = Some(vidcut_project::model::ClipAudio::of(0));
        a2.video = false;
        a2.audio = Some(vidcut_project::model::ClipAudio::of(0));
        let id = w.p.alloc_track_id();
        w.p.tracks_mut(&w.p.open_sheet()).push(Track {
            clips: vec![a1, a2].into(),
            ..Track::new(id, TrackKind::Audio)
        });
        w.rows.rows.push(super::super::geometry::Row {
            track: super::super::geometry::RowTrack::Track(id),
            rect: super::super::geometry::TrackRect::new(
                Rect::from_min_size(pos2(0.0, 205.0), vec2(1000.0, 50.0)),
                1.0,
            ),
        });
        w
    }

    #[test]
    fn an_audio_transition_card_drops_on_an_edit_and_replaces_existing() {
        use vidcut_project::model::{AudioTransition, FadeGain};
        let mut w = audio_world();
        let minus3 = AudioTransition::cross_fade(FadeGain::Minus3Db);
        let add = w.drag(
            Gesture::AudioTransition {
                kind: minus3,
                label: "Cross Fade -3 dB",
            },
            pos2(200.0, 20.0),
            &[pos2(200.0, 230.0)],
            Duration::ZERO,
        );
        assert_eq!(
            add,
            Some(Request::Edit(EditCommand::EditDissolve(EditDissolve {
                at: Some(TimeSpec::Frames(100)),
                track: Some(TrackRef::Id(w.a1())),
                align: model::Align::Center,
                picture: false,
                sound: true,
                audio_transition: Some(minus3),
                ..EditDissolve::default()
            })))
        );
        bridge::given(
            &mut w.p,
            json!([{ "method": "edit.dissolve", "params": {
                "track": "A1", "at": "100f", "length": "20f", "align": "center",
                "picture": false, "sound": true, "audio_transition": minus3,
            }}]),
        );
        let zero = AudioTransition::cross_fade(FadeGain::ZeroDb);
        let swap = w.drag(
            Gesture::AudioTransition {
                kind: zero,
                label: "Cross Fade 0 dB",
            },
            pos2(200.0, 20.0),
            &[pos2(200.0, 230.0)],
            Duration::ZERO,
        );
        assert_eq!(
            swap,
            Some(Request::Edit(EditCommand::EditTransition(EditTransition {
                at: Some(TimeSpec::Frames(100)),
                track: Some(TrackRef::Id(w.a1())),
                audio_transition: Some(zero),
                ..EditTransition::default()
            })))
        );
    }

    #[test]
    fn dragging_the_edge_of_an_audio_cross_fade_keeps_its_mixed_curves() {
        use vidcut_project::model::{AudioTransition, FadeGain};
        let mut w = audio_world();
        let mixed = AudioTransition::CrossFade {
            curve: FadeGain::Plus3Db,
            fade_in: Some(FadeGain::ZeroDb),
            fade_out: Some(FadeGain::Minus3Db),
        };
        bridge::given(
            &mut w.p,
            json!([{ "method": "edit.dissolve", "params": {
                "track": "A1", "at": "100f", "length": "20f", "align": "center",
                "picture": false, "sound": true, "audio_transition": mixed,
            }}]),
        );
        let r = w.drag(
            Gesture::Fade {
                track: w.a1(),
                at: 100,
                end: true,
                before: 10,
                after: 10,
                sound: true,
            },
            pos2(220.0, 230.0),
            &[pos2(240.0, 230.0)],
            Duration::ZERO,
        );
        assert_eq!(
            r.map(|r| match r {
                Request::Edit(EditCommand::EditDissolve(d)) => (d.picture, d.audio_transition),
                other => panic!("{other:?}"),
            }),
            Some((false, Some(mixed)))
        );
    }

    #[test]
    fn linked_audio_transition_beats_audio_edit_outside_roll_and_respects_lock() {
        use super::super::geometry::{fade_edge_at, transition_at};
        let mut w = audio_world();
        let (v1_id, a1_id) = (w.v1(), w.a1());
        for (id, link) in [
            (w.clip_id(v1_id, 0), 1),
            (w.clip_id(a1_id, 0), 1),
            (w.clip_id(v1_id, 1), 2),
            (w.clip_id(a1_id, 1), 2),
        ] {
            let (ti, ci) = w.p.find_clip(&w.p.open_sheet(), id).unwrap();
            w.p.tracks_mut(&w.p.open_sheet()).clip_mut(ti, ci).link = Some(link);
        }
        w.rows.bands = super::super::geometry::Bands::of(&w.p, &w.p.open_sheet());
        bridge::given(
            &mut w.p,
            json!([{ "method": "edit.dissolve", "params": {
                "track": "V1", "at": "100f", "length": "20f", "align": "center",
                "picture": true, "sound": true,
            }}]),
        );
        let scale = Scale::fit(0.0, 1000.0, 1000);
        let a1 = w.p.tracks(&w.p.open_sheet()).by_id(a1_id).unwrap();
        let a1_row = w.rows.get_track(a1_id).unwrap();
        let v1 = w.p.tracks(&w.p.open_sheet()).by_id(v1_id).unwrap();
        let v1_row = w.rows.get_track(v1_id).unwrap();
        let cut_x = scale.xf(100);
        let at_cut = pos2(cut_x + 1.0, 230.0);
        assert_eq!(transition_at(&w.p, a1, &scale, &a1_row.rect, at_cut), None);
        assert!(matches!(
            hit_rows(&w.p, &w.p.open_sheet(), &w.rows, &scale, at_cut).1,
            Hit::AudioEdit { .. }
        ));
        let in_body = pos2(cut_x + 6.0, 230.0);
        assert_eq!(
            transition_at(&w.p, a1, &scale, &a1_row.rect, in_body),
            Some(100)
        );
        assert!(!matches!(
            hit_rows(&w.p, &w.p.open_sheet(), &w.rows, &scale, in_body).1,
            Hit::AudioEdit { .. }
        ));
        let v1_audio_band = pos2(cut_x + 6.0, v1_row.rect.audio_top + 2.0);
        assert_eq!(
            transition_at(&w.p, v1, &scale, &v1_row.rect, v1_audio_band),
            None
        );
        assert!(matches!(
            hit_rows(&w.p, &w.p.open_sheet(), &w.rows, &scale, v1_audio_band).1,
            Hit::AudioEdit { .. }
        ));
        let at_edge = pos2(scale.xf(110), 230.0);
        assert_eq!(
            fade_edge_at(&w.p, a1, &scale, &a1_row.rect, at_edge),
            Some((100, true))
        );
        let mut locked = w.p.clone();
        let a1_idx = locked.tracks(&locked.open_sheet()).index_of(a1_id).unwrap();
        locked
            .tracks_mut(&locked.open_sheet())
            .head_mut(a1_idx)
            .locked = true;
        assert_eq!(
            fade_edge_at(
                &locked,
                locked.tracks(&locked.open_sheet()).by_id(a1_id).unwrap(),
                &scale,
                &a1_row.rect,
                at_edge
            ),
            None
        );
    }

    #[test]
    fn media_mismatch_note_flags_rate_size_and_sample_rate() {
        let mut p = Project::new(vidcut_project::model::Settings::default());
        let m_id = p.alloc_media_id();
        let mut m = media(m_id, 100);
        if let Some(v) = &mut m.info.video {
            v.fps = vidcut_project::time::Rational::new(24_000, 1001).unwrap();
            v.width = 3840;
            v.height = 2160;
        }
        m.info.audio[0].sample_rate = 44_100;
        let both = media_mismatch_note(&p, &m, None, false, false).unwrap();
        assert!(both.contains("23.976 vs 30 fps"));
        assert!(both.contains("3840x2160 vs 1920x1080"));
        assert!(both.contains("44.1 vs 48 kHz"));
        let v_only = media_mismatch_note(&p, &m, None, true, false).unwrap();
        assert!(!v_only.contains("kHz"));
        let a_only = media_mismatch_note(&p, &m, Some(0), false, true).unwrap();
        assert!(!a_only.contains("fps"));
        assert!(a_only.contains("44.1 vs 48 kHz"));
        let still_id = p.alloc_media_id();
        let mut still = media(still_id, 100);
        if let Some(v) = &mut still.info.video {
            v.fps = vidcut_project::time::Rational::new(1, 1).unwrap();
            v.width = 1920;
            v.height = 1080;
            v.still = true;
        }
        still.info.audio.clear();
        assert_eq!(media_mismatch_note(&p, &still, None, false, false), None);
        let mut tl = p.new_timeline("Custom".into(), String::new());
        tl.set_format(vidcut_project::model::TimelineSettings {
            fps: vidcut_project::time::Rational::new(24, 1).unwrap(),
            width: 1280,
            height: 720,
            ..vidcut_project::model::TimelineSettings::of(&p.settings)
        });
        let tl_id = tl.id;
        p.add_timeline(tl);
        p.open_timeline(tl_id).unwrap();
        let custom = media_mismatch_note(&p, &m, None, false, false).unwrap();
        assert!(custom.contains("23.976 vs 24 fps"));
        assert!(custom.contains("3840x2160 vs 1280x720"));
    }

    #[test]
    fn tool_hold_reverts_after_threshold_or_action() {
        use super::super::ToolHold;
        use crate::panels::timeline::EditTool;
        let now = Instant::now();
        let fresh = ToolHold {
            action: vidcut_settings::shortcuts::Action::TrimTool,
            was: EditTool::Selection,
            pressed: now,
            acted: false,
        };
        assert!(!fresh.should_revert(now));
        let acted = ToolHold {
            acted: true,
            ..fresh
        };
        assert!(acted.should_revert(now));
        assert!(fresh.should_revert(now + ToolHold::THRESHOLD));
    }

    #[test]
    fn effective_ripple_flips_off_across_and_setting() {
        let mut p = Project::new(Settings::default());
        assert_eq!(effective_ripple(&p, Ripple::Off, false), Ripple::Off);
        assert_eq!(effective_ripple(&p, Ripple::Off, true), Ripple::Across);
        assert_eq!(effective_ripple(&p, Ripple::Across, true), Ripple::Off);
        p.settings.ripple_on = false;
        assert_eq!(effective_ripple(&p, Ripple::Setting, true), Ripple::Across);
        p.settings.ripple_on = true;
        assert_eq!(effective_ripple(&p, Ripple::Setting, true), Ripple::Off);
    }

    #[test]
    fn rate_stretch_preview_emits_request_and_speed_note() {
        let w = World::new();
        let c1 = w.clip_id(w.v1(), 0);
        let ctx = w.ctx();
        let t0 = Instant::now();
        let mut drag = Drag::new(
            Gesture::RateStretch {
                clip: c1,
                edge: Edge::Tail,
                from: 100,
                ripple: Ripple::Off,
            },
            pos2(200.0, 150.0),
        );
        let preview = drag.update(&ctx.project.open_sheet(), pos2(400.0, 150.0), t0, &ctx);
        assert_eq!(preview.note.as_deref(), Some("50%"));
        assert_eq!(
            preview.request,
            Some(Request::Edit(EditCommand::EditRateStretch(
                EditRateStretch {
                    ripple: Some(false),
                    ..EditRateStretch::new(ClipRef::Id(c1), Edge::Tail, TimeSpec::Frames(200))
                }
            )))
        );
    }

    #[test]
    fn range_select_preview_coalesces_additive_ranges() {
        let w = World::new();
        let ctx = w.ctx();
        let t0 = Instant::now();
        let mut drag = Drag::new(
            Gesture::RangeSelect {
                anchor: 20,
                additive: true,
            },
            pos2(40.0, 150.0),
        );
        drag.selected_ranges = vec![vidcut_commands::FrameRange { start: 10, end: 30 }];
        let preview = drag.update(&ctx.project.open_sheet(), pos2(200.0, 150.0), t0, &ctx);
        assert_eq!(
            preview.request,
            Some(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    ranges: Some(vec![RangeSpec {
                        start: TimeSpec::Frames(10),
                        end: RangeEnd::At(TimeSpec::Frames(100)),
                    }]),
                    ..SelectionSet::default()
                }
            )))
        );
    }

    #[test]
    fn rate_stretch_preview_clamps_speed_range_and_allows_head_ripple_at_zero() {
        let mut w = World::new();
        w.p.settings.ripple_on = true;
        let ctx = w.ctx();
        let t0 = Instant::now();
        let c1 = w.clip_id(w.v1(), 0);
        let mut ripple_head = Drag::new(
            Gesture::RateStretch {
                clip: c1,
                edge: Edge::Head,
                from: 0,
                ripple: Ripple::Setting,
            },
            pos2(200.0, 150.0),
        );
        let p = ripple_head.update(&ctx.project.open_sheet(), pos2(100.0, 150.0), t0, &ctx);
        assert_eq!(p.ghost, Some((0, 150)));
        match p.request {
            Some(Request::Edit(EditCommand::EditRateStretch(s))) => {
                assert_eq!(s.to, TimeSpec::Frames(-50));
            }
            other => panic!("{other:?}"),
        }

        let mut extreme = Drag::new(
            Gesture::RateStretch {
                clip: c1,
                edge: Edge::Tail,
                from: 100,
                ripple: Ripple::Off,
            },
            pos2(200.0, 150.0),
        );
        let clamped = extreme.update(&ctx.project.open_sheet(), pos2(5000000.0, 150.0), t0, &ctx);
        match clamped.request {
            Some(Request::Edit(EditCommand::EditRateStretch(s))) => match s.to {
                TimeSpec::Frames(f) => assert!(f <= 1_000_000),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    }
}
