use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use vidcut_commands::{
    AnyTrackRef, ClipRef, CueRef, HolderRef, Request, StripRef, SubtitleTrackRef, TimelineRef,
    TrackOrBusRef, TrackOrVcaRef, TrackRef, TrimSide,
};
use vidcut_project::lookup;
use vidcut_project::model::{
    AnyTrackId, BusOrTrack, Clip, ClipId, Compound, Ease, Edge, GeneratorKind, KeyParam, KeyValue,
    MarkerId, Media, MediaId, PoolItemId, Project, SheetId, Strip, SubtitleTrackId, Timed,
    TrackId, TrackOrVca,
};
use vidcut_project::time::{DurationSpec, Keyword, RangeSpec, TimeSpec};

pub(crate) mod set;

pub fn describe(sheet_id: &SheetId, request: &Request, project: Option<&Project>) -> String {
    describe_at(sheet_id, request, project, None)
}

pub(crate) fn describe_at(
    sheet_id: &SheetId,
    request: &Request,
    project: Option<&Project>,
    playhead: Option<i64>,
) -> String {
    let d = Words { project, playhead };
    match request {
        Request::Project(cmd) => crate::editor::project::describe(&d, sheet_id, cmd, request),
        Request::Media(cmd) => crate::editor::media_cmd::describe(&d, sheet_id, cmd),
        Request::Timeline(cmd) => crate::editor::timeline::describe(&d, sheet_id, cmd),
        Request::Edit(cmd) => crate::editor::edit_cmd::describe(&d, sheet_id, cmd),
        Request::Picture(cmd) => crate::editor::picture::describe(&d, sheet_id, cmd),
        Request::Color(cmd) => crate::editor::color::describe(&d, sheet_id, cmd, request),
        Request::Sound(cmd) => crate::editor::sound::describe(&d, sheet_id, cmd),
        Request::Subtitles(cmd) => crate::editor::subtitles::describe(&d, sheet_id, cmd),
        Request::Window(cmd) => crate::editor::window::describe(&d, sheet_id, cmd),
        Request::Export(cmd) => crate::editor::export::describe(&d, sheet_id, cmd),
    }
}


pub(crate) fn fallback(request: &Request) -> String {
    let method = request.method();
    let p = compact_request(request);
    if p.is_empty() {
        method
    } else {
        format!("{method} {p}")
    }
}

pub(crate) fn compact_request(request: &Request) -> String {
    let Ok(Value::Object(mut m)) = serde_json::to_value(request) else {
        return String::new();
    };
    let Some(params) = m.remove("params") else {
        return String::new();
    };
    compact(&params)
}

fn compact(params: &Value) -> String {
    let Some(o) = params.as_object() else {
        return String::new();
    };
    o.iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| match v {
            Value::String(s) => format!("{k} {s}"),
            other => format!("{k} {other}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}


pub(crate) fn edit_side(side: Option<&TrimSide>) -> &'static str {
    match side {
        Some(TrimSide::Out) => "the Out of the edit",
        Some(TrimSide::In) => "the In of the edit",
        Some(TrimSide::Audio) => "the audio edit",
        _ => "the edit",
    }
}

pub(crate) fn ease_name(ease: vidcut_project::model::Ease) -> &'static str {
    match ease {
        vidcut_project::model::Ease::EaseIn => "Ease In",
        vidcut_project::model::Ease::EaseOut => "Ease Out",
        vidcut_project::model::Ease::EaseInOut => "Ease In and Out",
        vidcut_project::model::Ease::Linear => "Linear",
    }
}

pub(crate) fn key_param(param: KeyParam) -> String {
    match param {
        KeyParam::Effect(e) => serde_str(&e.value).replace('_', " "),
        other => serde_str(&other).replace('_', " "),
    }
}

pub(crate) fn key_value(param: KeyParam, v: &KeyValue) -> String {
    if param == KeyParam::Volume
        && let KeyValue::Scalar(n) = v
    {
        return db(*n);
    }
    match v {
        KeyValue::Scalar(n) => serde_json::json!(n).to_string(),
        KeyValue::Pair([x, y]) => {
            format!("[{},{}]", serde_json::json!(x), serde_json::json!(y))
        }
    }
}

pub(crate) fn key_change(
    param: KeyParam,
    value: Option<&KeyValue>,
    by: Option<&KeyValue>,
    ease: Option<Ease>,
    handles: bool,
) -> String {
    let mut parts = Vec::new();
    if let Some(v) = value {
        parts.push(key_value(param, v));
    }
    if let Some(b) = by {
        parts.push(format!("by {}", key_value(param, b)));
    }
    if let Some(e) = ease {
        parts.push(ease_name(e).to_string());
    }
    if handles {
        parts.push("the curve".into());
    }
    parts.join(", ")
}

pub(crate) fn serde_str<T: Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(Value::String(s)) => s,
        Ok(other) => other.to_string(),
        Err(_) => String::new(),
    }
}

pub(crate) fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

pub(crate) fn files(paths: &[std::path::PathBuf]) -> String {
    match paths.len() {
        0 => "?".into(),
        1..=3 => paths
            .iter()
            .map(|p| file_name(p))
            .collect::<Vec<_>>()
            .join(", "),
        n => format!("{n} files"),
    }
}

pub(crate) fn bin_name(bin: Option<&str>) -> String {
    match bin {
        Some("") | None => "Master".into(),
        Some(b) => b.to_string(),
    }
}

pub(crate) fn named(name: Option<&str>) -> String {
    match name {
        Some(n) if !n.is_empty() => format!(" \u{201c}{n}\u{201d}"),
        _ => String::new(),
    }
}

fn clip_of(r: &HolderRef) -> Option<ClipId> {
    match r {
        HolderRef::Clip(ClipRef::Id(id)) => Some(*id),
        _ => None,
    }
}

pub(crate) fn quoted(text: &str) -> String {
    let plain = vidcut_project::cue_text::plain(text).replace('\n', " ");
    let short: String = plain.chars().take(40).collect();
    if short.len() < plain.len() {
        format!("\u{201c}{}\u{2026}\u{201d}", short.trim_end())
    } else {
        format!("\u{201c}{short}\u{201d}")
    }
}

pub(crate) fn db(d: f64) -> String {
    format!("{d:+.1} dB")
}

pub(crate) fn frames(n: i64) -> String {
    if n.abs() == 1 {
        format!("{n} frame")
    } else {
        format!("{n} frames")
    }
}

pub(crate) fn param_title(param: vidcut_project::automation::Param) -> &'static str {
    match param {
        vidcut_project::automation::Param::Pan => "Pan",
        vidcut_project::automation::Param::Mute => "Mute",
        vidcut_project::automation::Param::Fader => "Fader",
    }
}

pub(crate) struct Words<'a> {
    pub(crate) project: Option<&'a Project>,
    playhead: Option<i64>,
}

impl Words<'_> {
    fn tc(&self, n: i64) -> String {
        match self.project {
            Some(p) => p.timecode(n),
            None => n.to_string(),
        }
    }

    fn raw_tc(&self, t: &TimeSpec) -> String {
        match t {
            TimeSpec::Keyword(Keyword::Playhead) => "the playhead".into(),
            other => other.to_string(),
        }
    }

    pub(crate) fn time(&self, sheet_id: &SheetId, t: Option<&TimeSpec>) -> String {
        let Some(t) = t else {
            return match (self.playhead, self.project) {
                (Some(f), Some(p)) => p.timecode(f),
                _ => "the playhead".into(),
            };
        };
        self.time_spec(sheet_id, t)
    }

    fn time_spec(&self, sheet_id: &SheetId, t: &TimeSpec) -> String {
        match (t, self.project) {
            (TimeSpec::Frames(f), Some(p)) => p.timecode(*f),
            (TimeSpec::Frames(f), None) => format!("{f}f"),
            (_, Some(p)) => p
                .time_context(sheet_id, self.playhead)
                .resolve(t)
                .map_or_else(|_| self.raw_tc(t), |f| p.timecode(f)),
            (_, None) => self.raw_tc(t),
        }
    }

    fn frame_time(&self, sheet_id: &SheetId, t: Option<&TimeSpec>) -> Option<i64> {
        let Some(t) = t else {
            return self.playhead;
        };
        match t {
            TimeSpec::Frames(f) => Some(*f),
            _ => self
                .project?
                .time_context(sheet_id, self.playhead)
                .resolve(t)
                .ok(),
        }
    }

    pub(crate) fn length(&self, sheet_id: &SheetId, t: &TimeSpec) -> String {
        let f = match (t, self.project) {
            (TimeSpec::Frames(n), _) => Some(*n),
            (_, Some(p)) => p.time_context(sheet_id, None).duration(t).ok(),
            (_, None) => None,
        };
        match (f, self.project) {
            (Some(f), Some(p)) => p.length_timecode(f),
            _ => t.to_string(),
        }
    }

    pub(crate) fn range(&self, sheet_id: &SheetId, r: Option<&RangeSpec>) -> String {
        match (r, self.project) {
            (Some(r), Some(p)) => p.time_context(sheet_id, None).range(r).map_or_else(
                |_| r.to_string(),
                |(a, b)| format!("{}\u{2013}{}", p.timecode(a), p.timecode(b)),
            ),
            (Some(r), None) => r.to_string(),
            (None, _) => "the timeline marks".into(),
        }
    }

    fn source_range(&self, media: Option<MediaId>, r: Option<&RangeSpec>) -> Option<String> {
        let r = r?;
        let p = self.project?;
        let m = p.media(media?)?;
        let (a, b) = crate::editor::media_context(p, m, None).range(r).ok()?;
        Some(format!(
            "{}\u{2013}{}",
            p.clip_timecode(m, a),
            p.clip_timecode(m, b)
        ))
    }

    pub(crate) fn media(&self, ids: &[MediaId]) -> String {
        if ids.is_empty() {
            return "?".into();
        }
        let name = |id: &MediaId| {
            self.project
                .and_then(|p| p.media(*id))
                .map(|m| m.name.clone())
                .unwrap_or_else(|| id.to_string())
        };
        match ids.len() {
            1..=3 => ids.iter().map(name).collect::<Vec<_>>().join(", "),
            n => format!("{} and {} more", name(&ids[0]), n - 1),
        }
    }

    pub(crate) fn pool_items(&self, ids: &[PoolItemId]) -> String {
        if ids.is_empty() {
            return "?".into();
        }
        let name = |id: &PoolItemId| match id {
            PoolItemId::Media(id) => self
                .project
                .and_then(|p| p.media(*id))
                .map(|m| m.name.clone())
                .unwrap_or_else(|| id.to_string()),
            PoolItemId::Timeline(id) => self
                .project
                .and_then(|p| p.find_timeline(*id))
                .map(|t| t.name.clone())
                .unwrap_or_else(|| id.to_string()),
        };
        match ids.len() {
            1..=3 => ids.iter().map(name).collect::<Vec<_>>().join(", "),
            n => format!("{} and {} more", name(&ids[0]), n - 1),
        }
    }

    pub(crate) fn media_or(&self, ids: &[MediaId], all: &str) -> String {
        if ids.is_empty() {
            all.into()
        } else {
            self.media(ids)
        }
    }

    pub(crate) fn flagged(
        &self,
        sheet_id: &SheetId,
        media: &[MediaId],
        clips: &[ClipRef],
    ) -> String {
        match media.is_empty() {
            true => self.clips(sheet_id, clips),
            false => self.media(media),
        }
    }

    fn track_id_place(&self, sheet_id: &SheetId, id: TrackId) -> String {
        self.project
            .and_then(|p| p.tracks(sheet_id).place_of(id))
            .unwrap_or_else(|| id.to_string())
    }

    fn subtitle_id_place(&self, sheet_id: &SheetId, id: SubtitleTrackId) -> String {
        self.project
            .and_then(|p| p.subtitles(sheet_id).iter().position(|t| t.id == id))
            .map_or_else(
                || id.to_string(),
                vidcut_project::model::SubtitleTrack::place,
            )
    }

    pub(crate) fn track_name(&self, sheet_id: &SheetId, r: &TrackRef) -> String {
        match r {
            TrackRef::Id(id) => self.track_id_place(sheet_id, *id),
            TrackRef::Slot(slot) => slot.to_string(),
            TrackRef::Name(name) => name.clone(),
        }
    }

    pub(crate) fn subtitle_name(&self, sheet_id: &SheetId, r: &SubtitleTrackRef) -> String {
        match r {
            SubtitleTrackRef::Id(id) => self.subtitle_id_place(sheet_id, *id),
            SubtitleTrackRef::Slot(slot) => slot.to_string(),
            SubtitleTrackRef::Name(name) => name.clone(),
        }
    }

    pub(crate) fn any_track_name(&self, sheet_id: &SheetId, r: &AnyTrackRef) -> String {
        match r {
            AnyTrackRef::Id(AnyTrackId::Track(id)) => self.track_id_place(sheet_id, *id),
            AnyTrackRef::Id(AnyTrackId::Subtitle(id)) => self.subtitle_id_place(sheet_id, *id),
            AnyTrackRef::Slot(slot) => slot.to_string(),
            AnyTrackRef::Name(name) => name.clone(),
        }
    }

    pub(crate) fn track_or_bus_name(&self, sheet_id: &SheetId, r: &TrackOrBusRef) -> String {
        match r {
            TrackOrBusRef::Id(BusOrTrack::Bus(id)) => id.to_string(),
            TrackOrBusRef::Id(BusOrTrack::Track(id)) => self.track_id_place(sheet_id, *id),
            TrackOrBusRef::Slot(slot) => slot.to_string(),
            TrackOrBusRef::Name(name) => name.clone(),
        }
    }

    pub(crate) fn track_or_vca_name(&self, sheet_id: &SheetId, r: &TrackOrVcaRef) -> String {
        match r {
            TrackOrVcaRef::Id(TrackOrVca::Track(id)) => self.track_id_place(sheet_id, *id),
            TrackOrVcaRef::Id(TrackOrVca::Vca(id)) => id.to_string(),
            TrackOrVcaRef::Slot(slot) => slot.to_string(),
            TrackOrVcaRef::Name(name) => name.clone(),
        }
    }

    pub(crate) fn strip_name(&self, sheet_id: &SheetId, r: &StripRef) -> String {
        match r {
            StripRef::Id(Strip::Track(id)) => self.track_id_place(sheet_id, *id),
            StripRef::Id(Strip::Bus(id)) => id.to_string(),
            StripRef::Id(Strip::Vca(id)) => id.to_string(),
            StripRef::Slot(slot) => slot.to_string(),
            StripRef::Name(name) => name.clone(),
        }
    }

    pub(crate) fn timeline(&self, ids: &[TimelineRef]) -> String {
        let name = |id: &TimelineRef| {
            (self.project)
                .and_then(|p| {
                    lookup::timelines::find(p, id)
                        .ok()
                        .and_then(|t| p.find_timeline(t).map(|t| t.name.clone()))
                })
                .unwrap_or_else(|| id.to_string())
        };
        match ids.len() {
            0 => "?".into(),
            1..=3 => ids.iter().map(name).collect::<Vec<_>>().join(", "),
            n => format!("{} and {} more", name(&ids[0]), n - 1),
        }
    }

    fn resolve_clips(&self, sheet_id: &SheetId, clips: &[ClipRef]) -> Vec<HolderRef> {
        clips
            .iter()
            .map(|r| match (self.project, r) {
                (Some(p), r @ ClipRef::At(_)) => HolderRef::Clip(
                    crate::editor::resolve_clip(p, sheet_id, r, None)
                        .map_or_else(|_| r.clone(), ClipRef::Id),
                ),
                (_, r) => HolderRef::Clip(r.clone()),
            })
            .collect()
    }

    fn resolve_holders(&self, sheet_id: &SheetId, holders: &[HolderRef]) -> Vec<HolderRef> {
        holders
            .iter()
            .map(|r| match (self.project, r) {
                (Some(p), HolderRef::Clip(r @ ClipRef::At(_))) => HolderRef::Clip(
                    crate::editor::resolve_clip(p, sheet_id, r, None)
                        .map_or_else(|_| r.clone(), ClipRef::Id),
                ),
                (_, r) => r.clone(),
            })
            .collect()
    }

    fn clip_list(&self, sheet_id: &SheetId, clips: &[ClipRef]) -> Vec<Timed<&Clip>> {
        let Some(p) = self.project else {
            return Vec::new();
        };
        self.resolve_clips(sheet_id, clips)
            .iter()
            .filter_map(|id| p.clip(sheet_id, clip_of(id)?))
            .collect()
    }

    fn clip_text(&self, sheet_id: &SheetId, r: &ClipRef) -> String {
        match r {
            ClipRef::Id(id) => id.to_string(),
            ClipRef::At(on) => format!("{}@{}", self.track_name(sheet_id, &on.track), on.at),
        }
    }

    fn cue_text(&self, sheet_id: &SheetId, r: &CueRef) -> String {
        match r {
            CueRef::Id(id) => id.to_string(),
            CueRef::At(on) => format!("{}@{}", self.subtitle_name(sheet_id, &on.track), on.at),
        }
    }

    fn holder_text(&self, sheet_id: &SheetId, id: &HolderRef) -> String {
        match id {
            HolderRef::Clip(r) => self.clip_text(sheet_id, r),
            HolderRef::Cue(r) => self.cue_text(sheet_id, r),
        }
    }

    fn clip_name(&self, sheet_id: &SheetId, id: &HolderRef) -> String {
        let Some(p) = self.project else {
            return self.holder_text(sheet_id, id);
        };
        let cue = match id {
            HolderRef::Cue(r) => crate::editor::resolve_cue(p, sheet_id, r, self.playhead)
                .ok()
                .and_then(|q| p.cue(sheet_id, q)),
            HolderRef::Clip(_) => None,
        };
        match clip_of(id).and_then(|c| p.any_clip(sheet_id, c)) {
            Some(c) => match (&c.name, &c.title()) {
                (Some(n), _) if !n.is_empty() => n.clone(),
                (_, Some(t)) => quoted(&t.label()),
                _ => p
                    .clip_name(&c)
                    .unwrap_or_else(|| self.holder_text(sheet_id, id)),
            },
            None => cue.map_or_else(
                || self.holder_text(sheet_id, id),
                |q| quoted(&vidcut_project::cue_text::plain(&q.text).replace('\n', " ")),
            ),
        }
    }

    fn names_of(&self, sheet_id: &SheetId, ids: &[HolderRef]) -> String {
        match ids {
            [] => "the selected clips".into(),
            [one] => self.clip_name(sheet_id, one),
            [a, b] if self.clip_name(sheet_id, a) != self.clip_name(sheet_id, b) => {
                format!(
                    "{} and {}",
                    self.clip_name(sheet_id, a),
                    self.clip_name(sheet_id, b)
                )
            }
            _ => format!("{} clips", ids.len()),
        }
    }

    pub(crate) fn clips(&self, sheet_id: &SheetId, clips: &[ClipRef]) -> String {
        self.names_of(sheet_id, &self.resolve_clips(sheet_id, clips))
    }

    pub(crate) fn holders(&self, sheet_id: &SheetId, holders: &[HolderRef]) -> String {
        self.names_of(sheet_id, &self.resolve_holders(sheet_id, holders))
    }

    pub(crate) fn place(
        &self,
        sheet_id: &SheetId,
        clips: &[ClipRef],
        edge: Option<Edge>,
    ) -> String {
        let ids = self.resolve_clips(sheet_id, clips);
        let (Some(p), [id]) = (self.project, ids.as_slice()) else {
            return String::new();
        };
        let Some((t, c)) = clip_of(id).and_then(|id| p.find_clip(sheet_id, id)) else {
            return String::new();
        };
        let clip = p.tracks(sheet_id).at(t).clips.at(c);
        let at = match edge {
            Some(Edge::Tail) => clip.end(),
            _ => clip.start,
        };
        format!(
            " at {} on {}",
            p.timecode(at),
            p.tracks(sheet_id).at(t).place()
        )
    }

    pub(crate) fn track_of(&self, sheet_id: &SheetId, clips: &[ClipRef]) -> Option<String> {
        let p = self.project?;
        let ids = self.resolve_clips(sheet_id, clips);
        let (t, _) = p.find_clip(sheet_id, clip_of(ids.first()?)?)?;
        Some(format!(" on {}", p.tracks(sheet_id).at(t).place()))
    }

    pub(crate) fn on_media(
        &self,
        sheet_id: &SheetId,
        media: Option<&Media>,
        t: &TimeSpec,
    ) -> String {
        let (Some(m), Some(p)) = (media, self.project) else {
            return self.time(sheet_id, Some(t));
        };
        match t {
            TimeSpec::Frames(f) => p.clip_timecode(m, *f),
            _ => crate::editor::media_context(p, m, None)
                .resolve(t)
                .map_or_else(|_| self.raw_tc(t), |f| p.clip_timecode(m, f)),
        }
    }

    pub(crate) fn on_media_opt(
        &self,
        sheet_id: &SheetId,
        media: Option<&Media>,
        t: Option<&TimeSpec>,
    ) -> String {
        match t {
            Some(t) => self.on_media(sheet_id, media, t),
            None => self.time(sheet_id, None),
        }
    }

    pub(crate) fn marker_media(&self, id: MarkerId) -> Option<&Media> {
        self.project?
            .media
            .iter()
            .find(|m| m.markers.iter().any(|k| k.id == id))
    }

    pub(crate) fn split(
        &self,
        sheet_id: &SheetId,
        at: Option<&vidcut_commands::OneOrMany<TimeSpec>>,
        clips: &[ClipRef],
    ) -> String {
        let at_list = at.map(|x| x.to_vec()).unwrap_or_default();
        let at_str = match at_list.as_slice() {
            [] => self.time(sheet_id, None),
            list => list
                .iter()
                .map(|t| self.time_spec(sheet_id, t))
                .collect::<Vec<_>>()
                .join(", "),
        };
        let only = self.resolve_clips(sheet_id, clips);
        let frames: Option<Vec<i64>> = match at_list.as_slice() {
            [] => self.frame_time(sheet_id, None).map(|f| vec![f]),
            list => list
                .iter()
                .map(|t| self.frame_time(sheet_id, Some(t)))
                .collect(),
        };
        let (Some(p), Some(frames)) = (self.project, frames) else {
            return match only.as_slice() {
                [] => format!("Split at {at_str}"),
                ids => format!("Split {} at {at_str}", self.names_of(sheet_id, ids)),
            };
        };
        let mut groups = std::collections::HashSet::new();
        let cut: Vec<(HolderRef, String)> = p
            .tracks(sheet_id)
            .iter()
            .filter(|t| !only.is_empty() || !t.locked)
            .flat_map(|t| t.every_clip().map(move |c| (c, t)))
            .filter(|(c, t)| match only.is_empty() {
                true => t.clip(c.id).is_some(),
                false => only.iter().any(|r| clip_of(r) == Some(c.id)),
            })
            .filter(|(c, _)| frames.iter().any(|&f| c.start < f && f < c.end()))
            .filter(|(c, _)| c.link.is_none_or(|l| groups.insert(l)))
            .map(|(c, t)| (HolderRef::Clip(ClipRef::Id(c.id)), t.place()))
            .collect();
        match cut.as_slice() {
            [] => format!("Split at {at_str}"),
            [(id, track)] => {
                format!(
                    "Split {} at {at_str} on {track}",
                    self.clip_name(sheet_id, id)
                )
            }
            _ => {
                let ids: Vec<HolderRef> = cut.iter().map(|(id, _)| id.clone()).collect();
                format!("Split {} at {at_str}", self.names_of(sheet_id, &ids))
            }
        }
    }

    pub(crate) fn pooled_compound(&self, q: &TimelineRef) -> Option<&Compound> {
        let p = self.project?;
        let id = vidcut_edit::ops::compound::pooled_id(p, q).ok()?;
        p.pooled_compound(id)
    }

    pub(crate) fn source_compound(&self, q: &TimelineRef) -> String {
        self.pooled_compound(q)
            .map_or_else(|| q.to_string(), |k| k.name.clone())
    }

    pub(crate) fn source_timeline(&self, q: &TimelineRef) -> String {
        self.project
            .and_then(|p| {
                lookup::timelines::find(p, q)
                    .ok()
                    .and_then(|id| p.find_timeline(id))
                    .or_else(|| match q {
                        TimelineRef::Name(name) => p
                            .timelines
                            .iter()
                            .find(|t| t.name.eq_ignore_ascii_case(name)),
                        TimelineRef::Id(_) => None,
                    })
            })
            .map_or_else(|| q.to_string(), |t| t.name.clone())
    }

    pub(crate) fn source_parts(
        &self,
        media: Option<MediaId>,
        compound: Option<&TimelineRef>,
        timeline: Option<&TimelineRef>,
        generator: Option<GeneratorKind>,
        adjustment: bool,
    ) -> String {
        if adjustment {
            return vidcut_project::model::Clip::ADJUSTMENT_CLIP.to_string();
        }
        if let Some(q) = timeline {
            return self.source_timeline(q);
        }
        if let Some(q) = compound {
            return self.source_compound(q);
        }
        let made = generator
            .and_then(|kind| vidcut_edit::ops::generators::made(kind, &Default::default()).ok());
        match made {
            Some(g) => vidcut_project::generators::name(&g).to_string(),
            None => self.media(&media.into_iter().collect::<Vec<_>>()),
        }
    }

    pub(crate) fn source(&self, sheet_id: &SheetId, s: &vidcut_commands::SourceParams) -> String {
        let what = if s.tape {
            "the Source Tape span".to_string()
        } else {
            let name = self.source_parts(
                s.media,
                s.compound.as_ref(),
                s.timeline.as_ref(),
                s.generator,
                s.adjustment,
            );
            let range = match (
                self.source_range(s.media, s.range.as_ref()),
                s.range.as_ref(),
            ) {
                (Some(r), _) => format!(" {r}"),
                (None, Some(r)) => format!(" {r}"),
                (None, None) => String::new(),
            };
            format!("{name}{range}")
        };
        let only = if s.audio_only {
            " (audio only)"
        } else if s.video_only {
            " (video only)"
        } else {
            ""
        };
        let on = s
            .track
            .as_ref()
            .map(|t| format!(" on {}", self.track_name(sheet_id, t)))
            .unwrap_or_default();
        format!("{what}{only}{on}")
    }

    pub(crate) fn in_out(
        &self,
        sheet_id: &SheetId,
        mark_in: Option<&TimeSpec>,
        out: Option<&TimeSpec>,
        duration: Option<&DurationSpec>,
    ) -> String {
        let part = |t: Option<&TimeSpec>, label: &str| {
            t.map(|t| format!("{label} {}", self.time(sheet_id, Some(t))))
        };
        let duration =
            duration.map(|d| format!("Duration {}", self.marked_duration(sheet_id, None, d)));
        let parts: Vec<String> = [part(mark_in, "In"), part(out, "Out"), duration]
            .into_iter()
            .flatten()
            .collect();
        if parts.is_empty() {
            "unchanged".into()
        } else {
            parts.join(", ")
        }
    }

    fn marked_duration(
        &self,
        sheet_id: &SheetId,
        media: Option<&Media>,
        d: &DurationSpec,
    ) -> String {
        let Some(p) = self.project else {
            return d.to_string();
        };
        let context = match media {
            Some(m) => crate::editor::media_context(p, m, None),
            None => p.time_context(sheet_id, None),
        };
        match context.duration(&d.0) {
            Ok(n) if d.0.is_relative() && n > 0 => format!("+{}", frames(n)),
            Ok(n) if d.0.is_relative() => frames(n),
            Ok(n) => match media {
                Some(m) => p.clip_timecode(m, n),
                None => p.length_timecode(n),
            },
            Err(_) => d.to_string(),
        }
    }

    pub(crate) fn by_spec(
        &self,
        sheet_id: &SheetId,
        by: Option<&TimeSpec>,
        to: Option<&TimeSpec>,
    ) -> String {
        let n = match by {
            Some(TimeSpec::Frames(n)) => match self.project {
                Some(p) => p
                    .time_context(sheet_id, None)
                    .duration(&TimeSpec::Frames(*n))
                    .ok(),
                None => return format!("by {}f", n),
            },
            Some(t) => match self.project {
                Some(p) => p.time_context(sheet_id, None).duration(t).ok(),
                None => return format!("by {t}"),
            },
            None => None,
        };
        match n {
            Some(n) if n > 0 => format!("by +{}", frames(n)),
            Some(n) => format!("by {}", frames(n)),
            None => format!("to {}", self.time(sheet_id, to)),
        }
    }

    pub(crate) fn by_i64(
        &self,
        sheet_id: &SheetId,
        by: Option<i64>,
        to: Option<&TimeSpec>,
    ) -> String {
        match by {
            Some(n) if n > 0 => format!("by +{}", frames(n)),
            Some(n) => format!("by {}", frames(n)),
            None => format!("to {}", self.time(sheet_id, to)),
        }
    }

    pub(crate) fn keyframes(
        &self,
        sheet_id: &SheetId,
        pick: &vidcut_commands::KeyframesPick,
    ) -> String {
        let f_len = pick.frames.as_ref().map_or(0, |f| f.to_vec().len());
        let at_vec = pick.at.as_ref().map(|a| a.to_vec()).unwrap_or_default();
        let a_len = at_vec.len();
        let name = key_param(pick.param);
        match (f_len + a_len, a_len) {
            (0, _) => format!("the {name} keyframes"),
            (1, 1) => format!(
                "the {name} keyframe at {}",
                self.time(sheet_id, at_vec.first())
            ),
            (1, _) => format!("a {name} keyframe"),
            (n, _) => format!("{n} {name} keyframes"),
        }
    }

    pub(crate) fn cues(&self, sheet_id: &SheetId, cues: &[CueRef]) -> String {
        let names: Vec<String> = cues
            .iter()
            .map(|r| {
                let cue = self.project.and_then(|p| {
                    let id = crate::editor::resolve_cue(p, sheet_id, r, self.playhead).ok()?;
                    p.cue(sheet_id, id)
                });
                match cue {
                    Some(c) => quoted(&c.text),
                    None => self.cue_text(sheet_id, r),
                }
            })
            .collect();
        match names.as_slice() {
            [] => "?".into(),
            [one] => one.clone(),
            [first, rest @ ..] => format!("{first} and {} more", rest.len()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::describe_at;
    use serde_json::json;
    use vidcut_commands::Request;
    use vidcut_project::model::{Project, Settings};

    fn req(method: &str, params: serde_json::Value) -> Request {
        Request::from_parts(method, Some(params)).unwrap()
    }

    #[test]
    fn media_marks_describe_names_timeline_target() {
        let mut p = Project::new(Settings::default());
        let tl = p.new_timeline("Source Cut".into(), String::new());
        let id = tl.id;
        p.add_timeline(tl);

        assert_eq!(
            describe_at(
                &p.open_sheet(),
                &req(
                    "media.marks.set",
                    json!({ "timeline": id, "in": "10f", "out": "40f" })
                ),
                Some(&p),
                None
            ),
            "Source marks of Source Cut: In none → 01:00:00:10, Out none → 01:00:01:10"
        );
        assert_eq!(
            describe_at(
                &p.open_sheet(),
                &req("media.marks.clear", json!({ "timeline": id })),
                Some(&p),
                None
            ),
            "Clear the source marks of Source Cut"
        );
    }

    #[test]
    fn grade_effect_requests_and_effects_palette_clear_describe_cleanly() {
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                &req("grade.effect.add", json!({ "clip": "c1", "kind": "glow" })),
                None,
                None
            ),
            "Add an effect to the grade of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                &req("grade.effect.set", json!({ "timeline": true })),
                None,
                None
            ),
            "Change an effect of the timeline grade"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                &req("grade.effect.key", json!({ "clip": "c1", "at": "0f" })),
                None,
                None
            ),
            "Change an effect keyframe of the grade of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                &req("grade.effect.reset", json!({ "clip": "c1" })),
                None,
                None
            ),
            "Reset an effect of the grade of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                &req("grade.effect.remove", json!({ "clip": "c1" })),
                None,
                None
            ),
            "Remove an effect from the grade of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                &req(
                    "grade.clear",
                    json!({ "clips": ["c1"], "palette": "effects" })
                ),
                None,
                None
            ),
            "Reset the effect of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                &req(
                    "grade.clear",
                    json!({ "timeline": true, "palette": "effects" })
                ),
                None,
                None
            ),
            "Reset the effect of the timeline grade"
        );
    }
}
