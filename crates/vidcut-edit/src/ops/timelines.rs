use serde_json::{Value, json};
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{TimelineFormat, TimelineNew, TimelineSet};
use vidcut_project::conform::Retimed;
use vidcut_project::lookup;
use vidcut_project::lookup::timelines::find;
use vidcut_project::model::{
    BusOrTrack, ClipId, CompoundTarget, Marks, Played, Project, RenderRange, Settings, TimelineId,
    TimelineRef, TimelineSettings, Track, TrackKind,
};
use vidcut_project::time::Rational;

pub fn chosen(p: &Project, timeline: Option<&TimelineRef>) -> Result<TimelineId> {
    match timeline {
        Some(t) => find(p, t),
        None => p
            .open_id()
            .ok_or_else(|| Error::not_found("no timeline is open")),
    }
}

pub fn free_name(p: &Project, name: &str, but: Option<TimelineId>) -> Result<()> {
    if name.trim().is_empty() {
        return Err(Error::usage("a timeline needs a name"));
    }
    let taken = (p.timelines.iter()).any(|t| t.name == name && Some(t.id) != but);
    match taken {
        true => Err(Error::invalid(format!("a timeline is named {name:?}"))),
        false => Ok(()),
    }
}

pub fn list(p: &Project) -> Value {
    let rows: Vec<Value> = (p.timeline_contents())
        .map(|(t, s)| {
            let f = t.format(&p.settings);
            let frames = s.end();
            let tc = vidcut_project::time::format_timecode(
                0,
                f.fps,
                t.sheet.start_tc,
                f.counts_drop_frame(),
            );
            let mut v = json!({
                "id": t.id,
                "name": t.name,
                "bin": t.bin,
                "start": tc,
                "fps": f.fps,
                "width": f.width,
                "height": f.height,
                "frames": frames,
            });
            if t.own.is_some() {
                v["own"] = json!(true);
            }
            if !t.render.is_entire() {
                v["render"] = json!(t.render);
            }
            if let Some(m) = t
                .monitor
                .as_ref()
                .and_then(|m| t.sheet.tracks.write_strip(m))
            {
                v["monitor"] = json!(m);
            }
            if t.automation {
                v["automation"] = json!(true);
            }
            if let Some(r) = &t.offline_ref {
                v["offline_ref"] = json!(r);
            }
            v
        })
        .collect();
    let mut out = json!({ "timelines": rows, "open": p.open_id(), "recent": p.recent });
    if !p.compound_path.is_empty() {
        out["compound_path"] = json!(super::compound::breadcrumbs(p));
    }
    out
}

fn own_of(base: TimelineSettings, f: &TimelineFormat) -> Result<TimelineSettings> {
    let mut own = base;
    if let Some(fps) = f.fps {
        own.fps = fps;
        own.drop_frame &= fps.has_drop_frame();
    }
    if f.width.is_some() || f.height.is_some() {
        own.set_size(f.width.unwrap_or(own.width), f.height.unwrap_or(own.height));
    }
    if let Some(d) = f.drop_frame {
        if d && !own.fps.has_drop_frame() {
            return Err(Error::invalid(format!(
                "drop-frame timecode is for 29.97, 59.94 and 119.88 fps, not {}",
                own.fps.decimal()
            )));
        }
        own.drop_frame = d;
    }
    if let Some(colors) = f.timeline_colors {
        own.timeline_colors = colors;
    }
    if let Some(colors) = f.output_colors {
        own.output_colors = colors;
    }
    if let Some(scaling) = f.scaling {
        own.scaling = scaling;
    }
    if let Some(filter) = f.resize_filter {
        own.resize_filter = filter;
    }
    Ok(own)
}

fn settings_with(p: &Project, f: TimelineSettings) -> Settings {
    Settings {
        fps: f.fps,
        width: f.width,
        height: f.height,
        drop_frame: f.drop_frame,
        timeline_colors: f.timeline_colors,
        output_colors: f.output_colors,
        scaling: f.scaling,
        resize_filter: f.resize_filter,
        ..p.settings.clone()
    }
}

pub fn new(p: &mut Project, n: &TimelineNew) -> Result<TimelineId> {
    let name = n.name.clone().unwrap_or_else(|| p.next_timeline_name());
    free_name(p, &name, None)?;
    let bin = n.bin.clone().unwrap_or_default();
    if !super::has_bin(p, &bin) {
        return Err(Error::not_found(format!(
            "no bin {bin:?}; add it with bins.add"
        )));
    }
    let video = n.video_tracks.unwrap_or(1);
    let audio = n.audio_tracks.unwrap_or(1);
    if !(1..=lookup::VIDEO_TRACKS).contains(&video) {
        return Err(Error::usage(format!(
            "video_tracks must be 1..{}",
            lookup::VIDEO_TRACKS
        )));
    }
    if audio > lookup::AUDIO_TRACKS {
        return Err(Error::usage(format!(
            "audio_tracks must be 0..{}",
            lookup::AUDIO_TRACKS
        )));
    }
    let own = match &n.own {
        Some(f) => Some(own_of(TimelineSettings::of(&p.settings), f)?),
        None => None,
    };
    let format = settings_with(p, own.unwrap_or_else(|| TimelineSettings::of(&p.settings)));
    let start = match &n.start_tc {
        Some(tc) => format.start_frames(tc)?,
        None => format.first_hour(),
    };
    super::compound::close_all(p)?;
    let mut t = p.new_timeline(name, bin);
    if let Some(f) = own {
        t.set_format(f);
    }
    t.sheet.start_tc = start;
    let id = t.id;
    p.add_timeline(t);
    let sheet_id = &SheetId::Timeline(id);
    for _ in 1..video {
        super::tracks::add_index(p, sheet_id, TrackKind::Video);
    }
    for _ in 0..audio {
        super::tracks::add_index(p, sheet_id, TrackKind::Audio);
    }
    if let Some(items) = n.clips.as_deref()
        && !items.is_empty()
    {
        let use_marks = n.use_marks.unwrap_or(true);
        for item in items {
            let src = source_for_new(p, sheet_id, item, use_marks)?;
            super::append_block(p, sheet_id, &[src], 0, true)?;
        }
    }
    Ok(id)
}

fn placed_whole(
    p: &Project,
    k: Played<'_>,
    span: (i64, i64),
    id: TimelineId,
) -> Result<super::Source> {
    if span.0 >= span.1 {
        return Err(Error::invalid(format!(
            "the In of {} is past its end",
            k.name()
        )));
    }
    let range = lookup::compound::host_span(p, k, span);
    if range.1 <= range.0 {
        return Err(Error::invalid(format!(
            "{} is shorter than one timeline frame",
            k.name()
        )));
    }
    Ok(super::Source {
        media: None,
        range,
        phase: 0.0,
        video_only: false,
        audio_only: false,
        track: None,
        generator: None,
        compound: Some(id),
        decompose: false,
        inner_tracks: std::collections::BTreeMap::new(),
        adjustment: false,
        sound_rows: std::collections::BTreeMap::new(),
        lead_sound: 0,
        fixed_tracks: false,
        backtime: false,
        parts: None,
    })
}

fn source_for_new(
    p: &Project,
    sheet_id: &SheetId,
    item: &vidcut_commands::TimelineSource,
    use_marks: bool,
) -> Result<super::Source> {
    let given = [
        item.media.is_some(),
        item.compound.is_some(),
        item.timeline.is_some(),
    ]
    .into_iter()
    .filter(|&g| g)
    .count();
    if given != 1 {
        return Err(Error::usage(
            "each clip in timeline.new needs exactly one of media, compound or timeline",
        ));
    }
    if let Some(query) = &item.timeline {
        let tid = super::nested::id_of(p, query)?;
        let k = p
            .played(tid)
            .ok_or_else(|| Error::not_found(format!("no timeline {query}")))?;
        let open = lookup::compound::open_ids(p);
        let seq = lookup::compound::open_sequence_ids(p);
        if p.open_id() == Some(tid) || lookup::compound::holds_compound(p, tid, &open, &seq) {
            return Err(Error::invalid(format!(
                "{} cannot go into this timeline",
                k.name()
            )));
        }
        let end = vidcut_project::nesting::end_of(k.contents().tracks);
        if end < 1 {
            return Err(Error::invalid(format!("{} is empty", k.name())));
        }
        let span = match use_marks {
            true => lookup::nested::span(k),
            false => (0, end),
        };
        return placed_whole(p, k, span, tid);
    }
    if let Some(query) = &item.compound {
        let cid = super::compound::pooled_id(p, query)?;
        super::compound::placeable(p, cid)?;
        let k = Played::Compound(p.pooled_compound(cid).expect("placeable finds it"));
        let span = match use_marks {
            true => lookup::compound::marked(p, sheet_id, k),
            false => (0, vidcut_project::nesting::length(p, sheet_id, k)),
        };
        return placed_whole(p, k, span, cid);
    }
    let m = (item.media.and_then(|id| p.pooled(id))).ok_or_else(|| {
        let id = item.media.map(|m| m.to_string()).unwrap_or_default();
        Error::not_found(format!("no media {id}"))
    })?;
    if m.subtitles.is_some() || m.font.is_some() || m.matte.is_some() {
        return Err(Error::invalid(format!(
            "{} cannot go on a video or audio track",
            m.name
        )));
    }
    let frames = p.clip_frames(m);
    let (marked, split) = if use_marks && !m.marks.is_empty() {
        let span = m.marks.span();
        let all = (span.mark_in.unwrap_or(0), span.mark_out.unwrap_or(frames));
        let split = m.marks.audio.map(|pair| {
            let v = (
                m.marks.mark_in.unwrap_or(0),
                m.marks.mark_out.unwrap_or(frames),
            );
            let a = (pair.mark_in.unwrap_or(0), pair.mark_out.unwrap_or(frames));
            (v, a)
        });
        (all, split)
    } else {
        ((0, frames), None)
    };
    let ((first, end), phase) = p.on_timeline(m, marked);
    if marked.1 > marked.0 && end <= first {
        return Err(Error::invalid(
            "the marked range is shorter than one timeline frame",
        ));
    }
    let limit = p.media_limit(m);
    let range = (first, end.min(limit));
    let on = |r: (i64, i64)| {
        let ((x, y), _) = p.on_timeline(m, r);
        (x, y.min(limit))
    };
    let parts = split.map(|(v, a)| super::parts::Parts {
        video: on(v),
        audio: on(a),
    });
    Ok(super::Source {
        media: Some(m.id),
        range,
        phase,
        video_only: false,
        audio_only: false,
        track: None,
        generator: None,
        compound: None,
        decompose: false,
        inner_tracks: std::collections::BTreeMap::new(),
        adjustment: false,
        sound_rows: std::collections::BTreeMap::new(),
        lead_sound: 0,
        fixed_tracks: false,
        backtime: false,
        parts,
    })
}

pub fn open(p: &mut Project, timeline: &TimelineRef) -> Result<TimelineId> {
    let id = find(p, timeline)?;
    open_id(p, id)?;
    Ok(id)
}

pub fn open_id(p: &mut Project, id: TimelineId) -> Result<()> {
    super::compound::close_all(p)?;
    p.open_timeline(id)
}

pub fn rename(p: &mut Project, timeline: &TimelineRef, name: &str) -> Result<()> {
    let id = find(p, timeline)?;
    free_name(p, name, Some(id))?;
    let t = p.timelines.iter_mut().find(|t| t.id == id).expect("found");
    t.name = name.to_string();
    Ok(())
}

pub(crate) fn copy_name(p: &Project, name: &str) -> String {
    let used = |n: &str| p.timelines.iter().any(|t| t.name == n);
    let first = format!("{name} copy");
    if !used(&first) {
        return first;
    }
    (1..)
        .map(|k| format!("{name} copy {k}"))
        .find(|n| !used(n))
        .expect("a free name")
}

pub fn duplicate(p: &mut Project, timeline: Option<&TimelineRef>) -> Result<TimelineId> {
    let id = chosen(p, timeline)?;
    super::compound::close_all(p)?;
    let source = p.whole_timeline(id).expect("found");
    let new_id = p.alloc_compound_id();
    let name = copy_name(p, &source.name);
    let mut copy = vidcut_project::model::Timeline {
        id: new_id,
        name,
        ..source
    };
    copy.sheet.marks = Marks::default();
    fresh_ids(p, &mut copy);
    p.add_timeline(copy);
    Ok(new_id)
}

fn fresh_ids(p: &mut Project, t: &mut vidcut_project::model::Timeline) {
    let track_ids = t.sheet.tracks.reallocate(|| p.alloc_track_id());
    let remap = |s: &mut BusOrTrack| {
        if let BusOrTrack::Track(id) = s
            && let Some(&new) = track_ids.get(id)
        {
            *id = new;
        }
    };
    for b in t.buses.iter_mut().flatten() {
        if let Some(s) = b
            .dynamics
            .as_mut()
            .and_then(|d| d.sidechain.source.as_mut())
        {
            remap(s);
        }
    }
    if let Some(m) = t.monitor.as_mut() {
        remap(m);
    }
    let mut clips = std::collections::HashMap::new();
    let mut tracks = std::mem::take(&mut t.sheet.tracks).into_vec();
    for c in tracks.iter_mut().flat_map(Track::every_clip_mut) {
        let id = p.alloc_clip_id();
        clips.insert(std::mem::replace(&mut c.id, id), id);
        c.rendered = false;
        for m in &mut c.markers {
            m.id = p.alloc_marker_id();
        }
    }
    t.sheet.tracks = tracks.into();
    let renamed = |id: &mut ClipId| {
        if let Some(&new) = clips.get(id) {
            *id = new;
        }
    };
    if let vidcut_project::model::ClipFilter::Selected { clips: picked } = &mut t.clip_filter {
        picked.iter_mut().for_each(renamed);
    }
    for track in t.sheet.tracks.heads_mut() {
        track.transitions.change(|list| {
            for x in list {
                x.id = p.alloc_transition_id();
                x.from.iter_mut().chain(x.to.iter_mut()).for_each(renamed);
            }
        });
    }
    super::motion::remap_follows_in_tracks(&mut t.sheet.tracks, t.grade.as_mut(), &clips);
    for m in &mut t.sheet.markers {
        m.id = p.alloc_marker_id();
    }
    for s in t.subtitles.iter_mut() {
        s.id = p.alloc_subtitle_track_id();
        for q in &mut s.cues {
            q.id = p.alloc_cue_id();
        }
    }
}

pub fn delete(p: &mut Project, timelines: &[TimelineRef]) -> Result<Vec<TimelineId>> {
    let ids: Vec<TimelineId> = timelines
        .iter()
        .map(|t| find(p, t))
        .collect::<Result<_>>()?;
    delete_ids(p, &ids)?;
    Ok(ids)
}

pub(crate) fn delete_ids(p: &mut Project, ids: &[TimelineId]) -> Result<()> {
    if !ids.is_empty() {
        super::compound::close_all(p)?;
    }
    super::nested::offline(p, ids);
    let open = p.open_id();
    let next = open.filter(|o| ids.contains(o)).and_then(|o| {
        let at = p.timelines.iter().position(|t| t.id == o)?;
        let left = |t: &&vidcut_project::model::Timeline| !ids.contains(&t.id);
        (p.timelines[..at].iter().rev().find(left))
            .or_else(|| p.timelines[at + 1..].iter().find(left))
            .map(|t| t.id)
    });
    p.timelines.retain(|t| !ids.contains(&t.id));
    p.recent.retain(|r| !ids.contains(r));
    if let Some(next) = next {
        p.recent.retain(|&r| r != next);
        p.recent.insert(0, next);
    }
    Ok(())
}

pub fn set(
    p: &mut Project,
    id: TimelineId,
    s: &TimelineSet,
    monitor: Option<BusOrTrack>,
    playhead: Option<i64>,
    now_ms: u64,
) -> Result<Option<Retimed>> {
    let t = p
        .whole_timeline(id)
        .ok_or_else(|| Error::not_found(format!("no timeline {id}")))?;
    let before = t.format(&p.settings);
    let mut own = match s.use_project {
        Some(true) => None,
        Some(false) => Some(before),
        None => t.own.map(|_| before),
    };
    if let Some(f) = &s.own {
        own = Some(own_of(own.unwrap_or(before), f)?);
    }
    let after = own.unwrap_or_else(|| TimelineSettings::of(&p.settings));
    let resolved = match &s.clip_filter {
        Some(f) => {
            let mut q = lookup::render::top(p);
            q.open_timeline(id)?;
            let r = super::clip_filter::resolve(&q, &q.open_sheet(), f, playhead, now_ms);
            super::clip_filter::check(&q, &r)?;
            Some(r)
        }
        None => None,
    };
    let monitor = match monitor {
        Some(m) => {
            let buses = t
                .buses
                .clone()
                .unwrap_or_else(|| vec![vidcut_project::model::Bus::first()]);
            let ok = match m {
                BusOrTrack::Bus(id) => vidcut_project::model::Bus::position(&buses, id).is_some(),
                BusOrTrack::Track(id) => t
                    .sheet
                    .tracks
                    .by_id(id)
                    .is_some_and(|tr| tr.kind == TrackKind::Audio && tr.monitor),
            };
            if !ok {
                return Err(Error::not_found(format!(
                    "no bus or monitored track {}",
                    m.place(&t.sheet.tracks)
                )));
            }
            Some(m)
        }
        None => None,
    };
    let span = match s.render {
        Some(RenderRange::Filtered) => {
            let filter = resolved.as_ref().unwrap_or(&t.clip_filter);
            let mut q = lookup::render::top(p);
            q.open_timeline(id)?;
            Some(super::clip_filter::span(
                &q,
                &q.open_sheet(),
                filter,
                now_ms,
            )?)
        }
        _ => None,
    };
    let offline_ref = match (s.offline_ref, s.offline_offset, s.offline_offset_locked) {
        (None, None, None) => None,
        (Some(None), Some(_), _) | (Some(None), _, Some(_)) => {
            return Err(Error::usage(
                "cannot set offline offset while unlinking offline_ref",
            ));
        }
        (Some(None), None, None) => Some(None),
        (media, offset, locked) => {
            let mut next = match media.flatten() {
                Some(id) => {
                    let m = p
                        .media(id)
                        .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
                    if m.removed {
                        return Err(Error::invalid(format!("media {id} is removed")));
                    }
                    if m.matte.is_some() || m.info.video.is_none() {
                        return Err(Error::invalid(format!(
                            "media {id} has no video for an offline reference clip"
                        )));
                    }
                    match t.offline_ref.as_ref().filter(|r| r.media == m.id) {
                        Some(same) => same.clone(),
                        None => vidcut_project::model::OfflineRef {
                            media: m.id,
                            offset: 0,
                            offset_locked: false,
                        },
                    }
                }
                None => t
                    .offline_ref
                    .clone()
                    .ok_or_else(|| Error::invalid("the timeline has no offline reference clip"))?,
            };
            if offset.is_some() && next.offset_locked && locked != Some(false) {
                return Err(Error::invalid("the offline reference offset is locked"));
            }
            if let Some(lock) = locked {
                next.offset_locked = lock;
            }
            Some(Some(next))
        }
    };
    let start = match &s.start_tc {
        Some(tc) => Some(settings_with(p, after).start_frames(tc)?),
        None => None,
    };
    let t = p.timelines.iter_mut().find(|t| t.id == id).expect("found");
    t.own = own.map(|f| f.canvas());
    if let Some(r) = s.render {
        t.render = r;
        if r.is_entire() {
            t.sheet.marks = Marks::default();
        }
    }
    if let Some((a, b)) = span {
        t.sheet.marks = Marks {
            mark_in: Some(a),
            mark_out: Some(b),
            audio: None,
        };
    }
    if let Some(f) = resolved {
        t.clip_filter = f;
    }
    if let Some(m) = monitor {
        t.monitor = (m.bus() != Some(vidcut_project::model::FIRST_BUS)).then_some(m);
    }
    if let Some(or) = offline_ref {
        t.offline_ref = or;
    }
    if t.clip_filter.is_all() && t.render == RenderRange::Filtered {
        t.render = RenderRange::InOut;
    }
    let out = vidcut_project::conform::retime(p, &[(id, after.fps, after.drop_frame)]);
    let t = p.timelines.iter_mut().find(|t| t.id == id).expect("found");
    if let Some(start) = start {
        t.sheet.start_tc = start;
    }
    if let (Some(off), Some(o)) = (s.offline_offset, t.offline_ref.as_mut()) {
        o.offset = off;
    }
    kept_open(p)?;
    Ok((after.fps != before.fps).then_some(out))
}

pub fn project_rate(p: &mut Project, fps: Rational) -> Result<Retimed> {
    let out = vidcut_project::conform::project(p, fps);
    kept_open(p)?;
    Ok(out)
}

fn kept_open(p: &mut Project) -> Result<()> {
    let host = p.open_id().map(SheetId::Timeline);
    let lost = match (host, p.compound_path.first().map(|c| c.target)) {
        (Some(host), Some(CompoundTarget::Clip { clip })) => p.tracks(&host).clip(clip).is_none(),
        _ => false,
    };
    match lost {
        true => super::compound::close_all(p),
        false => Ok(()),
    }
}

pub fn set_marks(
    p: &mut Project,
    id: TimelineId,
    part: Option<vidcut_project::model::MarkPart>,
    mark_in: Option<Option<i64>>,
    mark_out: Option<Option<i64>>,
) -> Result<Marks> {
    let (name, frames, held) = {
        let (t, sheet) = p
            .timeline_contents()
            .find(|(t, _)| t.id == id)
            .ok_or_else(|| Error::not_found(format!("no timeline {id}")))?;
        (
            t.name.clone(),
            vidcut_project::nesting::end_of(sheet.tracks),
            sheet.marks.clone(),
        )
    };
    let marks = super::merged_marks(&held, part, mark_in, mark_out, frames, &name)?;
    (p.timelines.iter_mut().find(|t| t.id == id))
        .expect("found above")
        .sheet
        .marks = marks.clone();
    Ok(marks)
}
