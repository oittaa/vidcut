pub mod attributes;
pub mod automation;
pub(crate) mod beside;
pub mod buses;
pub mod clip_filter;
pub(crate) mod clip_markers;
pub mod close_up;
pub mod color_groups;
pub mod comp;
pub mod compound;
pub mod effect;
pub mod fades;
pub mod filmstrip;
mod follow;
pub mod gallery;
pub mod generators;
pub mod grade;
pub mod grade_keys;
pub mod grade_masks;
pub mod grade_mattes;
pub mod grade_versions;
pub mod grade_windows;
pub mod group_versions;
pub(crate) mod implied;
pub mod index;
pub mod input_sizing;
pub mod inserts;
pub mod keyframes;
pub mod layers;
pub mod linked;
pub mod looks;
pub mod markers_pdf;
pub mod match_frame;
pub mod motion;
pub mod nested;
pub mod normalize;
pub mod parts;
pub mod picture;
pub mod plugins;
pub mod position_lock;
pub mod recording;
pub mod render;
mod repace;
pub mod ripple;
pub mod shared;
pub mod smart_switch;
mod source_overwrite;
pub mod speed;
pub mod subtitles;
mod tails;
pub mod takes;
pub mod timelines;
pub mod titles;
mod tracks;
mod transition;
pub mod vcas;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use vidcut_project::model::{PoolItemId, SheetId, Timed, TimelineId};

pub use close_up::close_up;
pub use source_overwrite::{Placed, SourceLining, source_overwrite};
pub(crate) use source_overwrite::{file_start_at, synced_at};
pub use tracks::{TrackProps, add_track, remove_track};
#[cfg(test)]
pub use tracks::{insert_at as insert_track_at, set_track};
pub(crate) use tracks::{move_track, retain_tracks, set_track_with};
pub use transition::{
    Made, dissolve, planned as dissolve_sides, room_at as dissolve_room, set_audio_transition,
    set_transition, sound_paired,
};
pub(crate) use transition::{cross_fade_joins, dissolve_clips, to_cut};

use follow::{Rider, Steps};
use repace::repace;
use tails::{Later, Tail, fit_in, gaps_across, tails_across, trim_tails};
use vidcut_base::error::{Error, Result};
use vidcut_commands::{KeyTiming, MoveMode};
use vidcut_project::clip_effects::{self, cut};
use vidcut_project::lookup;
use vidcut_project::lookup::{
    AUDIO_TRACKS, ClipSpans, ISOLATION, MARKER_COLORS, NewMarker, UpscaleSet, audio_edit,
    audio_moved, audio_roll_room, check_clip_color, check_duration, check_marker_color,
    check_pasted, check_trimmed, clean_keywords, edit_pair, first_start, gap_at, least_move,
    locate, main_index, mark_clip_span, mark_clip_span_on, media_of, merged, nearest_edit,
    new_marker, sound_clips, track_colors, unlocked,
};
use vidcut_project::model::{
    AlphaMode, Clip, ClipAudio, ClipId, ClipSource, ColorSpace, Edge, Generator, MarkPart, Marker,
    MarkerId, Media, MediaId, Project, Speed, Subclip, TrackClip, TrackFormat, TrackId, TrackKind,
    TrackMut, TrackSlot, TrackView, Tracks, block_clip,
};
use vidcut_project::renumber::{Moved, Stretched};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Source {
    pub media: Option<MediaId>,
    pub range: (i64, i64),
    pub phase: f64,
    pub video_only: bool,
    pub audio_only: bool,
    pub track: Option<TrackSlot>,
    pub generator: Option<Generator>,
    pub compound: Option<TimelineId>,
    pub decompose: bool,
    pub inner_tracks: BTreeMap<(TrackKind, usize), Option<usize>>,
    pub adjustment: bool,
    pub sound_rows: BTreeMap<usize, Option<usize>>,
    pub lead_sound: usize,
    pub fixed_tracks: bool,
    pub backtime: bool,
    pub parts: Option<parts::Parts>,
}

fn clip_index(t: TrackView<'_>, id: ClipId) -> usize {
    t.index_of(id).expect("clip present")
}

fn main_empty_from(p: &Project, sheet_id: &SheetId, t: i64) -> bool {
    p.tracks(sheet_id).at(main_index(p, sheet_id)).end() <= t
}

fn ripples(p: &Project, sheet_id: &SheetId, ti: usize, from: i64, ripple: Option<bool>) -> bool {
    ripple.unwrap_or(p.settings.ripple_on)
        && (ti == main_index(p, sheet_id) || main_empty_from(p, sheet_id, from))
}

fn right_link(p: &Project, sheet_id: &SheetId, ti: usize, link: u32, t: i64) -> u32 {
    let next = |at: vidcut_project::model::ClipAt| {
        let clips = p.tracks(sheet_id).at(at.track).clips;
        let (x, y) = (clips.at(at.clip), clips.get(at.clip + 1)?);
        let continues = (x.end() == t && y.start == t)
            && y.link.is_some_and(|l| l != link)
            && (&x.media(), &x.compound()) == (&y.media(), &y.compound())
            && (y.source_pos() - x.heard().sound_at(t as f64)).abs()
                <= vidcut_project::pace::TIME_EPS;
        Some((at.track, y.link.filter(|_| continues)?))
    };
    (p.tracks(sheet_id).linked_at(link))
        .filter(|at| at.layer == 0 && at.track != ti)
        .filter_map(next)
        .min()
        .map_or_else(|| p.free_link(sheet_id), |(_, link)| link)
}

fn split_at(p: &mut Project, sheet_id: &SheetId, ti: usize, t: i64) -> Option<ClipId> {
    let clips = p.tracks(sheet_id).at(ti).clips;
    let ci = clips.covering(t).filter(|&ci| clips.at(ci).start < t)?;
    Some(split_one(p, sheet_id, (ti, ci), t))
}

fn split_one(p: &mut Project, sheet_id: &SheetId, (ti, ci): (usize, usize), t: i64) -> ClipId {
    let new_id = p.alloc_clip_id();
    let link =
        (p.tracks(sheet_id).at(ti).clips[ci].link).map(|l| right_link(p, sheet_id, ti, l, t));
    let mut left = p.tracks_mut(sheet_id).clip_mut(ti, ci);
    let offset = t - left.start;
    let mut right = left.view().cloned();
    right.id = new_id;
    right.link = link;
    right.linked_at = link.and(right.linked_at);
    right.move_head(offset);
    left.duration = offset;
    let (l_lo, l_hi) = left.shown();
    let (r_lo, r_hi) = right.shown();
    left.markers.retain(|k| k.at >= l_lo && k.at < l_hi);
    right.markers.retain(|k| k.at >= r_lo && k.at < r_hi);
    let left_marker_ids: HashSet<MarkerId> = left.markers.iter().map(|k| k.id).collect();
    let dup_indices: Vec<usize> = right
        .markers
        .iter()
        .enumerate()
        .filter(|(_, k)| left_marker_ids.contains(&k.id))
        .map(|(i, _)| i)
        .collect();
    if let (Some(la), Some(ra)) = (left.audio.as_mut(), right.audio.as_mut()) {
        la.cut(false, true);
        ra.cut(true, false);
    }
    cut(&mut left.effects, false, true);
    cut(&mut right.effects, true, false);
    let left_id = left.id;
    drop(left);
    p.tracks_mut(sheet_id).clips_mut(ti).insert(ci + 1, right);
    let transitions = &mut p.tracks_mut(sheet_id).head_mut(ti).transitions;
    transitions.hand_over(left_id, new_id, false);
    if !dup_indices.is_empty() {
        let fresh: Vec<MarkerId> = (0..dup_indices.len())
            .map(|_| p.alloc_marker_id())
            .collect();
        let mut right = p.tracks_mut(sheet_id).clip_mut(ti, ci + 1);
        for (idx, id) in dup_indices.into_iter().zip(fresh) {
            right.markers[idx].id = id;
        }
    }
    motion::retarget_split(p, sheet_id, left_id, new_id, t);
    new_id
}

fn clear_range(p: &mut Project, sheet_id: &SheetId, ti: usize, a: i64, b: i64) {
    if a >= b {
        return;
    }
    let clips = p.tracks(sheet_id).at(ti).clips;
    let over = clips.under(b).filter(|c| c.start < b);
    let cut = over.and_then(|c| Some((c.start, c.link?)));
    let headed = over.filter(|c| a <= c.start).map(|c| c.id);
    split_at(p, sheet_id, ti, a);
    let rest = split_at(p, sheet_id, ti, b);
    let mut row = p.tracks_mut(sheet_id).clips_mut(ti);
    let gone = row.view().range(a, b);
    row.drain(gone);
    if let (Some(id), Some(rest)) = (headed, rest) {
        rename_clip(p.tracks_mut(sheet_id).track_mut(ti), rest, id);
    }
    if let Some((start, link)) = cut
        && let Some(ci) = p.tracks(sheet_id).at(ti).clip_at(b)
        && p.tracks(sheet_id).at(ti).clips.at(ci).start == b
    {
        let l = if start >= a {
            link
        } else {
            piece_link(p, sheet_id, ti, p.tracks(sheet_id).at(ti).clips.at(ci))
        };
        p.tracks_mut(sheet_id).clip_mut(ti, ci).link = Some(l);
    }
}

fn rename_clip(mut track: TrackMut<'_>, from: ClipId, to: ClipId) {
    if let Some(at) = track.view().index_of(from) {
        track.clips().edit(at).id = to;
    }
    track.transitions.hand_over(from, to, true);
}

fn piece_link(p: &Project, sheet_id: &SheetId, ti: usize, piece: Timed<&Clip>) -> u32 {
    let others = p
        .tracks(sheet_id)
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != ti);
    others
        .filter_map(|(_, t)| t.clips.starting(piece.start))
        .find(|y| {
            y.link.is_some()
                && (&y.media(), &y.compound()) == (&piece.media(), &piece.compound())
                && y.source_in == piece.source_in
        })
        .and_then(|y| y.link)
        .or(piece.link)
        .unwrap_or_else(|| p.free_link(sheet_id))
}

fn clear_tied(p: &mut Project, sheet_id: &SheetId, ti: usize, a: i64, b: i64) -> Result<()> {
    let hit = p.tracks(sheet_id).at(ti).clips.within(a, b);
    let hit: Vec<(ClipId, i64, i64)> = (hit.iter()).map(|c| (c.id, c.start, c.end())).collect();
    for (id, start, end) in hit {
        for (other, _) in linked::tied_to(p, sheet_id, id) {
            let tied = locate(p, sheet_id, other)?.0;
            unlocked(p, sheet_id, tied)?;
            clear_range(p, sheet_id, tied, a.max(start), b.min(end));
        }
    }
    Ok(())
}

fn shift_from(p: &mut Project, sheet_id: &SheetId, ti: usize, from: i64, d: i64) {
    p.tracks_mut(sheet_id).clips_mut(ti).shift_from(from, d);
    layers::shift(p, sheet_id, ti, from, d);
}

fn close_spans(p: &mut Project, sheet_id: &SheetId, ti: usize, spans: &[(i64, i64)]) -> Result<()> {
    let moves: Vec<(i64, i64)> = spans.iter().map(|&(a, b)| (b, a - b)).collect();
    p.tracks_mut(sheet_id).clips_mut(ti).shift_after(&moves);
    layers::close(p, sheet_id, ti, spans)
}

fn place(p: &mut Project, sheet_id: &SheetId, ti: usize, clip: Timed) {
    p.tracks_mut(sheet_id).clips_mut(ti).place(clip);
}

fn make_clip(p: &mut Project, src: &Source) -> Result<Timed> {
    if src.video_only && src.audio_only {
        return Err(Error::usage(
            "an edit can't be both Video Only and Audio Only",
        ));
    }
    if src.adjustment {
        if src.audio_only {
            return Err(Error::invalid("an adjustment clip has no audio"));
        }
        let (a, b) = src.range;
        if a < 0 || a >= b {
            return Err(Error::invalid(format!(
                "source range {a}..{b} of an adjustment clip is empty"
            )));
        }
        let id = p.alloc_clip_id();
        return Ok(block_clip(id, (0, b - a), ClipSource::Adjustment));
    }
    if let Some(generator) = &src.generator {
        if src.audio_only {
            return Err(Error::invalid("a generator has no audio"));
        }
        let (a, b) = src.range;
        if a < 0 || a >= b {
            return Err(Error::invalid(format!(
                "source range {a}..{b} of a generator is empty"
            )));
        }
        let id = p.alloc_clip_id();
        return Ok(block_clip(
            id,
            (0, b - a),
            ClipSource::Generator(generator.clone()),
        ));
    }
    if let Some(cid) = src.compound {
        return compound_clip(p, src, cid);
    }
    let media = media_of(p, src.media)?;
    if media.subtitles.is_some() {
        return Err(Error::invalid(format!(
            "{} is a subtitle file: put its cues on a subtitle track (subtitles.import with media)",
            media.id
        )));
    }
    if media.font.is_some() {
        return Err(Error::invalid(format!(
            "{} is a font file: use it in titles or subtitles",
            media.id
        )));
    }
    if media.matte.is_some() {
        return Err(Error::invalid(format!(
            "{} is a matte: a matte makes no clip",
            media.id
        )));
    }
    let video = media.info.video.is_some() && !src.audio_only;
    let audio = !media.info.audio.is_empty() && !src.video_only;
    if !video && !audio {
        return Err(Error::invalid(format!(
            "{} has no {}",
            media.id,
            if src.audio_only { "audio" } else { "video" }
        )));
    }
    let frames = p.media_limit(media);
    let (a, b) = src.range;
    if a < 0 || b > frames || a >= b {
        return Err(Error::invalid(format!(
            "source range {a}..{b} is outside {} (0..{frames} frames)",
            media.id
        )));
    }
    let sound = (audio && !video).then(|| lead_sound(media, src.lead_sound));
    let file = media.id;
    let id = p.alloc_clip_id();
    let mut c = Clip {
        duration: b - a,
        source_in: a,
        phase: src.phase,
        video,
        audio: sound,
        enabled: true,
        retime: vidcut_project::model::ClipRetime::Project,
        render_cache: vidcut_project::model::ClipCache::Auto,
        ..Clip::new(id, ClipSource::Media(file))
    };
    grade_versions::for_new_clip(p, &mut c);
    Ok(Timed { start: 0, clip: c })
}

fn lead_sound(m: &Media, k: usize) -> ClipAudio {
    m.info
        .sound_tracks()
        .get(k)
        .map_or_else(|| ClipAudio::of(0), ClipAudio::of_track)
}

fn compound_clip(p: &mut Project, src: &Source, cid: TimelineId) -> Result<Timed> {
    let k = p
        .source_compound(cid)
        .ok_or_else(|| Error::not_found(format!("no compound clip {cid}")))?;
    let video = !src.audio_only && (k.has_picture() || !k.has_sound());
    if !video && (src.video_only || !k.has_sound()) {
        return Err(Error::invalid(format!(
            "{} has no {}",
            k.name(),
            if src.audio_only { "audio" } else { "video" }
        )));
    }
    let frames = p.compound_frames(k);
    let multicam = k.multicam();
    let layout = (multicam && !video).then(|| crate::multicam::audio_layout(p, k));
    let lead = layout
        .as_ref()
        .and_then(|l| l.get(src.lead_sound).or_else(|| l.first()));
    let (a, b) = src.range;
    if a < 0 || b > frames || a >= b {
        return Err(Error::invalid(format!(
            "source range {a}..{b} is outside {} (0..{frames} frames)",
            k.name()
        )));
    }
    let angle = multicam.then(|| lead.and_then(|t| t.angle).unwrap_or(1));
    let played = ClipSource::Timeline { id: cid, angle };
    let mut c = block_clip(p.alloc_clip_id(), (0, b - a), played);
    c.source_in = a;
    c.video = video;
    c.audio = (!video).then(|| ClipAudio::of(0));
    if let Some(t) = lead {
        c.sound_channels = t.channels.clone();
    }
    Ok(c)
}

fn home(p: &mut Project, sheet_id: &SheetId, clips: &mut [Timed], src: &Source) -> Result<usize> {
    let had = p.tracks_of(sheet_id, TrackKind::Audio).len();
    let picture = clips.iter().any(|c| c.video);
    let ti = match src.track {
        Some(slot) => tracks::resolve(p, sheet_id, slot)?,
        None if picture => main_index(p, sheet_id),
        None => tracks::nth(p, sheet_id, TrackKind::Audio, 0),
    };
    let ti = match p.tracks(sheet_id).at(ti).kind {
        TrackKind::Video if !picture => tracks::nth(p, sheet_id, TrackKind::Audio, 0),
        _ => ti,
    };
    if p.tracks(sheet_id).at(ti).kind == TrackKind::Audio {
        for clip in clips.iter_mut().filter(|c| c.video) {
            if clip.is_adjustment() {
                return Err(Error::invalid(format!(
                    "an adjustment clip goes on a video track, not {}",
                    p.tracks(sheet_id).at(ti).place()
                )));
            }
            if clip.generator().is_some() {
                return Err(Error::invalid(format!(
                    "a generator goes on a video track, not {}",
                    p.tracks(sheet_id).at(ti).place()
                )));
            }
            let (what, sound) = match p.clip_played(clip) {
                Some(k) if k.multicam() => (
                    k.name().to_string(),
                    !crate::multicam::audio_layout(p, k).is_empty(),
                ),
                Some(k) => (k.name().to_string(), k.has_sound()),
                None => (
                    clip.media().map(|m| m.to_string()).unwrap_or_default(),
                    !src.video_only && p.clip_media(clip).is_some_and(|m| !m.info.audio.is_empty()),
                ),
            };
            if !sound {
                return Err(Error::invalid(format!(
                    "{what} has no audio for audio track {}",
                    p.tracks(sheet_id).at(ti).place()
                )));
            }
            clip.video = false;
            if let Some(k) = p.clip_played(clip).map(|k| k.owned(p)) {
                clip.audio = Some(ClipAudio::of(0));
                if k.multicam {
                    let layout = crate::multicam::audio_layout(p, &k);
                    if let Some(first) = layout.get(src.lead_sound).or_else(|| layout.first()) {
                        if let Some(a) = clip.angle_mut() {
                            *a = first.angle.or(Some(1));
                        }
                        clip.sound_channels = first.channels.clone();
                    }
                }
            } else {
                clip.audio = p.clip_media(clip).map(|m| lead_sound(m, src.lead_sound));
            }
        }
        if let Some(c) = clips.first() {
            let format = sound_format(p, c);
            type_new(p, sheet_id, ti, had, format);
        }
    }
    unlocked(p, sheet_id, ti)?;
    Ok(ti)
}

fn make_clips(p: &mut Project, srcs: &[Source]) -> Result<Vec<Timed>> {
    if srcs.is_empty() {
        return Err(Error::invalid("nothing to edit in"));
    }
    srcs.iter().map(|s| make_clip(p, s)).collect()
}

fn block_len(clips: &[Timed]) -> i64 {
    clips.iter().map(|c| c.duration).sum()
}

fn place_block(
    p: &mut Project,
    sheet_id: &SheetId,
    ti: usize,
    clips: Vec<Timed>,
    start: i64,
) -> Vec<ClipId> {
    let mut at = start;
    clips
        .into_iter()
        .map(|mut clip| {
            clip.start = at;
            at += clip.duration;
            let id = clip.id;
            place(p, sheet_id, ti, clip);
            id
        })
        .collect()
}

fn put(
    p: &mut Project,
    sheet_id: &SheetId,
    ti: usize,
    clips: Vec<Timed>,
    start: i64,
    src: &Source,
) -> Result<Vec<ClipId>> {
    if src.decompose {
        let mut at = start;
        let slot = p.tracks(sheet_id).at(ti).number() - 1;
        let blocks = clips
            .into_iter()
            .map(|mut clip| {
                clip.start = at;
                at += clip.duration;
                (slot, clip)
            })
            .collect();
        return compound::spread_blocks(p, sheet_id, blocks, src);
    }
    let ids = place_block(p, sheet_id, ti, clips, start);
    compound::landed(p, sheet_id, ids, src)
}

fn put_over(
    p: &mut Project,
    sheet_id: &SheetId,
    ti: usize,
    clips: Vec<Timed>,
    start: i64,
    src: &Source,
) -> Result<Vec<ClipId>> {
    if !src.decompose {
        clear_range(p, sheet_id, ti, start, start + block_len(&clips));
    }
    put(p, sheet_id, ti, clips, start, src)
}

pub(crate) fn ensure_sound_number(
    p: &mut Project,
    sheet_id: &SheetId,
    n: usize,
    format: TrackFormat,
) -> Result<usize> {
    if !(1..=AUDIO_TRACKS as usize).contains(&n) {
        return Err(Error::usage(format!(
            "{:?} is not a track (V1, A2…)",
            format!("A{n}")
        )));
    }
    let had = p.tracks_of(sheet_id, TrackKind::Audio).len();
    let ti = tracks::nth(p, sheet_id, TrackKind::Audio, n - 1);
    type_new(p, sheet_id, ti, had, format);
    Ok(ti)
}

fn type_new(p: &mut Project, sheet_id: &SheetId, ti: usize, had: usize, format: TrackFormat) {
    if p.tracks(sheet_id).at(ti).kind == TrackKind::Audio
        && p.tracks(sheet_id).at(ti).number() > had.max(1)
    {
        p.tracks_mut(sheet_id).head_mut(ti).format = format;
    }
}

fn new_sound_track(p: &mut Project, sheet_id: &SheetId, c: &Clip) -> usize {
    let had = p.tracks_of(sheet_id, TrackKind::Audio).len();
    let ti = tracks::nth(p, sheet_id, TrackKind::Audio, had);
    let format = sound_format(p, c);
    type_new(p, sheet_id, ti, had, format);
    ti
}

pub(crate) fn sound_format(p: &Project, c: &Clip) -> TrackFormat {
    if let Some(k) = p.clip_played(c).filter(|k| k.multicam()) {
        let layout = crate::multicam::audio_layout(p, k);
        return layout
            .iter()
            .find(|t| {
                !c.sound_channels.is_empty()
                    && t.channels == c.sound_channels
                    && (t.angle.is_none() || t.angle == c.angle())
            })
            .or_else(|| layout.first())
            .map_or(TrackFormat::Stereo, |t| t.format);
    }
    match (c.audio.as_ref(), p.clip_media(c)) {
        (Some(a), Some(m)) => TrackFormat::of_stream(m.info.heard(a).len() as u16),
        _ => TrackFormat::Stereo,
    }
}

pub(crate) fn ensure_track(p: &mut Project, sheet_id: &SheetId, slot: TrackSlot) -> usize {
    tracks::nth(p, sheet_id, slot.kind, slot.index())
}

fn is_main(p: &Project, sheet_id: &SheetId, ti: usize) -> bool {
    ti == main_index(p, sheet_id)
}

fn above_main_row(p: &mut Project, sheet_id: &SheetId) -> usize {
    let main = main_index(p, sheet_id);
    let row = (p.tracks_of(sheet_id, TrackKind::Audio).into_iter()).rposition(|ti| {
        p.tracks(sheet_id)
            .at(main)
            .linked_with(&p.tracks(sheet_id).at(ti))
    });
    tracks::nth(p, sheet_id, TrackKind::Audio, row.map_or(1, |k| k + 1))
}

pub(crate) fn append_block(
    p: &mut Project,
    sheet_id: &SheetId,
    srcs: &[Source],
    lead: i64,
    across: bool,
) -> Result<Vec<ClipId>> {
    let mut clips = make_clips(p, srcs)?;
    let (ti, end) = if srcs[0].track.is_none() && !clips.iter().any(|c| c.video) {
        let had = p.tracks_of(sheet_id, TrackKind::Audio).len();
        let ti = above_main_row(p, sheet_id);
        let format = sound_format(p, &clips[0]);
        type_new(p, sheet_id, ti, had, format);
        unlocked(p, sheet_id, ti)?;
        (ti, p.end(sheet_id))
    } else {
        let ti = home(p, sheet_id, &mut clips, &srcs[0])?;
        let end = match across {
            true => p.end(sheet_id),
            false => p.tracks(sheet_id).at(ti).end(),
        };
        (ti, end)
    };
    let start = end + lead.max(0);
    if srcs[0].decompose {
        return put(p, sheet_id, ti, clips, start, &srcs[0]);
    }
    let ids = place_block(p, sheet_id, ti, clips, start);
    linked::with_sound_around(p, sheet_id, ids, &srcs[0])
}

pub(crate) fn smart_insert_block(
    p: &mut Project,
    sheet_id: &SheetId,
    srcs: &[Source],
    playhead: i64,
    lead: i64,
) -> Result<Vec<ClipId>> {
    let at = nearest_edit(p, sheet_id, playhead);
    insert_at_block(p, sheet_id, srcs, at, lead, false)
}

pub(crate) fn insert_at_block(
    p: &mut Project,
    sheet_id: &SheetId,
    srcs: &[Source],
    at: i64,
    lead: i64,
    gap: bool,
) -> Result<Vec<ClipId>> {
    if at < 0 {
        return Err(Error::invalid("insert position before 0"));
    }
    let mut clips = make_clips(p, srcs)?;
    let ti = home(p, sheet_id, &mut clips, &srcs[0])?;
    let lead = lead.max(0);
    let len = block_len(&clips);
    if !is_main(p, sheet_id, ti) {
        return put_over(p, sheet_id, ti, clips, at + lead, &srcs[0]);
    }
    linked::split_main(p, sheet_id, at, &[]);
    let at = if p.settings.ripple_on && !gap {
        at.min(p.tracks(sheet_id).at(ti).end())
    } else {
        at
    };
    split_at(p, sheet_id, ti, at);
    follow::ripple(p, sheet_id, &[(at, lead + len)]);
    let ids = place_block(p, sheet_id, ti, clips, at + lead);
    compound::landed(p, sheet_id, ids, &srcs[0])
}

pub(crate) fn insert_across(
    p: &mut Project,
    sheet_id: &SheetId,
    srcs: &[Source],
    at: i64,
) -> Result<Vec<ClipId>> {
    if at < 0 {
        return Err(Error::invalid("insert position before 0"));
    }
    let mut clips = make_clips(p, srcs)?;
    let ti = home(p, sheet_id, &mut clips, &srcs[0])?;
    let mut probe = p.clone();
    let takes: Vec<TrackId> = put(&mut probe, sheet_id, ti, clips.clone(), at, &srcs[0])?
        .iter()
        .filter_map(|&id| probe.find_clip(sheet_id, id))
        .map(|(t, _)| probe.tracks(sheet_id).at(t).id)
        .collect();
    open_all(p, sheet_id, at, block_len(&clips), |t| {
        takes.contains(&t.id) || t.sync_lock || t.auto_select
    });
    put(p, sheet_id, ti, clips, at, &srcs[0])
}

fn open_all(
    p: &mut Project,
    sheet_id: &SheetId,
    at: i64,
    len: i64,
    joins: impl Fn(TrackView<'_>) -> bool,
) {
    let joined: Vec<usize> = (0..p.tracks(sheet_id).len())
        .filter(|&ti| !p.tracks(sheet_id).at(ti).locked && joins(p.tracks(sheet_id).at(ti)))
        .collect();
    for &ti in &joined {
        split_at(p, sheet_id, ti, at);
    }
    for ti in joined {
        shift_from(p, sheet_id, ti, at, len);
    }
    subtitles::remap(p, sheet_id, |x| Some(if x >= at { x + len } else { x }));
}

pub(crate) fn marked_start(
    p: &Project,
    sheet_id: &SheetId,
    srcs: &[Source],
    at: i64,
    lead: Option<i64>,
) -> (i64, Vec<Source>) {
    let len: i64 = srcs.iter().map(|s| s.range.1 - s.range.0).sum();
    let gap = lead.unwrap_or(0).max(0);
    let backtime = srcs.first().is_some_and(|s| s.backtime);
    match (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out) {
        (Some(i), Some(o)) if lead.is_none() && backtime => {
            let srcs = fit_back(srcs, o - i);
            (
                o - srcs.iter().map(|s| s.range.1 - s.range.0).sum::<i64>(),
                srcs,
            )
        }
        (Some(i), Some(o)) if lead.is_none() => (i, fit_to(srcs, o - i)),
        (Some(i), _) => (i + gap, srcs.to_vec()),
        (None, Some(o)) => (o - len, srcs.to_vec()),
        (None, None) => (at + gap, srcs.to_vec()),
    }
}

fn fit_to(srcs: &[Source], len: i64) -> Vec<Source> {
    let mut out: Vec<Source> = Vec::new();
    let mut left = len;
    for s in srcs {
        if left <= 0 {
            break;
        }
        let mut s = s.clone();
        s.range.1 = s.range.1.min(s.range.0 + left);
        left -= s.range.1 - s.range.0;
        out.push(s);
    }
    out
}

fn fit_back(srcs: &[Source], len: i64) -> Vec<Source> {
    let mut out: Vec<Source> = Vec::new();
    let mut left = len;
    for s in srcs.iter().rev() {
        if left <= 0 {
            break;
        }
        let mut s = s.clone();
        s.range.0 = s.range.0.max(s.range.1 - left);
        left -= s.range.1 - s.range.0;
        out.insert(0, s);
    }
    out
}

pub(crate) fn fit_to_fill_block(
    p: &mut Project,
    sheet_id: &SheetId,
    srcs: &[Source],
    at: i64,
) -> Result<Vec<ClipId>> {
    let srcs: Vec<Source> = srcs
        .iter()
        .map(|s| Source {
            decompose: false,
            ..s.clone()
        })
        .collect();
    let mut clips = make_clips(p, &srcs)?;
    let ti = home(p, sheet_id, &mut clips, &srcs[0])?;
    let (a, b) = match (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out) {
        (Some(i), Some(o)) if i < o => (i, o),
        _ => fill_range(p.tracks(sheet_id).at(ti), at)?,
    };
    let total = block_len(&clips);
    let speed = total as f64 / (b - a) as f64;
    if !Speed::RANGE.contains(&speed) {
        return Err(Error::invalid(format!(
            "the fill needs {}%, out of 0.01% to 100000%",
            Speed::percent(speed)
        )));
    }
    let mut done = 0;
    let mut start = 0;
    for c in &mut clips {
        done += c.duration;
        let end = (done as f64 / speed).round() as i64;
        if c.takes_speed() && speed != 1.0 {
            c.speed = Some(Speed::constant(speed));
        }
        c.duration = end - start;
        start = end;
    }
    clips.retain(|c| c.duration > 0);
    put_over(p, sheet_id, ti, clips, a, &srcs[0])
}

fn fill_range(t: TrackView<'_>, at: i64) -> Result<(i64, i64)> {
    if at < 0 {
        return Err(Error::invalid("the playhead is before 0"));
    }
    if let Some(ci) = t.clip_at(at) {
        return Ok((t.clips.at(ci).start, t.clips.at(ci).end()));
    }
    let (a, b) = gap_around(t, at);
    a.zip(b).ok_or_else(|| {
        Error::invalid(format!(
            "no clip or gap on {} under the playhead to fill",
            t.place()
        ))
    })
}

pub(crate) fn overwrite_block(
    p: &mut Project,
    sheet_id: &SheetId,
    srcs: &[Source],
    at: i64,
) -> Result<Vec<ClipId>> {
    let (start, srcs) = marked_start(p, sheet_id, srcs, at, None);
    if start < 0 {
        return Err(Error::invalid("overwrite would start before 0"));
    }
    let mut clips = make_clips(p, &srcs)?;
    let ti = home(p, sheet_id, &mut clips, &srcs[0])?;
    put_over(p, sheet_id, ti, clips, start, &srcs[0])
}

pub fn replace_clip(
    p: &mut Project,
    sheet_id: &SheetId,
    src: &Source,
    at: i64,
    aligned: i64,
) -> Result<Vec<ClipId>> {
    let (lo, hi) = src.range;
    let mut probe = make_clips(p, std::slice::from_ref(src))?;
    let ti = home(p, sheet_id, &mut probe, src)?;
    let t = &p.tracks(sheet_id).at(ti);
    let (a, b) = match (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out) {
        (Some(i), Some(o)) => (Some(i), Some(o)),
        _ => match t.clip_at(at) {
            Some(ci) => (Some(t.clips.at(ci).start), Some(t.clips.at(ci).end())),
            None => gap_around(*t, at),
        },
    };
    let first = a.map_or(lo, |a| (aligned - (at - a)).max(lo));
    let last = b.map_or(hi, |b| (aligned + (b - at)).min(hi));
    if last <= first {
        return Err(Error::invalid("the media has no frames for the range"));
    }
    let left_out = (src.media.and_then(|id| p.media(id)))
        .map(|m| p.left_out_frames(m, src.phase))
        .unwrap_or_default();
    let kept: Vec<Source> = vidcut_project::model::uncovered(first, last, &left_out)
        .into_iter()
        .map(|range| Source {
            range,
            ..src.clone()
        })
        .collect();
    if kept.is_empty() {
        return Err(Error::invalid(
            "every frame of the range is left out (media.leave_out)",
        ));
    }
    *p.marks_mut(sheet_id) = Default::default();
    overwrite_block(p, sheet_id, &kept, at - (aligned - first))
}

fn gap_around(t: TrackView<'_>, at: i64) -> (Option<i64>, Option<i64>) {
    let ended = t.clips.partition_point(|c| c.end() <= at);
    let before = (ended.checked_sub(1)).and_then(|i| Some(t.clips.placed_at(i)?.end()));
    let after = t.clips.partition_point(|c| c.start <= at);
    let after = t.clips.placed_at(after).map(|c| c.start);
    (before.or(after.map(|_| 0)), after)
}

pub(crate) fn ripple_overwrite_block(
    p: &mut Project,
    sheet_id: &SheetId,
    srcs: &[Source],
    at: i64,
    lead: i64,
) -> Result<Vec<ClipId>> {
    let lead = lead.max(0);
    let mut clips = make_clips(p, srcs)?;
    let ti = home(p, sheet_id, &mut clips, &srcs[0])?;
    let (a, b) = match (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out) {
        (Some(i), Some(o)) => (i, o),
        _ => {
            let t = &p.tracks(sheet_id).at(ti);
            let ci = t.clip_at(at).ok_or_else(|| {
                Error::invalid(format!(
                    "no clip on {} under the playhead to replace",
                    t.place()
                ))
            })?;
            (t.clips.at(ci).start, t.clips.at(ci).end())
        }
    };
    let len = block_len(&clips);
    if !is_main(p, sheet_id, ti) {
        let reach = match srcs[0].decompose {
            true => b,
            false => b.max(a + lead + len),
        };
        clear_tied(p, sheet_id, ti, a, reach)?;
        clear_range(p, sheet_id, ti, a, reach);
        return put(p, sheet_id, ti, clips, a + lead, &srcs[0]);
    }
    let by = lead + len - (b - a);
    clear_tied(p, sheet_id, ti, a, b)?;
    clear_range(p, sheet_id, ti, a, b);
    follow::replace_to(p, sheet_id, b, by);
    shift_from(p, sheet_id, ti, b, by);
    let ids = place_block(p, sheet_id, ti, clips, a + lead);
    compound::landed(p, sheet_id, ids, &srcs[0])
}

fn busy(t: TrackView<'_>, start: i64, end: i64) -> bool {
    t.clips.any_within(start, end)
}

fn track_above(p: &mut Project, sheet_id: &SheetId, start: i64, end: i64) -> usize {
    let video = p.tracks_of(sheet_id, TrackKind::Video);
    let top = video
        .iter()
        .rposition(|&i| busy(p.tracks(sheet_id).at(i), start, end));
    tracks::nth(p, sheet_id, TrackKind::Video, top.map_or(0, |k| k + 1))
}

pub(crate) fn place_on_top_block(
    p: &mut Project,
    sheet_id: &SheetId,
    srcs: &[Source],
    playhead: i64,
    lead: Option<i64>,
    to_edit: bool,
) -> Result<(Vec<ClipId>, String)> {
    let marked = p.marks(sheet_id).mark_in.is_some() || p.marks(sheet_id).mark_out.is_some();
    let edit = nearest_edit(p, sheet_id, playhead);
    let at = if to_edit && !marked && (edit - playhead).abs() <= 5 {
        edit
    } else {
        playhead
    };
    let (start, srcs) = marked_start(p, sheet_id, srcs, at, lead);
    if start < 0 {
        return Err(Error::invalid("the clip would start before 0"));
    }
    let clips = make_clips(p, &srcs)?;
    let end = start + block_len(&clips);
    let ti = if clips.iter().any(|c| c.video) {
        let ti = track_above(p, sheet_id, start, end);
        match is_main(p, sheet_id, ti) && !p.tracks(sheet_id).at(ti).clips.is_empty() {
            true => tracks::nth(p, sheet_id, TrackKind::Video, 1),
            false => ti,
        }
    } else {
        new_sound_track(p, sheet_id, &clips[0])
    };
    unlocked(p, sheet_id, ti)?;
    let track = p.tracks(sheet_id).at(ti).place();
    Ok((put_over(p, sheet_id, ti, clips, start, &srcs[0])?, track))
}

pub fn split(
    p: &mut Project,
    sheet_id: &SheetId,
    at: &[i64],
    selected: &[ClipId],
) -> Result<Vec<ClipId>> {
    let selected: HashSet<ClipId> = lookup::linked::with_ties(p, sheet_id, selected)
        .into_iter()
        .collect();
    for &id in &selected {
        locate(p, sheet_id, id)?;
    }
    let mut created = Vec::new();
    let mut points: Vec<i64> = at.to_vec();
    points.sort_unstable();
    points.dedup();
    for t in points {
        let covering: Vec<(usize, ClipId)> = (0..p.tracks(sheet_id).len())
            .filter(|&ti| !p.tracks(sheet_id).at(ti).locked)
            .filter_map(|ti| {
                let c = p
                    .tracks(sheet_id)
                    .at(ti)
                    .clips
                    .under(t)
                    .filter(|c| c.start < t)?;
                Some((ti, c.id))
            })
            .collect();
        let chosen: Vec<&(usize, ClipId)> = covering
            .iter()
            .filter(|(_, id)| selected.contains(id))
            .collect();
        let targets: Vec<usize> = if chosen.is_empty() {
            covering.iter().map(|(ti, _)| *ti).collect()
        } else {
            chosen.iter().map(|(ti, _)| *ti).collect()
        };
        for ti in targets {
            if let Some(id) = split_at(p, sheet_id, ti, t) {
                created.push(id);
            }
        }
    }
    if created.is_empty() {
        return Err(Error::invalid(
            "nothing to split: no clip strictly covers the split point",
        ));
    }
    Ok(created)
}

pub(crate) fn joined(t: TrackView<'_>, a: Timed<&Clip>, b: Timed<&Clip>) -> Option<Timed> {
    let between =
        |x: &vidcut_project::model::Transition| x.from == Some(a.id) && x.to == Some(b.id);
    if a.end() != b.start || t.transitions.on(a.id).any(between) {
        return None;
    }
    let effects = clip_effects::join(&a.effects, &b.effects)?;
    let sound = match (&a.audio, &b.audio) {
        (Some(x), Some(y)) if x.fade_out.is_none() && y.fade_in.is_none() => {
            Some(clip_effects::join(&x.effects, &y.effects)?)
        }
        (None, None) => None,
        _ => return None,
    };
    let mut whole = a.cloned();
    whole.duration += b.duration;
    let mut rest = whole.clone();
    rest.move_head(a.duration);
    rest.id = b.id;
    rest.link = b.link;
    rest.linked_at = b.linked_at;
    rest.effects.clone_from(&b.effects);
    if let (Some(r), Some(y)) = (rest.audio.as_mut(), &b.audio) {
        r.effects.clone_from(&y.effects);
        r.fade_in = y.fade_in;
        r.fade_out = y.fade_out;
    }
    if (rest.source_pos() - b.source_pos()).abs() <= vidcut_project::pace::TIME_EPS {
        rest.source_in = b.source_in;
        rest.phase = b.phase;
    }
    if rest.view() != b {
        return None;
    }
    whole.effects = effects;
    if let (Some(w), Some(e)) = (whole.audio.as_mut(), sound) {
        w.effects = e;
        w.fade_out = b.audio.as_ref().and_then(|y| y.fade_out);
    }
    Some(whole)
}

pub fn join(
    p: &mut Project,
    sheet_id: &SheetId,
    at: Option<i64>,
    selected: &[ClipId],
) -> Result<Vec<ClipId>> {
    for &id in selected {
        locate(p, sheet_id, id)?;
    }
    let joins = |ti: usize, ci: usize| {
        let t = p.tracks(sheet_id).at(ti);
        let (a, b) = (t.clips.get(ci)?, t.clips.get(ci + 1)?);
        joined(t, a, b)?;
        Some((ti, a.id, b.id, b.start))
    };
    let open = |ti: &usize| !p.tracks(sheet_id).at(*ti).locked;
    let named: HashSet<ClipId> = selected.iter().copied().collect();
    let has = |id: ClipId| named.contains(&id);
    let mut places: Vec<(usize, usize)> = selected
        .iter()
        .filter_map(|&id| p.find_clip(sheet_id, id))
        .collect();
    places.sort_unstable();
    places.dedup();
    let mut chosen: Vec<_> = (places.windows(2))
        .filter(|w| open(&w[0].0) && (w[0].0, w[0].1 + 1) == w[1])
        .filter_map(|w| joins(w[0].0, w[0].1))
        .collect();
    if chosen.is_empty() {
        let at = at.ok_or_else(|| Error::usage("edit.join needs `at` or two clips"))?;
        chosen = (0..p.tracks(sheet_id).len())
            .filter(open)
            .filter_map(|ti| {
                let next = p
                    .tracks(sheet_id)
                    .at(ti)
                    .clips
                    .partition_point(|c| c.start < at);
                joins(ti, next.checked_sub(1)?).filter(|x| x.3 == at)
            })
            .collect();
        let meets = |&id: &ClipId| {
            p.clip(sheet_id, id)
                .is_some_and(|c| c.start == at || c.end() == at)
        };
        if selected.iter().any(meets) {
            chosen.retain(|&(_, a, b, _)| has(a) || has(b));
        }
    }
    if chosen.is_empty() {
        return Err(Error::invalid(
            "nothing to join: no clip there continues the one before it",
        ));
    }
    let beside = |x: ClipId, y: ClipId| match (p.find_clip(sheet_id, x), p.find_clip(sheet_id, y)) {
        (Some((tx, cx)), Some((ty, cy))) => {
            tx == ty
                && p.tracks(sheet_id).at(tx).clips.at(cx).end()
                    == p.tracks(sheet_id).at(ty).clips.at(cy).start
        }
        _ => false,
    };
    let mut seen: HashSet<(usize, i64)> = chosen.iter().map(|x| (x.0, x.3)).collect();
    for (_, a, b, _) in chosen.clone() {
        let (tx, ty) = (p.tied(sheet_id, a), p.tied(sheet_id, b));
        for &x in tx.iter().filter(|x| **x != b && !ty.contains(x)) {
            for &y in ty.iter().filter(|y| **y != a && !tx.contains(y)) {
                if !beside(x, y) {
                    continue;
                }
                let at = p.find_clip(sheet_id, x).filter(|(ti, _)| open(ti));
                let Some(q) = at.and_then(|(ti, ci)| joins(ti, ci)) else {
                    return Err(Error::invalid(format!(
                        "{x} and {y}, linked to {a} and {b}, do not join: nothing was joined"
                    )));
                };
                if seen.insert((q.0, q.3)) {
                    chosen.push(q);
                }
            }
        }
    }
    chosen.sort_by_key(|x| (x.0, x.3));
    let (mut kept, mut gone) = (Vec::new(), HashSet::new());
    for &(ti, a, b, _) in chosen.iter().rev() {
        let t = p.tracks(sheet_id).at(ti);
        let (ia, ib) = (clip_index(t, a), clip_index(t, b));
        let Some(whole) = joined(t, t.clips.at(ia), t.clips.at(ib)) else {
            continue;
        };
        p.tracks_mut(sheet_id).clip_mut(ti, ia).set(whole);
        p.tracks_mut(sheet_id).clips_mut(ti).remove(ib);
        let transitions = &mut p.tracks_mut(sheet_id).head_mut(ti).transitions;
        transitions.hand_over(b, a, false);
        kept.push(a);
        gone.insert(b);
    }
    kept.reverse();
    kept.retain(|a| !gone.contains(a));
    Ok(kept)
}

pub fn delete(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    lift: bool,
    across: bool,
) -> Result<Vec<(i64, i64)>> {
    let ripple =
        !lift && (across || p.settings.ripple_on) && !(across && position_held(p, sheet_id));
    let lower = |p: &Project, id: ClipId| {
        let at = p.tracks(sheet_id).find(id)?;
        (at.layer > 0).then_some(at.track)
    };
    let (under, ids): (Vec<ClipId>, Vec<ClipId>) =
        ids.iter().copied().partition(|&id| lower(p, id).is_some());
    for &id in &under {
        if let Some(ti) = lower(p, id) {
            unlocked(p, sheet_id, ti)?;
            layers::take(p, sheet_id, id);
        }
    }
    if ids.is_empty() && !under.is_empty() {
        return Ok(Vec::new());
    }
    let ids = lookup::linked::with_ties(p, sheet_id, &ids);
    let mut on = Vec::new();
    for &id in &ids {
        let found = p.find_clip(sheet_id, id);
        on.push(found.ok_or_else(|| Error::not_found(format!("no clip {id}")))?);
    }
    if let Some(&(ti, _)) = on.first()
        && on.iter().all(|&(ti, _)| p.tracks(sheet_id).at(ti).locked)
    {
        unlocked(p, sheet_id, ti)?;
    }
    if !ripple {
        for &(ti, _) in &on {
            unlocked(p, sheet_id, ti)?;
        }
    }
    if !(ripple && across) {
        let ids: Vec<ClipId> = ids
            .iter()
            .zip(&on)
            .filter(|&(_, &(ti, _))| !across || !p.tracks(sheet_id).at(ti).locked)
            .map(|(&id, _)| id)
            .collect();
        return delete_clips(p, sheet_id, &ids, ripple);
    }
    let on: Vec<(usize, usize)> = (on.into_iter())
        .filter(|&(ti, _)| !p.tracks(sheet_id).at(ti).locked)
        .collect();
    let spans: Vec<(i64, i64)> = (on.iter())
        .map(|&(ti, ci)| {
            let c = p.tracks(sheet_id).at(ti).clips.at(ci);
            (c.start, c.end())
        })
        .collect();
    if spans.is_empty() {
        return Err(Error::usage("no clips to delete"));
    }
    let spans = merged(spans);
    let homes: BTreeSet<usize> = on.iter().map(|&(ti, _)| ti).collect();
    let homes: Vec<TrackId> = (homes.into_iter())
        .map(|ti| p.tracks(sheet_id).at(ti).id)
        .collect();
    take_out(p, sheet_id, &spans, true, |t| {
        homes.contains(&t.id) || t.sync_lock || t.auto_select
    })?;
    Ok(spans)
}

pub(crate) fn position_held(p: &Project, sheet_id: &SheetId) -> bool {
    p.settings.position_lock
        || p.tracks(sheet_id)
            .iter()
            .any(|t| t.position_lock && !t.locked)
}

pub(crate) fn past_cuts(at: i64, spans: &[(i64, i64)]) -> i64 {
    merged(spans.to_vec())
        .iter()
        .rev()
        .fold(at, |x, &(a, b)| match x {
            x if x >= b => x - (b - a),
            x if x >= a => a,
            x => x,
        })
}

pub(crate) fn back_by(at: i64, spans: &[(i64, i64)], floor: i64) -> i64 {
    let gone: i64 = merged(spans.to_vec())
        .iter()
        .filter(|&&(a, _)| a < at)
        .map(|&(a, b)| b - a)
        .sum();
    match gone {
        0 => at,
        g => (at - g).max(floor).max(0),
    }
}

fn empty_run(p: &Project, sheet_id: &SheetId, rows: &[usize], a: i64, b: i64) -> (i64, i64) {
    let covered = merged(
        rows.iter()
            .flat_map(|&ti| p.tracks(sheet_id).at(ti).clips.within(a, b).placed())
            .map(|c| (c.start.max(a), c.end().min(b)))
            .collect(),
    );
    let (to, before) = match covered.split_last() {
        Some((&(s, e), rest)) if e == b => (s, rest),
        _ => (b, &covered[..]),
    };
    (before.last().map_or(a, |&(_, e)| e), to)
}

fn delete_clips(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    ripple: bool,
) -> Result<Vec<(i64, i64)>> {
    if ids.is_empty() {
        return Err(Error::usage("no clips to delete"));
    }
    let main = main_index(p, sheet_id);
    let mut main_spans = Vec::new();
    let mut others: BTreeMap<usize, Vec<(i64, i64)>> = BTreeMap::new();
    let mut groups: BTreeMap<_, Vec<(usize, i64, i64)>> = BTreeMap::new();
    let mut gone = Vec::new();
    for &id in ids {
        let (ti, ci) = p
            .find_clip(sheet_id, id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        let c = p.tracks(sheet_id).at(ti).clips.at(ci);
        if ti == main {
            main_spans.push((c.start, c.end(), c.id));
        } else {
            let group = (c.link, c.link.map_or(gone.len(), |_| 0));
            (groups.entry(group).or_default()).push((ti, c.start, c.end()));
            gone.push((ti, id));
        }
    }
    let edited: HashSet<usize> = gone.iter().map(|&(ti, _)| ti).collect();
    take_clips(p, sheet_id, gone.into_iter());
    let mut tied: BTreeMap<(usize, usize), i64> = BTreeMap::new();
    for &ti in edited.iter().filter(|_| ripple) {
        for c in p.tracks(sheet_id).at(ti).clips {
            let with = c
                .link
                .into_iter()
                .flat_map(|link| p.tracks(sheet_id).linked(link));
            tied.extend(with.map(|(at, _)| ((ti, at.track), c.start)));
        }
    }
    for mut spans in groups.into_values().filter(|_| ripple) {
        let sound = |ti: usize| p.tracks(sheet_id).at(ti).kind == TrackKind::Audio;
        spans.sort_by_key(|&(ti, start, _)| (sound(ti), ti, start));
        let home = spans[0].0;
        let mut rows: Vec<usize> = spans.iter().map(|&(ti, ..)| ti).collect();
        rows.dedup();
        let leads = spans.iter().filter(|&&(ti, ..)| ti == home);
        for &(_, start, end) in leads.filter(|&&(_, start, _)| main_empty_from(p, sheet_id, start))
        {
            let moved: Vec<usize> = (rows.iter())
                .flat_map(|&ti| tied.range((ti, 0)..(ti + 1, 0)))
                .filter(|&(_, &last)| last >= start)
                .map(|(&(_, with), _)| with)
                .chain(rows.iter().copied())
                .collect();
            let (from, to) = empty_run(p, sheet_id, &moved, start, end);
            let open = |&&ti: &&usize| from < to && !p.tracks(sheet_id).at(ti).locked;
            for &ti in rows.iter().filter(open) {
                others.entry(ti).or_default().push((from, to));
            }
        }
    }
    let mut taken = Vec::new();
    let mut edits = BTreeMap::new();
    for (ti, closed) in others {
        let closed = merged(closed);
        layers::close(p, sheet_id, ti, &closed)?;
        edits.insert(ti, closed.iter().map(|&(a, b)| (b, a - b)).collect());
        taken.extend(closed.into_iter().rev());
    }
    follow::rows(p, sheet_id, &edits);
    if main_spans.is_empty() {
        return Ok(taken);
    }
    if ripple && !p.tracks(sheet_id).at(main).locked {
        let gone = merged(main_spans.iter().map(|&(a, b, _)| (a, b)).collect());
        let rows: Vec<usize> = (0..p.tracks(sheet_id).len())
            .filter(|&ti| ti != main)
            .collect();
        let empty = gone
            .iter()
            .map(|&(a, b)| empty_run(p, sheet_id, &rows, a, b));
        let closed: Vec<(i64, i64)> = empty.filter(|(from, to)| from < to).collect();
        let edits: Vec<(i64, i64)> = closed.iter().map(|&(from, to)| (to, from - to)).collect();
        follow::ripple(p, sheet_id, &edits);
        taken.extend(closed.into_iter().rev());
    }
    let gone = main_spans.iter().map(|&(_, _, id)| id);
    p.tracks_mut(sheet_id).clips_mut(main).remove_ids(gone);
    Ok(taken)
}

pub(crate) fn split_clip(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    at: &[i64],
) -> Result<Vec<ClipId>> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let (start, end) = {
        let c = p.tracks(sheet_id).at(ti).clips.at(ci);
        (c.start, c.end())
    };
    let mut points: Vec<i64> = at
        .iter()
        .copied()
        .filter(|&t| start < t && t < end)
        .collect();
    points.sort_unstable();
    points.dedup();
    let created: Vec<ClipId> = points
        .into_iter()
        .filter_map(|t| split_at(p, sheet_id, ti, t))
        .collect();
    Ok(created)
}

pub fn remove_parts(
    p: &mut Project,
    sheet_id: &SheetId,
    parts: &[ClipSpans],
) -> Result<Vec<(usize, i64)>> {
    let mut owned = Vec::new();
    for &(id, ref spans) in parts {
        let (ti, _) = locate(p, sheet_id, id)?;
        unlocked(p, sheet_id, ti)?;
        for x in std::iter::once(id).chain(p.tied(sheet_id, id)) {
            let (ti, ci) = locate(p, sheet_id, x)?;
            let c = p.tracks(sheet_id).at(ti).clips.at(ci);
            owned.extend(spans.iter().map(|&span| (ti, c.start, c.end(), span)));
        }
    }
    let gone = merged(owned.iter().map(|o| o.3).filter(|(a, b)| a < b).collect());
    take_out(p, sheet_id, &gone, true, |_| true)?;
    let mut removed = 0;
    let gone: Vec<(i64, i64, i64)> = (gone.iter())
        .map(|&(a, b)| {
            let after = a - removed;
            removed += b - a;
            (a, b, after)
        })
        .collect();
    let mut joins: Vec<(usize, i64)> = owned
        .iter()
        .filter_map(|&(ti, start, end, (a, _))| {
            let k = gone.partition_point(|&(x, ..)| x <= a).checked_sub(1)?;
            let (x, y, after) = gone[k];
            (a < y && start < x && y < end).then_some((ti, after))
        })
        .collect();
    joins.sort_unstable();
    joins.dedup();
    Ok(joins)
}

pub fn removed_time(parts: &[ClipSpans]) -> Vec<(i64, i64)> {
    merged(
        parts
            .iter()
            .flat_map(|(_, spans)| spans.iter().copied())
            .filter(|(a, b)| a < b)
            .collect(),
    )
}

#[derive(Clone, Copy)]
enum Slid {
    Tail,
    Whole,
    Head,
}

impl Slid {
    fn by(self, c: &mut Timed, by: i64) {
        match self {
            Slid::Tail => c.duration += by,
            Slid::Whole => c.start += by,
            Slid::Head => c.move_head(by),
        }
    }

    fn went(self, t: TrackView<'_>, ci: usize, by: i64) -> ((i64, i64), Option<i64>) {
        let c = t.clips.at(ci);
        match self {
            Slid::Tail => ((c.end() + by.min(0), c.end()), Some(c.end() + by)),
            Slid::Whole => {
                let from = ci.checked_sub(1).map_or(0, |k| t.clips.at(k).end());
                let until = t.clips.get(ci + 1).map_or(i64::MAX, |_| c.end());
                ((from, until), None)
            }
            Slid::Head => ((c.start, c.start + by.max(0)), Some(c.start + by)),
        }
    }
}

struct SlideRun {
    leads: Vec<ClipId>,
    slid: HashMap<ClipId, Vec<Slid>>,
    ties: Vec<(ClipId, ClipId)>,
}

impl SlideRun {
    fn of(p: &Project, sheet_id: &SheetId, blocks: &[(usize, usize, usize)]) -> Self {
        let mut slid: HashMap<ClipId, Vec<Slid>> = HashMap::new();
        let mut leads = Vec::new();
        for &(ti, i0, i1) in blocks {
            let t = p.tracks(sheet_id).at(ti);
            let (left, right) = slide_sides(t, i0, i1);
            let left = left.map(|i| (i, Slid::Tail));
            let right = right.map(|i| (i, Slid::Head));
            let all = (left.into_iter().chain((i0..=i1).map(|i| (i, Slid::Whole)))).chain(right);
            for (i, how) in all {
                let id = t.clips[i].id;
                let hows = slid.entry(id).or_default();
                if hows.is_empty() {
                    leads.push(id);
                }
                hows.push(how);
            }
        }
        let ties = linked::tied_to_run(p, sheet_id, &leads);
        Self { leads, slid, ties }
    }

    fn least(&self, p: &Project, sheet_id: &SheetId) -> i64 {
        let starts = |lead: &ClipId| self.slid[lead].iter().any(|how| !matches!(how, Slid::Tail));
        let ties = self.ties.iter().filter(|(_, lead)| starts(lead));
        let first = ties
            .filter_map(|&(id, _)| p.clip(sheet_id, id))
            .map(|c| c.start)
            .min();
        first.map_or(i64::MIN, |start| -start)
    }
}

pub fn slide(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    by: i64,
    attached: bool,
) -> Result<()> {
    let blocks = slide_blocks(p, sheet_id, ids)?;
    let run = SlideRun::of(p, sheet_id, &blocks);
    let (least, most) = (blocks.iter()).fold(
        (run.least(p, sheet_id), i64::MAX),
        |(lo, hi), &(ti, i0, i1)| {
            let (l, m) = slide_gaps(p.tracks(sheet_id).at(ti), i0, i1);
            (lo.max(l), hi.min(m))
        },
    );
    let by = by.clamp(least, most.max(least));
    if by == 0 {
        return Ok(());
    }
    let SlideRun { leads, slid, ties } = run;
    let taken = linked::take(p, sheet_id, &ties)?;
    let main = main_index(p, sheet_id);
    let mut next = Vec::new();
    let mut went = Vec::new();
    for &id in &leads {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let t = p.tracks(sheet_id).at(ti);
        let mut c = t.clips.at(ci).cloned();
        let was = c.clone();
        for how in &slid[&id] {
            if ti == main {
                went.push(how.went(t, ci, by));
            }
            how.by(&mut c, by);
            if !matches!(how, Slid::Whole) {
                check_trimmed(p, &was, &c)?;
            }
        }
        next.push((ti, t.id, c));
    }
    take_clips(p, sheet_id, next.iter().map(|(ti, _, c)| (*ti, c.id)));
    if attached && !went.is_empty() {
        went.sort_unstable();
        follow::follow(p, sheet_id, |_, x| {
            let over = follow::over(&went, x);
            Some(over.map_or(x, |cut| cut.unwrap_or(x + by)))
        });
    }
    for (_, track, c) in next {
        linked::put(p, sheet_id, track, c);
    }
    for mut part in taken {
        let was = part.clip.clone();
        for how in &slid[&part.lead] {
            how.by(&mut part.clip, by);
        }
        check_trimmed(p, &was, &part.clip)?;
        linked::put(p, sheet_id, part.track, part.clip);
    }
    Ok(())
}

fn slide_blocks(
    p: &Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
) -> Result<Vec<(usize, usize, usize)>> {
    let mut at: Vec<(usize, usize)> = (linked::anchors(p, sheet_id, ids).iter())
        .map(|&id| locate(p, sheet_id, id))
        .collect::<Result<_>>()?;
    at.sort_unstable();
    at.dedup();
    let mut blocks: Vec<(usize, usize, usize)> = Vec::new();
    for (ti, ci) in at {
        let clips = &p.tracks(sheet_id).at(ti).clips;
        match blocks.last_mut() {
            Some(b) if b.0 == ti && b.2 + 1 == ci && clips.at(b.2).end() == clips.at(ci).start => {
                b.2 = ci;
            }
            _ => blocks.push((ti, ci, ci)),
        }
    }
    Ok(blocks)
}

fn slide_sides(t: TrackView<'_>, i0: usize, i1: usize) -> (Option<usize>, Option<usize>) {
    let (a, b) = (t.clips.at(i0), t.clips.at(i1));
    let left = i0
        .checked_sub(1)
        .filter(|&i| t.clips.at(i).end() == a.start);
    let right = Some(i1 + 1).filter(|&i| t.clips.get(i).is_some_and(|x| x.start == b.end()));
    (left, right)
}

fn slide_gaps(t: TrackView<'_>, i0: usize, i1: usize) -> (i64, i64) {
    let (a, b) = (t.clips.at(i0), t.clips.at(i1));
    let least = match i0.checked_sub(1).map(|i| t.clips.at(i)) {
        Some(e) if e.end() == a.start => i64::MIN,
        Some(e) => e.end() + 1 - a.start,
        None => -a.start,
    };
    let most = match t.clips.get(i1 + 1) {
        Some(l) if l.start == b.end() => i64::MAX,
        Some(l) => l.start - 1 - b.end(),
        None => i64::MAX,
    };
    (least, most)
}

pub fn slide_room(
    p: &Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    alone: bool,
) -> Option<(i64, i64)> {
    if alone {
        let near: Vec<ClipId> = ids
            .iter()
            .flat_map(|&id| lookup::linked::touching(p, sheet_id, id))
            .collect();
        let room = |p: &mut Project| Ok(slide_room(p, sheet_id, ids, false));
        return linked::alone(&mut p.clone(), sheet_id, &near, room)
            .ok()
            .flatten();
    }
    let blocks = slide_blocks(p, sheet_id, ids).ok()?;
    let (mut least, mut most) = (
        SlideRun::of(p, sheet_id, &blocks).least(p, sheet_id),
        i64::MAX,
    );
    for &(ti, i0, i1) in &blocks {
        let t = &p.tracks(sheet_id).at(ti);
        let (l, m) = slide_gaps(*t, i0, i1);
        least = least.max(l);
        most = most.min(m);
        let (left, right) = slide_sides(*t, i0, i1);
        if let Some(l) = left.map(|i| t.clips.at(i)) {
            most = most.min(p.clip_room(&l, true, p.fps()).unwrap_or(i64::MAX / 4));
            least = least.max(1 - l.duration);
        }
        if let Some(r) = right.map(|i| t.clips.at(i)) {
            least = least.max(-p.clip_room(&r, false, p.fps()).unwrap_or(i64::MAX / 4));
            most = most.min(r.duration - 1);
        }
    }
    (!blocks.is_empty()).then(|| (least, most.max(least)))
}

pub(crate) fn cut_ranges(
    p: &mut Project,
    sheet_id: &SheetId,
    spans: &[(i64, i64)],
    lift: bool,
) -> Result<Vec<(i64, i64)>> {
    if spans.is_empty() {
        return Err(Error::usage("name the words to cut"));
    }
    let mut spans = spans.to_vec();
    spans.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (s, e) in spans {
        if e <= s {
            return Err(Error::invalid("a word ends at or before it starts"));
        }
        if let Some((_, b)) = merged.last_mut()
            && s <= *b
        {
            *b = (*b).max(e);
        } else {
            merged.push((s, e));
        }
    }
    delete_spans(p, sheet_id, &merged, !lift, (false, false), None)?;
    Ok(merged)
}

pub(crate) fn delete_range_on(
    p: &mut Project,
    sheet_id: &SheetId,
    a: i64,
    b: i64,
    ripple: bool,
    auto_select: bool,
) -> Result<()> {
    delete_range_tracks(p, sheet_id, a, b, ripple, false, auto_select, None)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn delete_range_tracks(
    p: &mut Project,
    sheet_id: &SheetId,
    a: i64,
    b: i64,
    ripple: bool,
    across: bool,
    auto_select: bool,
    track: Option<TrackId>,
) -> Result<bool> {
    if let Some(id) = track
        && p.tracks(sheet_id).index_of(id).is_none()
    {
        return Err(Error::not_found(format!("there is no {id}")));
    }
    delete_spans(p, sheet_id, &[(a, b)], ripple, (across, auto_select), track)
}

fn delete_spans(
    p: &mut Project,
    sheet_id: &SheetId,
    spans: &[(i64, i64)],
    ripple: bool,
    (across, auto_select): (bool, bool),
    named: Option<TrackId>,
) -> Result<bool> {
    if let Some((a, b)) = spans.iter().find(|(a, b)| a >= b) {
        return Err(Error::usage(format!("empty range {a}..{b}")));
    }
    if let Some(ti) = named.and_then(|id| p.tracks(sheet_id).index_of(id)) {
        unlocked(p, sheet_id, ti)?;
    }
    if p.tracks(sheet_id).iter().all(|t| t.locked) {
        unlocked(p, sheet_id, main_index(p, sheet_id))?;
    }
    take_out(p, sheet_id, spans, ripple, |t| {
        let home = named == Some(t.id);
        if auto_select {
            home || t.auto_select || (ripple && t.sync_lock)
        } else if across && ripple {
            home || t.sync_lock
        } else {
            true
        }
    })
}

pub(crate) fn delete_ranges_tracks(
    p: &mut Project,
    sheet_id: &SheetId,
    ranges: &[vidcut_commands::FrameRange],
    ripple: bool,
    across: bool,
    auto_select: bool,
) -> Result<(bool, Vec<(i64, i64)>)> {
    let merged = vidcut_commands::FrameRange::coalesce(ranges.to_vec());
    if merged.is_empty() {
        return Err(Error::usage("give at least one non-empty range"));
    }
    let spans: Vec<(i64, i64)> = merged.into_iter().map(|r| (r.start, r.end)).collect();
    let moved = delete_spans(p, sheet_id, &spans, ripple, (across, auto_select), None)?;
    Ok((moved, spans))
}

fn take_out(
    p: &mut Project,
    sheet_id: &SheetId,
    spans: &[(i64, i64)],
    ripple: bool,
    joins: impl Fn(TrackView<'_>) -> bool,
) -> Result<bool> {
    let joined: Vec<usize> = (0..p.tracks(sheet_id).len())
        .filter(|&ti| !p.tracks(sheet_id).at(ti).locked && joins(p.tracks(sheet_id).at(ti)))
        .collect();
    if joined.is_empty() {
        return Ok(false);
    }
    let mut cuts = subtitles::Cuts::default();
    for &(a, b) in spans.iter().rev() {
        for &ti in &joined {
            clear_range(p, sheet_id, ti, a, b);
        }
        cuts.cut(p, sheet_id, (a, b));
    }
    cuts.settle(p, sheet_id);
    if ripple {
        for &ti in &joined {
            close_spans(p, sheet_id, ti, spans)?;
        }
    }
    let mut closed = 0;
    let ends: Vec<(i64, i64)> = (spans.iter().filter(|_| ripple))
        .map(|&(a, b)| {
            closed += b - a;
            (b, closed)
        })
        .collect();
    if ripple {
        subtitles::shifted(p, sheet_id, |x| {
            let before = ends.partition_point(|&(b, _)| b <= x).checked_sub(1);
            x - before.map_or(0, |k| ends[k].1)
        });
    }
    Ok(true)
}

pub fn mark_clip(
    p: &mut Project,
    sheet_id: &SheetId,
    at: i64,
    auto_select: bool,
) -> Result<(i64, i64)> {
    let (a, b) = mark_clip_span(p, sheet_id, at, auto_select)
        .ok_or_else(|| Error::invalid(format!("no clip or gap under {}", p.timecode(at))))?;
    set_marks(p, sheet_id, None, Some(Some(a)), Some(Some(b)))?;
    Ok((a, b))
}

pub(crate) fn mark_clip_timeline(
    p: &mut Project,
    id: TimelineId,
    at: i64,
    auto_select: bool,
) -> Result<vidcut_project::model::Marks> {
    let (a, b) = {
        let (t, sheet) = p
            .timeline_contents()
            .find(|(t, _)| t.id == id)
            .ok_or_else(|| Error::not_found(format!("no timeline {id}")))?;
        let own = t.format(&p.settings);
        mark_clip_span_on(sheet.tracks, at, auto_select).ok_or_else(|| {
            let tc = vidcut_project::time::format_timecode(
                at,
                own.fps,
                t.sheet.start_tc,
                own.counts_drop_frame(),
            );
            Error::invalid(format!("no clip or gap under {tc}"))
        })?
    };
    timelines::set_marks(p, id, None, Some(Some(a)), Some(Some(b)))
}

pub fn delete_gaps(p: &mut Project, sheet_id: &SheetId) -> Result<Vec<(i64, i64)>> {
    let filled = merged(
        (p.tracks(sheet_id).every_clip())
            .map(|c| (c.start, c.end()))
            .collect(),
    );
    let gaps: Vec<(i64, i64)> = filled.windows(2).map(|w| (w[0].1, w[1].0)).collect();
    if gaps.is_empty() {
        return Err(Error::invalid("the timeline has no gap between its clips"));
    }
    let first = gaps[0].1;
    let moves = (p.tracks(sheet_id).iter()).any(|t| !t.locked && t.sync_lock && t.end() > first);
    if !moves {
        return Err(Error::invalid(
            "no unlocked track with Sync Lock on has clips after a gap",
        ));
    }
    take_out(p, sheet_id, &gaps, true, |t| t.sync_lock)?;
    Ok(gaps)
}

pub fn close_gap(p: &mut Project, sheet_id: &SheetId, at: i64) -> Result<(i64, i64)> {
    let ti = main_index(p, sheet_id);
    unlocked(p, sheet_id, ti)?;
    let t = &p.tracks(sheet_id).at(ti);
    let gap = gap_at(*t, at).filter(|_| at >= 0);
    let (a, b) = gap.ok_or_else(|| Error::invalid(format!("no gap at frame {at}")))?;
    follow::ripple(p, sheet_id, &[(b, a - b)]);
    Ok((a, b))
}

fn take_clips(p: &mut Project, sheet_id: &SheetId, clips: impl Iterator<Item = (usize, ClipId)>) {
    let mut gone: BTreeMap<usize, Vec<ClipId>> = BTreeMap::new();
    for (ti, id) in clips {
        gone.entry(ti).or_default().push(id);
    }
    for (ti, gone) in gone {
        p.tracks_mut(sheet_id).clips_mut(ti).remove_ids(gone);
    }
}

fn fits_track(p: &Project, sheet_id: &SheetId, ti: usize, c: &Clip) -> Result<()> {
    let t = &p.tracks(sheet_id).at(ti);
    if t.kind == TrackKind::Audio && c.video {
        return Err(Error::invalid(format!(
            "{} is an audio track: only audio clips go there",
            t.place()
        )));
    }
    if t.kind == TrackKind::Video && c.is_sound_block() {
        return Err(Error::invalid(format!(
            "{} is a video track: the sound of a block goes on audio tracks",
            t.place()
        )));
    }
    Ok(())
}

fn track_shift(p: &Project, sheet_id: &SheetId, ids: &[ClipId], dest: TrackId) -> Result<isize> {
    let dest = p
        .tracks(sheet_id)
        .index_of(dest)
        .expect("resolved track exists");
    let named = ids
        .iter()
        .filter_map(|&id| p.find_clip(sheet_id, id))
        .find(|&(ti, ci)| {
            fits_track(p, sheet_id, dest, &p.tracks(sheet_id).at(ti).clips.at(ci)).is_ok()
        });
    let Some((ti, _)) = named else {
        let (ti, ci) = locate(p, sheet_id, ids[0])?;
        return fits_track(p, sheet_id, dest, &p.tracks(sheet_id).at(ti).clips.at(ci)).map(|()| 0);
    };
    let at = |t: usize| {
        let of = p.tracks_of(sheet_id, p.tracks(sheet_id).at(t).kind);
        of.iter().position(|&x| x == t).unwrap_or(0) as isize
    };
    Ok(at(dest) - at(ti))
}

fn shifted(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    shift: Option<isize>,
) -> Option<TrackId> {
    let (ti, _) = p.find_clip(sheet_id, id)?;
    let kind = p.tracks(sheet_id).at(ti).kind;
    let at = p.tracks_of(sheet_id, kind).iter().position(|&t| t == ti)? as isize;
    let to = tracks::nth(p, sheet_id, kind, usize::try_from(at + shift?).unwrap_or(0));
    Some(p.tracks(sheet_id).at(to).id)
}

fn onto_main(p: &Project, sheet_id: &SheetId, dest: Option<TrackId>, leads: &[ClipId]) -> bool {
    let main = main_index(p, sheet_id);
    match dest {
        Some(id) => id == p.tracks(sheet_id).at(main).id,
        None => leads
            .first()
            .and_then(|&id| p.find_clip(sheet_id, id))
            .is_some_and(|(ti, _)| ti == main),
    }
}

pub(crate) fn move_clips(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    to: i64,
    mode: MoveMode,
    track: Option<TrackSlot>,
    gap: bool,
) -> Result<()> {
    if to < 0 {
        return Err(Error::invalid("move target before 0"));
    }
    let dest = track
        .map(|slot| tracks::resolve(p, sheet_id, slot).map(|ti| p.tracks(sheet_id).at(ti).id))
        .transpose()?;
    let parts = lookup::linked::parts(p, sheet_id, ids);
    if parts.rest.is_empty() {
        if mode == MoveMode::Insert && onto_main(p, sheet_id, dest, &parts.leads) {
            linked::split_main(p, sheet_id, to, &parts.leads);
        }
        return move_leads(p, sheet_id, ids, to, mode, dest, gap);
    }
    let shift = dest.map(|d| track_shift(p, sheet_id, ids, d)).transpose()?;
    for &id in &parts.leads {
        locate(p, sheet_id, id)?;
    }
    let lead_track = match parts.leads.first() {
        Some(&l) => shifted(p, sheet_id, l, shift),
        None => None,
    };
    if mode == MoveMode::Insert && onto_main(p, sheet_id, lead_track, &parts.leads) {
        linked::split_main(p, sheet_id, to, &parts.leads);
    }
    let locked =
        |p: &Project, t: Option<usize>| t.is_some_and(|ti| p.tracks(sheet_id).at(ti).locked);
    let mut rest = Vec::new();
    let mut goes = Vec::new();
    for (id, lead) in parts.rest {
        if locked(p, p.find_clip(sheet_id, id).map(|(ti, _)| ti)) {
            continue;
        }
        let target = shifted(p, sheet_id, id, shift);
        if locked(p, target.and_then(|t| p.tracks(sheet_id).index_of(t))) {
            continue;
        }
        rest.push((id, lead));
        goes.push(target);
    }
    let parts = lookup::linked::Parts {
        leads: parts.leads,
        rest,
    };
    let stays = shift.is_none_or(|n| n == 0);
    let main = main_index(p, sheet_id);
    let main_id = p.tracks(sheet_id).at(main).id;
    let on_main = |&id: &ClipId| p.tracks(sheet_id).at(main).index_of(id).is_some();
    let inserts = lead_track == Some(main_id) || stays && parts.leads.iter().any(on_main);
    let mode = if inserts { mode } else { MoveMode::Overwrite };
    let to = match mode {
        MoveMode::Insert => to,
        MoveMode::Overwrite => {
            let by = to - first_start(p, sheet_id, ids, true);
            first_start(p, sheet_id, &parts.leads, true)
                + by.max(least_move(p, sheet_id, &parts, stays, gap))
        }
    };
    if parts.rest.is_empty() {
        return move_leads(p, sheet_id, &parts.leads, to, mode, lead_track, gap);
    }
    let from: HashMap<ClipId, i64> = parts
        .leads
        .iter()
        .filter_map(|&id| Some((id, p.clip(sheet_id, id)?.start)))
        .collect();
    let taken = linked::take(p, sheet_id, &parts.rest)?;
    move_leads(p, sheet_id, &parts.leads, to, mode, lead_track, gap)?;
    for (part, target) in taken.into_iter().zip(goes) {
        let mut c = part.clip;
        if let (Some(l), Some(was)) = (p.clip(sheet_id, part.lead), from.get(&part.lead)) {
            c.start += l.start - was;
        }
        linked::put(p, sheet_id, target.unwrap_or(part.track), c);
    }
    Ok(())
}

fn move_leads(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    to: i64,
    mode: MoveMode,
    dest: Option<TrackId>,
    gap: bool,
) -> Result<()> {
    if ids.is_empty() {
        return Err(Error::usage("no clips to move"));
    }
    let magnetic = p.settings.ripple_on && !gap;
    let dest = dest.and_then(|id| p.tracks(sheet_id).index_of(id));
    let main = main_index(p, sheet_id);
    let mut clips: Vec<(usize, Timed)> = Vec::new();
    for &id in ids {
        let (ti, ci) = locate(p, sheet_id, id)?;
        clips.push((ti, p.tracks(sheet_id).at(ti).clips.at(ci).cloned()));
    }
    clips.sort_by_key(|(_, c)| c.start);
    clips.dedup_by(|a, b| a.1.id == b.1.id);
    let from = clips[0].0;
    let dest = dest.unwrap_or(from);
    unlocked(p, sheet_id, dest)?;
    if dest != from {
        if clips.iter().any(|(ti, _)| *ti != from) {
            return Err(Error::usage(
                "clips from several tracks keep their tracks; move them to another track one track at a time",
            ));
        }
        for (_, c) in &clips {
            fits_track(p, sheet_id, dest, c)?;
        }
    }
    let by = to - clips[0].1.start;
    let along = dest == from && clips.iter().any(|(ti, _)| *ti == main);
    if along && !gap {
        clips.retain(|(ti, _)| *ti == main);
    }
    let first = clips.iter().find(|(ti, _)| !along || *ti == main);
    let to = first.map_or(to, |(_, c)| c.start + by);
    if mode == MoveMode::Insert && (along || dest == main) {
        return move_insert(p, sheet_id, clips, to, magnetic);
    }
    if along && !gap {
        move_along(p, sheet_id, clips, to, magnetic);
        return Ok(());
    }
    take_clips(p, sheet_id, clips.iter().map(|(ti, c)| (*ti, c.id)));
    let end = p.tracks(sheet_id).at(main).end();
    let by = match dest == main && magnetic {
        true => to.min(end) - clips[0].1.start,
        false => by,
    };
    let went = match along {
        true => packed(clips.iter().filter(|(ti, _)| *ti == main), to),
        false => (clips.iter().map(|(_, c)| ((c.start, c.end()), by))).collect(),
    };
    let by = went.first().map_or(by, |(_, by)| *by);
    let mut lands = clips.clone();
    for (ti, c) in &mut lands {
        *ti = if dest == from { *ti } else { dest };
        c.start += follow::over(&went, c.start).unwrap_or(by);
        clear_range(p, sheet_id, *ti, c.start, c.end());
    }
    let mut moved = HashSet::new();
    if from == main && magnetic {
        let edits: Vec<_> = (clips.iter().map(|(_, c)| (c.end(), -c.duration))).collect();
        let steps = Steps::new(&edits, end);
        moved = follow::carry(p, sheet_id, |_, x| {
            let by = follow::over(&went, x);
            Some(by.map_or_else(|| steps.place(x), |by| x + by))
        });
        p.tracks_mut(sheet_id).clips_mut(main).shift_after(&edits);
    }
    for (ti, c) in lands {
        if along {
            moved.insert(c.id);
        }
        place(p, sheet_id, ti, c);
    }
    follow::settle(p, sheet_id, &moved);
    Ok(())
}

fn packed<'a>(
    clips: impl Iterator<Item = &'a (usize, Timed)>,
    mut at: i64,
) -> Vec<((i64, i64), i64)> {
    let each = clips.map(|(_, c)| {
        let by = at - c.start;
        at += c.duration;
        ((c.start, c.end()), by)
    });
    each.collect()
}

fn move_insert(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: Vec<(usize, Timed)>,
    to: i64,
    magnetic: bool,
) -> Result<()> {
    let main = main_index(p, sheet_id);
    let own = clips[0].0 == main;
    if let Some((_, c)) = (clips.iter()).find(|(_, c)| own && c.start < to && to < c.end()) {
        return Err(Error::invalid(format!("cannot move {} into itself", c.id)));
    }
    take_clips(p, sheet_id, clips.iter().map(|(ti, c)| (*ti, c.id)));
    let last = p.tracks(sheet_id).at(main).end();
    let (to, end) = match own {
        true => (to.min(last), i64::MAX),
        false if magnetic => (to.min(last), last),
        false => (to, last),
    };
    split_at(p, sheet_id, main, to);
    let left = clips.iter().filter(|_| own);
    let mut edits: Vec<(i64, i64)> = left.map(|(_, c)| (c.end(), -c.duration)).collect();
    let lands = packed(clips.iter(), Steps::new(&edits, end).place(to));
    edits.push((to, clips.iter().map(|(_, c)| c.duration).sum()));
    edits.sort_unstable();
    let steps = Steps::new(&edits, end);
    let went = if own { &lands[..] } else { &[] };
    follow::follow(p, sheet_id, |_, x| {
        let by = follow::over(went, x);
        Some(by.map_or_else(|| steps.place(x), |by| x + by))
    });
    p.tracks_mut(sheet_id).clips_mut(main).shift_after(&edits);
    for ((_, mut c), (_, by)) in clips.into_iter().zip(lands) {
        c.start += by;
        place(p, sheet_id, main, c);
    }
    Ok(())
}

fn move_along(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: Vec<(usize, Timed)>,
    to: i64,
    magnetic: bool,
) {
    let main = main_index(p, sheet_id);
    let last = p.tracks(sheet_id).at(main).end();
    take_clips(p, sheet_id, clips.iter().map(|(ti, c)| (*ti, c.id)));
    let to = match magnetic {
        true => to.min(p.tracks(sheet_id).at(main).end()),
        false => to,
    };
    let until = to + clips.iter().map(|(_, c)| c.duration).sum::<i64>();
    let covered = p.tracks(sheet_id).at(main).clips.within(to, until).placed();
    let covered: Vec<_> = covered
        .map(|c| ((c.start.max(to), c.end().min(until)), ()))
        .collect();
    let went = packed(clips.iter(), to);
    let left = went.iter().filter(|_| magnetic);
    let edits: Vec<(i64, i64)> = left
        .flat_map(|&((a, b), _)| [(a, b.min(to)), (a.max(until), b)])
        .filter(|(a, b)| a < b)
        .map(|(a, b)| (b, a - b))
        .collect();
    clear_range(p, sheet_id, main, to, until);
    for ((_, mut c), (_, by)) in clips.into_iter().zip(&went) {
        c.start += by;
        place(p, sheet_id, main, c);
    }
    let steps = Steps::new(&edits, i64::MAX);
    let longer = if magnetic { (until - last).max(0) } else { 0 };
    follow::follow(p, sheet_id, |rider, x| match follow::over(&went, x) {
        Some(by) => Some(steps.place(x + by)),
        None if rider == Rider::Cue && follow::over(&covered, x).is_some() => None,
        None if x >= last => Some(steps.place(x) + longer),
        None => Some(steps.place(x)),
    });
    p.tracks_mut(sheet_id).clips_mut(main).shift_after(&edits);
}

pub fn nudge(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    by: i64,
    attached: bool,
) -> Result<()> {
    let mut ids = lookup::linked::with_ties(p, sheet_id, ids);
    if attached {
        let riders = riders(p, sheet_id, &ids);
        ids.extend(riders);
    }
    let mut moving = Vec::new();
    for &id in &ids {
        let (ti, ci) = locate(p, sheet_id, id)?;
        moving.push((ti, p.tracks(sheet_id).at(ti).clips.at(ci).cloned()));
    }
    let first = moving.iter().map(|(_, c)| c.start).min();
    let first = first.ok_or_else(|| Error::usage("no clips to nudge"))?;
    let by = by.max(-first);
    if by == 0 {
        return Ok(());
    }
    take_clips(p, sheet_id, moving.iter().map(|(ti, c)| (*ti, c.id)));
    for (ti, c) in &moving {
        let mut c = c.clone();
        c.start += by;
        clear_range(p, sheet_id, *ti, c.start, c.end());
        place(p, sheet_id, *ti, c);
    }
    Ok(())
}

pub(crate) fn change_track(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    by: i32,
) -> Result<()> {
    let parts = lookup::linked::parts(p, sheet_id, ids);
    if parts.leads.is_empty() {
        return Err(Error::usage("no clips to move"));
    }
    let mut going = Vec::new();
    for &id in &parts.leads {
        going.push((id, locate(p, sheet_id, id)?.0, true));
    }
    for (id, _) in parts.rest {
        if let Ok((ti, _)) = locate(p, sheet_id, id) {
            going.push((id, ti, false));
        }
    }
    let kinds = [TrackKind::Video, TrackKind::Audio];
    let most = kinds.map(|k| p.tracks_of(sheet_id, k).len()).into_iter();
    let most = most.max().unwrap_or(0);
    if by.unsigned_abs() as usize > most {
        return Err(Error::usage(format!(
            "`by` is {by}: the clips can go {most} tracks up or down at most"
        )));
    }
    let row = |p: &Project, ti: usize| p.tracks(sheet_id).at(ti).number() - 1;
    let step = |p: &Project, kind: TrackKind| {
        let of_kind = going
            .iter()
            .filter(|&&(_, ti, _)| p.tracks(sheet_id).at(ti).kind == kind);
        let lowest = of_kind.map(|&(_, ti, _)| row(p, ti)).min().unwrap_or(0);
        (by as isize).max(-(lowest as isize))
    };
    let steps = kinds.map(|k| (k, step(p, k)));
    let mut moves = Vec::new();
    for &(id, ti, lead) in &going {
        let kind = p.tracks(sheet_id).at(ti).kind;
        let by = steps.iter().find(|s| s.0 == kind).map_or(0, |s| s.1);
        if by != 0 {
            moves.push((id, kind, row(p, ti).saturating_add_signed(by), lead));
        }
    }
    if !moves.iter().any(|(id, ..)| ids.contains(id)) {
        return Ok(());
    }
    let mut lands = Vec::new();
    for (id, kind, n, lead) in moves {
        let to = tracks::nth(p, sheet_id, kind, n);
        let open = unlocked(p, sheet_id, to);
        if lead {
            open?;
        } else if open.is_err() {
            continue;
        }
        let to = p.tracks(sheet_id).at(to).id;
        let (ti, ci) = locate(p, sheet_id, id)?;
        lands.push((ti, to, p.tracks(sheet_id).at(ti).clips.at(ci).cloned()));
    }
    take_clips(p, sheet_id, lands.iter().map(|(ti, _, c)| (*ti, c.id)));
    for (_, to, c) in lands {
        linked::put(p, sheet_id, to, c);
    }
    Ok(())
}

fn riders(p: &Project, sheet_id: &SheetId, ids: &[ClipId]) -> Vec<ClipId> {
    let main = main_index(p, sheet_id);
    let ids: HashSet<ClipId> = ids.iter().copied().collect();
    let carried = |t: i64| {
        let under = p.tracks(sheet_id).at(main).clips.under(t);
        under.is_some_and(|c| ids.contains(&c.id))
    };
    let free = |&id: &ClipId| {
        p.find_clip(sheet_id, id)
            .is_some_and(|(ti, _)| ti != main && !p.tracks(sheet_id).at(ti).locked)
    };
    let mut out: BTreeSet<ClipId> = BTreeSet::new();
    for c in p.tracks(sheet_id).iter().flat_map(|t| t.clips) {
        if !carried(c.start) || ids.contains(&c.id) || out.contains(&c.id) {
            continue;
        }
        let group: Vec<ClipId> = std::iter::once(c.id)
            .chain(p.tied(sheet_id, c.id))
            .collect();
        if group.iter().all(free) {
            out.extend(group.into_iter().filter(|x| !ids.contains(x)));
        }
    }
    out.into_iter().collect()
}

pub(crate) fn move_replace(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    onto: ClipId,
) -> Result<()> {
    let main = main_index(p, sheet_id);
    if id == onto {
        return Err(Error::invalid("a clip cannot replace itself"));
    }
    let (ti, ci) = locate(p, sheet_id, id)?;
    let (ui, _) = locate(p, sheet_id, onto)?;
    if ti != main || ui != main {
        return Err(Error::invalid(
            "Replace works on Track 1; on other tracks a dropped clip overwrites",
        ));
    }
    let clip = p.tracks(sheet_id).at(main).clips.at(ci).cloned();
    let parts = linked::tied_to_run(p, sheet_id, &[id, onto]);
    let taken = linked::take(p, sheet_id, &parts)?;
    let row = p.tracks(sheet_id).at(main);
    let t = row.clips.at(clip_index(row, onto));
    let (start, end, longer) = (t.start, t.end(), clip.duration - t.duration);
    take_clips(p, sheet_id, std::iter::once((main, id)));
    let mut edits = [(clip.end(), -clip.duration), (end, longer)];
    edits.sort_unstable();
    let steps = Steps::new(&edits, i64::MAX);
    let by = steps.place(start) - clip.start;
    follow::follow(p, sheet_id, |_, x| {
        Some(match (clip.start..clip.end()).contains(&x) {
            true => x + by,
            false => steps.cut(x).unwrap_or_else(|| steps.place(x)),
        })
    });
    clear_range(p, sheet_id, main, start, end);
    p.tracks_mut(sheet_id).clips_mut(main).shift_after(&edits);
    let start = clip.start + by;
    place(p, sheet_id, main, Timed { start, ..clip });
    for part in taken.into_iter().filter(|part| part.lead == id) {
        let mut c = part.clip;
        c.start += by;
        linked::put(p, sheet_id, part.track, c);
    }
    Ok(())
}

pub fn trim(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    edge: Edge,
    delta: i64,
    ripple: Option<bool>,
) -> Result<()> {
    let lead = lookup::linked::leads(p, sheet_id, [id]).remove(0);
    trim_group_from(p, sheet_id, lead, (edge, delta), ripple, Vec::new(), None)
}

pub(super) fn trim_group_from(
    p: &mut Project,
    sheet_id: &SheetId,
    lead: ClipId,
    (edge, delta): (Edge, i64),
    ripple: Option<bool>,
    own: Vec<Timed>,
    was_orig: Option<&Clip>,
) -> Result<()> {
    let tied = linked::tied_to(p, sheet_id, lead);
    if tied.is_empty() {
        return trim_one_from(p, sheet_id, lead, (edge, delta), ripple, &[], was_orig);
    }
    let (ti, ci) = locate(p, sheet_id, lead)?;
    let was = p.tracks(sheet_id).at(ti).clips.at(ci).start;
    let ripples = ripples(p, sheet_id, ti, was, ripple);
    let taken = linked::take(p, sheet_id, &tied)?;
    let rest = (taken.iter()).map(|part| (part.track, part.clip.start, part.clip.end()));
    trim_one_from(
        p,
        sheet_id,
        lead,
        (edge, delta),
        ripple,
        &rest.collect::<Vec<_>>(),
        was_orig,
    )?;
    let moved = p.clip(sheet_id, lead).map_or(0, |c| c.start - was);
    let mut fitted = Vec::new();
    for mut part in taken {
        let mut c = part.clip.clone();
        let from = c.start;
        match edge {
            Edge::Tail => c.duration += delta,
            Edge::Head => c.move_head(delta),
        }
        c.start = from + moved;
        if let Some(form) = own.iter().find(|form| form.id == c.id) {
            c = form.clone();
            if ripples {
                part.clip = c;
                fitted.push(part);
                continue;
            }
        }
        check_trimmed(p, &part.clip, &c)?;
        linked::put(p, sheet_id, part.track, c);
    }
    fit_in(p, sheet_id, fitted);
    Ok(())
}

pub(super) fn trim_one_from(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    (edge, delta): (Edge, i64),
    ripple: Option<bool>,
    rest: &[(TrackId, i64, i64)],
    was_orig: Option<&Clip>,
) -> Result<()> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let main = ti == main_index(p, sheet_id);
    let c = p.tracks(sheet_id).at(ti).clips.at(ci).cloned();
    let ripple = ripples(p, sheet_id, ti, c.start, ripple);
    let old_end = c.end();
    let mut new = c.clone();
    match edge {
        Edge::Tail => new.duration += delta,
        Edge::Head => {
            new.move_head(delta);
            if ripple {
                new.start -= delta;
            }
        }
    }
    check_trimmed(p, was_orig.unwrap_or(&c.clip), &new)?;
    if new.start < 0 {
        return Err(Error::invalid(format!("{id} would start before 0")));
    }
    let by = new.end() - old_end;
    if main && ripple {
        let from = match edge {
            Edge::Tail => old_end,
            Edge::Head => c.start + delta.max(0),
        };
        let steps = Steps::new(&[(from, by)], i64::MAX);
        follow::follow(p, sheet_id, |_, x| match (steps.cut(x), edge) {
            (None, _) => Some(steps.place(x)),
            (_, Edge::Tail) => None,
            (cut, Edge::Head) => cut,
        });
        shift_from(p, sheet_id, ti, old_end, by);
    }
    match edge {
        _ if ripple => {}
        Edge::Tail if delta > 0 => clear_range(p, sheet_id, ti, old_end, new.end()),
        Edge::Head if delta < 0 => clear_range(p, sheet_id, ti, new.start, c.start),
        _ => {}
    }
    let ci = clip_index(p.tracks(sheet_id).at(ti), id);
    p.tracks_mut(sheet_id).clip_mut(ti, ci).set(new);
    p.tracks_mut(sheet_id).clips_mut(ti).resettle(ci);
    if ripple && !main {
        let mut edits: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let rest = (rest.iter())
            .filter_map(|&(track, a, b)| Some((p.tracks(sheet_id).index_of(track)?, a, b)));
        for (ti, start, end) in rest.chain([(ti, c.start, old_end)]).collect::<Vec<_>>() {
            let at = if edge == Edge::Head { start } else { end };
            layers::spanning(p, sheet_id, ti, at, end, by)?;
            layers::shift(p, sheet_id, ti, end, by);
            edits.entry(ti).or_default().push((end, by));
        }
        follow::rows(p, sheet_id, &edits);
    }
    Ok(())
}

pub(crate) fn trim_across(
    p: &mut Project,
    sheet_id: &SheetId,
    edges: &[(ClipId, Edge)],
    by: i64,
) -> Result<()> {
    ripple_across(p, sheet_id, edges, by, &[], &[])
}

pub(super) fn trim_across_from(
    p: &mut Project,
    sheet_id: &SheetId,
    edges: &[(ClipId, Edge)],
    by: i64,
    known: &[(ClipId, Clip)],
) -> Result<()> {
    ripple_across(p, sheet_id, edges, by, &[], known)
}

fn edit_near(
    p: &Project,
    sheet_id: &SheetId,
    ti: usize,
    at: i64,
    least: i64,
    later: &Later,
) -> Option<i64> {
    let (fps, t) = (p.fps(), p.tracks(sheet_id).at(ti));
    let moved = |c: &vidcut_project::model::Placed| {
        let by = later.shift(ti, c.start);
        [c.start + by, c.end() + by]
    };
    let reach = fps.num() / fps.den();
    let near = t.clips.part(
        t.clips.partition_point(|c| moved(c)[1] < at - reach)
            ..t.clips.partition_point(|c| moved(c)[0] <= at + reach),
    );
    let start = t.clips.first().map(|_| 0);
    let cuts = near.placed().flat_map(|c| moved(&c));
    let edits = start.into_iter().chain(cuts);
    let edits = edits.filter(|&x| (x - at).abs() * fps.den() <= fps.num() && x >= least);
    (edits.clone().filter(|&x| x <= at).max()).or_else(|| edits.filter(|&x| x > at).min())
}

fn ripple_across(
    p: &mut Project,
    sheet_id: &SheetId,
    edges: &[(ClipId, Edge)],
    by: i64,
    cut: &[TrackId],
    known: &[(ClipId, Clip)],
) -> Result<()> {
    if by == 0 {
        return Ok(());
    }
    let mut taken: Vec<(TrackId, Timed, Edge)> = Vec::new();
    let mut seen = HashSet::new();
    for &(id, edge) in edges {
        if !seen.insert(id) {
            continue;
        }
        let parts = lookup::linked::parts(p, sheet_id, [id]);
        let lead = parts.leads.first().copied().unwrap_or(id);
        let (ti, ci) = locate(p, sheet_id, lead)?;
        let c = p.tracks_mut(sheet_id).clips_mut(ti).remove(ci);
        seen.insert(lead);
        taken.push((p.tracks(sheet_id).at(ti).id, c, edge));
        for t in linked::take(p, sheet_id, &parts.rest)? {
            seen.insert(t.clip.id);
            taken.push((t.track, t.clip, edge));
        }
    }
    let from = |c: &Timed, edge: Edge| match edge {
        Edge::Tail => c.end(),
        Edge::Head => c.start + (-by).max(0),
    };
    let old = |c: &Timed, edge: Edge| match edge {
        Edge::Tail => c.end(),
        Edge::Head => c.start,
    };
    let Some((first, was, edge)) = edges
        .first()
        .and_then(|(id, _)| taken.iter().find(|(_, c, _)| c.id == *id))
        .map(|(_, c, e)| (from(c, *e), old(c, *e), *e))
    else {
        return Ok(());
    };
    let least = match edge {
        Edge::Tail => (-by).max(0),
        Edge::Head => 0,
    };
    let mut moves = Vec::new();
    for ti in 0..p.tracks(sheet_id).len() {
        let home = taken
            .iter()
            .find(|(t, ..)| *t == p.tracks(sheet_id).at(ti).id);
        if p.tracks(sheet_id).at(ti).locked
            || (home.is_none() && !p.tracks(sheet_id).at(ti).sync_lock)
        {
            continue;
        }
        let edit = (home.is_none() && !cut.contains(&p.tracks(sheet_id).at(ti).id))
            .then(|| edit_near(p, sheet_id, ti, was, least, &Later::default()))
            .flatten()
            .map(|x| match edge {
                Edge::Tail => x,
                Edge::Head => x + (-by).max(0),
            });
        let at = home.map_or(edit.unwrap_or(first), |(_, c, e)| from(c, *e));
        if by < 0 {
            clear_range(p, sheet_id, ti, at + by, at);
        } else {
            split_at(p, sheet_id, ti, at);
        }
        moves.push((ti, at, home.is_some()));
    }
    for (ti, at, home) in moves {
        if home {
            layers::spanning(p, sheet_id, ti, at, at, by)?;
        }
        shift_from(p, sheet_id, ti, at, by);
    }
    subtitles::remap(p, sheet_id, |x| match x {
        x if x >= first => Some(x + by),
        x if x >= first + by => None,
        x => Some(x),
    });
    for (track, mut x, edge) in taken {
        let was = known
            .iter()
            .find(|(id, _)| *id == x.id)
            .map_or_else(|| x.clip.clone(), |(_, c)| c.clone());
        let start = x.start;
        match edge {
            Edge::Tail => x.duration += by,
            Edge::Head => x.move_head(-by),
        }
        x.start = start;
        check_trimmed(p, &was, &x)?;
        linked::put(p, sheet_id, track, x);
    }
    Ok(())
}

fn gap_room(t: TrackView<'_>, ci: usize, edge: Edge, delta: i64, stop: bool) -> i64 {
    let c = t.clips.at(ci);
    let near = |i: Option<usize>| i.filter(|_| stop).and_then(|i| t.clips.get(i));
    match edge {
        Edge::Head => {
            let first = near(ci.checked_sub(1)).map_or(0, |n| n.end() + 1);
            delta.max((first - c.start).min(0))
        }
        Edge::Tail => {
            let last = near(Some(ci + 1)).map_or(i64::MAX, |n| n.start - 1);
            delta.min((last - c.end()).max(0))
        }
    }
}

fn movable(p: &Project, sheet_id: &SheetId, run: &[ClipId], free: bool) -> Vec<(ClipId, ClipId)> {
    let open = |&x: &ClipId| {
        p.find_clip(sheet_id, x)
            .is_some_and(|(ti, _)| !p.tracks(sheet_id).at(ti).locked)
    };
    linked::tied_to_run(p, sheet_id, run)
        .into_iter()
        .filter(|(x, _)| !free || open(x))
        .collect()
}

fn gap_delta(
    p: &Project,
    sheet_id: &SheetId,
    ti: usize,
    ci: usize,
    edge: Edge,
    delta: i64,
    free: bool,
) -> i64 {
    let id = p.tracks(sheet_id).at(ti).clips[ci].id;
    movable(p, sheet_id, &[id], free)
        .iter()
        .filter_map(|&(id, _)| p.find_clip(sheet_id, id))
        .fold(
            gap_room(p.tracks(sheet_id).at(ti), ci, edge, delta, !free),
            |d, (pt, pc)| gap_room(p.tracks(sheet_id).at(pt), pc, edge, d, !free),
        )
}

fn roll_next_to_gap(
    p: &mut Project,
    sheet_id: &SheetId,
    (ti, ci): (usize, usize),
    edge: Edge,
    delta: i64,
    free: bool,
) -> Result<()> {
    let mut c = p.tracks(sheet_id).at(ti).clips.at(ci).cloned();
    let was = c.clone();
    let parts = movable(p, sheet_id, &[c.id], free);
    let delta = gap_delta(p, sheet_id, ti, ci, edge, delta, free);
    let moved = |c: &mut Timed| match edge {
        Edge::Head => c.move_head(delta),
        Edge::Tail => c.duration += delta,
    };
    moved(&mut c);
    check_trimmed(p, &was, &c)?;
    p.tracks_mut(sheet_id).clips_mut(ti).remove(ci);
    clear_range(p, sheet_id, ti, c.start, c.end());
    place(p, sheet_id, ti, c);
    for mut part in linked::take(p, sheet_id, &parts)? {
        let was_part = part.clip.clone();
        moved(&mut part.clip);
        check_trimmed(p, &was_part, &part.clip)?;
        linked::put(p, sheet_id, part.track, part.clip);
    }
    Ok(())
}

pub fn roll(p: &mut Project, sheet_id: &SheetId, id: ClipId, edge: Edge, delta: i64) -> Result<()> {
    let anchor = linked::anchors(p, sheet_id, &[id]);
    let id = anchor.first().copied().unwrap_or(id);
    roll_with(p, sheet_id, id, edge, delta, false)
}

fn roll_with(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    edge: Edge,
    delta: i64,
    free: bool,
) -> Result<()> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let Some((a, b)) = edit_pair(p.tracks(sheet_id).at(ti), ci, edge) else {
        return roll_next_to_gap(p, sheet_id, (ti, ci), edge, delta, free);
    };
    let mut out = p.tracks(sheet_id).at(ti).clips.at(a).cloned();
    let mut inc = p.tracks(sheet_id).at(ti).clips.at(b).cloned();
    let (was_out, was_inc) = (out.clone(), inc.clone());
    let outgoing = out.id;
    let parts = movable(p, sheet_id, &[out.id, inc.id], free);
    out.duration += delta;
    inc.move_head(delta);
    check_trimmed(p, &was_out, &out)?;
    check_trimmed(p, &was_inc, &inc)?;
    p.tracks_mut(sheet_id).clip_mut(ti, a).set(out);
    p.tracks_mut(sheet_id).clip_mut(ti, b).set(inc);
    let taken = linked::take(p, sheet_id, &parts)?;
    for mut part in taken {
        let was_part = part.clip.clone();
        if part.lead == outgoing {
            part.clip.duration += delta;
        } else {
            part.clip.move_head(delta);
        }
        check_trimmed(p, &was_part, &part.clip)?;
        linked::put(p, sheet_id, part.track, part.clip);
    }
    Ok(())
}

pub fn slip(p: &mut Project, sheet_id: &SheetId, id: ClipId, delta: i64) -> Result<()> {
    for id in lookup::linked::with_ties(p, sheet_id, [id]) {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let mut c = p.tracks(sheet_id).at(ti).clips.at(ci).cloned();
        let was = c.clone();
        c.walk(delta);
        check_trimmed(p, &was, &c)?;
        p.tracks_mut(sheet_id).clip_mut(ti, ci).set(c);
    }
    Ok(())
}

pub fn audio_roll(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    edge: Edge,
    delta: i64,
) -> Result<()> {
    let (least, most) = audio_roll_room(p, sheet_id, id, edge)?;
    for s in sound_clips(p, sheet_id, id)? {
        let e = audio_edit(p, sheet_id, s, edge)?;
        for (i, c) in audio_moved(p, sheet_id, &e, delta.clamp(least, most))? {
            p.tracks_mut(sheet_id).clip_mut(e.ti, i).set(c);
        }
    }
    Ok(())
}

fn under_playhead(t: TrackView<'_>, edge: Edge, at: i64) -> Option<usize> {
    match edge {
        Edge::Head => t.clip_at(at),
        Edge::Tail => t.clip_at(at - 1),
    }
}

fn playhead_targets(
    p: &Project,
    sheet_id: &SheetId,
    edge: Edge,
    at: i64,
    ids: &[ClipId],
) -> Result<Vec<ClipId>> {
    if !ids.is_empty() {
        return Ok(ids.to_vec());
    }
    let t = &p.tracks(sheet_id).at(main_index(p, sheet_id));
    let ci =
        under_playhead(*t, edge, at).ok_or_else(|| Error::invalid("no clip under the playhead"))?;
    Ok(vec![t.clips[ci].id])
}

fn roll_targets(
    p: &Project,
    sheet_id: &SheetId,
    edge: Edge,
    at: i64,
    ids: &[ClipId],
) -> Result<Vec<ClipId>> {
    if !ids.is_empty() {
        return Ok(ids.to_vec());
    }
    let found: Vec<ClipId> = p
        .tracks(sheet_id)
        .iter()
        .filter_map(|t| under_playhead(t, edge, at).map(|ci| t.clips[ci].id))
        .collect();
    match found.is_empty() {
        true => Err(Error::invalid("no clip under the playhead")),
        false => Ok(found),
    }
}

fn short_of_source(p: &Project, sheet_id: &SheetId, id: ClipId, edge: Edge, delta: i64) -> bool {
    let Some((ti, ci)) = p.find_clip(sheet_id, id) else {
        return false;
    };
    let t = &p.tracks(sheet_id).at(ti);
    let (ends, delta) = match edit_pair(*t, ci, edge) {
        Some((a, b)) => (vec![(a, false), (b, true)], delta),
        None => (
            vec![(ci, edge == Edge::Head)],
            gap_delta(p, sheet_id, ti, ci, edge, delta, true),
        ),
    };
    let run: Vec<ClipId> = ends.iter().map(|&(k, _)| t.clips[k].id).collect();
    let heads = |id: ClipId| ends.iter().any(|&(k, head)| head && t.clips[k].id == id);
    (run.iter().map(|&id| (id, id)))
        .chain(movable(p, sheet_id, &run, true))
        .filter_map(|(x, lead)| Some((p.clip(sheet_id, x)?.cloned(), heads(lead))))
        .any(|(mut c, head)| {
            let was = c.clone();
            match head {
                true => c.move_head(delta),
                false => c.duration += delta,
            }
            c.duration >= 1 && check_trimmed(p, &was, &c).is_err()
        })
}

fn frames_to_playhead(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    edge: Edge,
    at: i64,
) -> Result<i64> {
    let c = p
        .clip(sheet_id, id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    Ok(match edge {
        Edge::Head => at - c.start,
        Edge::Tail => at - c.end(),
    })
}

pub(crate) fn trim_to(
    p: &mut Project,
    sheet_id: &SheetId,
    edge: Edge,
    at: i64,
    ids: &[ClipId],
    ripple: Option<bool>,
) -> Result<()> {
    for id in playhead_targets(p, sheet_id, edge, at, ids)? {
        let delta = frames_to_playhead(p, sheet_id, id, edge, at)?;
        if delta != 0 {
            trim(p, sheet_id, id, edge, delta, ripple)?;
        }
    }
    Ok(())
}

pub(crate) fn trim_to_across(
    p: &mut Project,
    sheet_id: &SheetId,
    edge: Edge,
    at: i64,
    ids: &[ClipId],
    ripple: bool,
) -> Result<Option<i64>> {
    let found: Vec<ClipId> = match ids.is_empty() {
        false => ids.to_vec(),
        true => (p.tracks(sheet_id).iter())
            .filter(|t| t.auto_select && !t.locked)
            .filter_map(|t| under_playhead(t, edge, at).map(|ci| t.clips[ci].id))
            .collect(),
    };
    if found.is_empty() {
        return Err(Error::invalid("no clip under the playhead"));
    }
    let mut moves = Vec::new();
    for &id in &found {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let c = p.tracks(sheet_id).at(ti).clips.at(ci);
        let frame = if edge == Edge::Head { c.start } else { c.end() };
        let rank = (p.tracks(sheet_id).at(ti).kind == TrackKind::Audio, ti);
        let delta = frames_to_playhead(p, sheet_id, id, edge, at)?;
        moves.push((rank, frame, id, delta));
    }
    unlinked(p, sheet_id, &found, |p| {
        if !ripple {
            for (.., id, delta) in moves.into_iter().filter(|m| m.3 != 0) {
                trim(p, sheet_id, id, edge, delta, Some(false))?;
            }
            return Ok(None);
        }
        moves.sort_by_key(|m| m.0);
        let Some(&(_, frame, _, delta)) = moves.first() else {
            return Ok(None);
        };
        let (group, rest): (Vec<_>, Vec<_>) = moves.into_iter().partition(|m| m.1 == frame);
        let mut cut = Vec::with_capacity(rest.len());
        for (.., id, delta) in rest {
            cut.push(p.tracks(sheet_id).at(locate(p, sheet_id, id)?.0).id);
            if delta != 0 {
                trim(p, sheet_id, id, edge, delta, Some(false))?;
            }
        }
        let edges: Vec<(ClipId, Edge)> = group.into_iter().map(|(.., id, _)| (id, edge)).collect();
        let by = if edge == Edge::Head { -delta } else { delta };
        ripple_across(p, sheet_id, &edges, by, &cut, &[])?;
        Ok((edge == Edge::Head).then_some(frame))
    })
}

fn unlinked<T>(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    edit: impl FnOnce(&mut Project) -> Result<T>,
) -> Result<T> {
    let mut kept = Vec::new();
    for &id in ids {
        let (ti, ci) = locate(p, sheet_id, id)?;
        if let Some(l) = p.tracks_mut(sheet_id).clip_mut(ti, ci).link.take() {
            kept.push((id, l));
        }
    }
    let out = edit(p);
    for (id, l) in kept {
        if let Some((ti, ci)) = p.find_clip(sheet_id, id) {
            p.tracks_mut(sheet_id).clip_mut(ti, ci).link = Some(l);
        }
    }
    out
}

pub fn ripple_gap(
    p: &mut Project,
    sheet_id: &SheetId,
    track: TrackId,
    at: i64,
    edge: Edge,
    by: i64,
) -> Result<()> {
    let ti = (p.tracks(sheet_id).index_of(track))
        .ok_or_else(|| Error::not_found(format!("there is no {track}")))?;
    unlocked(p, sheet_id, ti)?;
    let t = &p.tracks(sheet_id).at(ti);
    let place = t.place();
    let home = t.id;
    let inside = t.clip_at(at).is_some();
    let (a, next) = gap_around(*t, at);
    let (Some(b), false) = (next, inside) else {
        return Err(Error::invalid(format!(
            "{place} has no gap with a clip after it at frame {at}"
        )));
    };
    let a = a.unwrap_or(0);
    let grow = if edge == Edge::Head { -by } else { by };
    if b - a + grow < 0 {
        return Err(Error::invalid(format!("the gap is {} frames long", b - a)));
    }
    let joins = |t: TrackView<'_>| t.id == home || t.sync_lock;
    match (grow < 0, edge) {
        _ if grow == 0 => {}
        (true, Edge::Head) => {
            take_out(p, sheet_id, &[(a, a - grow)], true, joins)?;
        }
        (true, Edge::Tail) => {
            take_out(p, sheet_id, &[(b + grow, b)], true, joins)?;
        }
        (false, Edge::Head) => open_all(p, sheet_id, a, grow, joins),
        (false, Edge::Tail) => open_all(p, sheet_id, b, grow, joins),
    }
    Ok(())
}

pub(crate) fn roll_to(
    p: &mut Project,
    sheet_id: &SheetId,
    edge: Edge,
    at: i64,
    ids: &[ClipId],
) -> Result<()> {
    let targets = roll_targets(p, sheet_id, edge, at, ids)?;
    let main = main_index(p, sheet_id);
    let open = |p: &Project, x: ClipId| {
        p.find_clip(sheet_id, x)
            .map(|(ti, _)| (ti, !p.tracks(sheet_id).at(ti).locked))
    };
    let mut seen = HashSet::new();
    let mut leads = Vec::new();
    for &id in &targets {
        if seen.contains(&id) || open(p, id).is_none_or(|(_, free)| !free) {
            continue;
        }
        let group: Vec<ClipId> = std::iter::once(id)
            .chain(p.tied(sheet_id, id))
            .filter(|&x| open(p, x).is_some_and(|(_, free)| free))
            .collect();
        let lead = group
            .iter()
            .copied()
            .find(|&x| open(p, x).is_some_and(|(ti, _)| ti == main))
            .unwrap_or(id);
        seen.extend(group);
        leads.push(lead);
    }
    for id in leads {
        let delta = frames_to_playhead(p, sheet_id, id, edge, at)?;
        if delta != 0 && !short_of_source(p, sheet_id, id, edge, delta) {
            roll_with(p, sheet_id, id, edge, delta, true)?;
        }
    }
    Ok(())
}

fn by_end(p: &Project, sheet_id: &SheetId, leads: &[ClipId]) -> Result<Vec<Vec<ClipId>>> {
    let mut items: Vec<(i64, i64, ClipId)> = Vec::new();
    for &id in leads {
        let c = p
            .clip(sheet_id, id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        items.push((c.end(), c.start, id));
    }
    items.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    let mut groups: Vec<(i64, Vec<ClipId>)> = Vec::new();
    for (end, _, id) in items {
        match groups.last_mut() {
            Some((g_end, list)) if *g_end == end => list.push(id),
            _ => groups.push((end, vec![id])),
        }
    }
    Ok(groups.into_iter().map(|(_, list)| list).collect())
}

pub fn change_duration(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    frames: i64,
    ripple: Option<bool>,
    extend: bool,
    across: bool,
) -> Result<()> {
    if frames < 1 {
        return Err(Error::invalid("duration must be at least one frame"));
    }
    let size = |p: &Project, id: ClipId| {
        let c = p.clip(sheet_id, id)?;
        let room = p.clip_room(&c, true, p.fps()).unwrap_or(i64::MAX / 4);
        let by = (frames - c.duration).min(room);
        let gap = match extend {
            true => (frames - c.duration - by).max(0),
            false => 0,
        };
        Some(Tail::new(p, sheet_id, id, by, gap))
    };
    let groups = by_end(p, sheet_id, &lookup::linked::leads(p, sheet_id, ids))?;
    if !(across && ripple == Some(true)) {
        let ids = groups.into_iter().flatten().collect();
        return trim_tails(p, sheet_id, ids, ripple, |p, id| Ok(size(p, id)));
    }
    let mut later = Later::default();
    for group in groups {
        let tails: Vec<Tail> = group.iter().filter_map(|&id| size(p, id)).collect();
        let gaps: Vec<(ClipId, i64)> = tails.iter().map(|t| (t.id, t.gap)).collect();
        tails_across(p, sheet_id, tails, &mut later)?;
        gaps_across(p, sheet_id, &gaps, &mut later)?;
    }
    later.settle(p, sheet_id);
    Ok(())
}

fn gap_after(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    frames: i64,
    ripple: Option<bool>,
) -> Result<()> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let c = p.tracks(sheet_id).at(ti).clips.at(ci);
    let end = c.end();
    if !ripples(p, sheet_id, ti, c.start, ripple) {
        return Ok(());
    }
    match ti == main_index(p, sheet_id) {
        true => follow::ripple(p, sheet_id, &[(end, frames)]),
        false => {
            layers::shift(p, sheet_id, ti, end, frames);
            follow::rows(p, sheet_id, &BTreeMap::from([(ti, vec![(end, frames)])]));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refit {
    Keep,
    Ripple,
    RippleAcross,
    Overwrite,
}

impl Refit {
    pub fn of(p: &Project, ripple: Option<bool>, across: bool) -> Self {
        match ripple.unwrap_or(p.settings.ripple_on) {
            true if across => Self::RippleAcross,
            true => Self::Ripple,
            false => Self::Keep,
        }
    }
}

pub(super) fn plain_speed_edit(
    c: Timed<&Clip>,
    speed: f64,
    fit: Refit,
    at: Option<i64>,
) -> Result<(Timed, String)> {
    if !speed.is_finite() || (speed != 0.0 && !Speed::RANGE.contains(&speed.abs())) {
        return Err(Error::invalid(format!(
            "speed {speed} isn't 0 (a freeze frame) or 0.01% to 100000% either way: \
             speed.set also makes a freeze frame from a forward speed under 0.01%"
        )));
    }
    let mut n = c.cloned();
    let span: f64 = c
        .runs(c.start, c.end())
        .into_iter()
        .map(|(a, b)| (b - a) as f64 * c.speed_at(a).abs())
        .sum();
    if speed == 0.0 {
        let k = at
            .filter(|&t| c.start <= t && t < c.end())
            .map_or(0, |t| t - c.start);
        n.set_source_pos(c.play().frame_pos(k));
    } else {
        let (a, b) = (c.sound_at(c.start as f64), c.sound_at(c.end() as f64));
        let from = match speed < 0.0 {
            true => a.max(b),
            false => a.min(b),
        };
        n.set_source_pos(from);
    }
    n.speed = (speed != 1.0).then(|| Speed {
        effect: c.speed.as_ref().and_then(|s| s.effect.clone()),
        ..Speed::constant(speed)
    });
    if fit != Refit::Keep && speed != 0.0 && span != 0.0 {
        n.duration = ((span / speed.abs()) + vidcut_project::pace::TIME_EPS)
            .floor()
            .max(1.0) as i64;
    }
    Ok((n, format!("at {}%", Speed::percent(speed))))
}

pub fn change_speed(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    speed: f64,
    (fit, at): (Refit, Option<i64>),
    timing: KeyTiming,
) -> Result<()> {
    let leads = lookup::speed::changes(p, sheet_id, ids);
    if let (true, Some(id)) = (leads.is_empty(), ids.first()) {
        return Err(Error::invalid(format!(
            "{id} has no source media: it has no speed to change"
        )));
    }
    let edit = |_: &Project, c: Timed<&Clip>| plain_speed_edit(c, speed, fit, at);
    repace(p, sheet_id, &leads, fit, edit, |old, new| {
        if timing == KeyTiming::Stretch && speed != 0.0 && !old.is_frozen() {
            stretch_picture_keys(old, new, speed);
        }
    })
}

fn stretch_picture_keys(old: Timed<&Clip>, new: &mut Timed, speed: f64) {
    let Some(mut pic) = new.picture.clone().filter(|pic| pic.is_keyed()) else {
        return;
    };
    let to = new.source_pos();
    let was = |k: i64| new.key_time(k) - (new.start - old.start) as f64;
    let conv = |k: i64| {
        let mid = old.sound_at(was(k) + 0.5);
        new.key_at(new.start as f64 + (mid - to) / speed - 0.5)
            .round() as i64
    };
    let ratio = |k: i64| old.speed_at(was(k).round() as i64) / speed;
    pic.scale_value_times(&conv, &ratio);
    new.picture = Some(pic);
}

pub(super) fn stretch_clip_keys(old: &Clip, new: &mut Timed) {
    if new.duration == old.duration {
        return;
    }
    let to = new.content_at(new.start);
    let ratio = new.duration as f64 / old.duration.max(1) as f64;
    new.renumber(&Stretched {
        from: to,
        to,
        ratio,
    });
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClipProps {
    pub enabled: Option<bool>,
    pub muted: Option<bool>,
    pub gain_db: Option<f64>,
    pub gain_by: Option<f64>,
    pub pan: Option<f64>,
    pub pan_on: Option<bool>,
    pub equalizer: Option<Option<vidcut_project::sound_sets::EqualizerSet>>,
    pub dialogue_leveler: Option<Option<vidcut_project::sound_sets::DialogueLevelerSet>>,
    pub compressor: Option<Option<vidcut_project::sound_sets::CompressorSet>>,
    pub noise_reduction: Option<Option<vidcut_project::sound_sets::NoiseReductionSet>>,
    pub reverb: Option<Option<vidcut_project::sound_sets::ReverbSet>>,
    pub fade_in: Option<Option<vidcut_project::sound_sets::SoundFadeSet>>,
    pub fade_out: Option<Option<vidcut_project::sound_sets::SoundFadeSet>>,
    pub at: Option<i64>,
    pub name: Option<Option<String>>,
    pub color: Option<Option<String>>,
    pub voice_isolation: Option<f64>,
    pub voice_isolation_on: Option<bool>,
    pub retime: Option<vidcut_project::model::ClipRetime>,
    pub render_cache: Option<vidcut_project::model::ClipCache>,
    pub elastic_wave: Option<vidcut_project::model::ElasticWave>,
    pub channel: Option<u32>,
}

fn one_channel(p: &Project, c: &Clip) -> bool {
    match (c.audio.as_ref(), p.clip_media(c)) {
        (Some(a), Some(m)) => m.info.heard(a).len() == 1,
        _ => false,
    }
}

fn set_channel(p: &mut Project, sheet_id: &SheetId, ids: &[ClipId], n: u32) -> Result<()> {
    let mut targets = Vec::new();
    for &id in ids {
        let c = p
            .clip(sheet_id, id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        if !one_channel(p, &c) {
            return Err(Error::invalid(format!(
                "{id} is not a sound clip of one channel"
            )));
        }
        let info = &p.clip_media(&c).expect("one channel has media").info;
        let (stream, ch) = info.of_embedded(n).ok_or_else(|| {
            Error::invalid(format!(
                "{} has no channel {n} (1..{})",
                c.media().map(|m| m.to_string()).unwrap_or_default(),
                info.embedded_count()
            ))
        })?;
        let channels = match info.stream_channels(stream) {
            0 | 1 => Vec::new(),
            _ => vec![ch],
        };
        targets.push((id, stream, channels.clone()));
        for o in p.tied(sheet_id, id) {
            if let Some(oc) = p.clip(sheet_id, o)
                && oc.media() == c.media()
                && one_channel(p, &oc)
            {
                targets.push((o, stream, channels.clone()));
            }
        }
    }
    for (id, stream, channels) in targets {
        let (ti, ci) = locate(p, sheet_id, id)?;
        if let Some(a) = p.tracks_mut(sheet_id).clip_mut(ti, ci).audio.as_mut() {
            a.stream = stream;
            a.channels = channels;
        }
    }
    Ok(())
}

const FIRST_ISOLATION: f64 = 100.0;

pub(crate) fn checked_isolation(amount: f64) -> Result<f64> {
    if ISOLATION.contains(&amount) {
        Ok(amount)
    } else {
        Err(Error::invalid(format!(
            "voice isolation {amount} is outside {}..{}",
            ISOLATION.start(),
            ISOLATION.end()
        )))
    }
}

pub(crate) fn changed_isolation(
    old: Option<vidcut_project::model::VoiceIsolation>,
    on: Option<bool>,
    amount: Option<f64>,
) -> Option<vidcut_project::model::VoiceIsolation> {
    if on.is_none() && amount.is_none() {
        return old;
    }
    Some(vidcut_project::model::VoiceIsolation {
        on: on.unwrap_or(true),
        amount: amount.or(old.map(|v| v.amount)).unwrap_or(FIRST_ISOLATION),
    })
}

pub fn set_clips(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    props: &ClipProps,
) -> Result<()> {
    if let Some(g) = props.gain_db {
        vidcut_project::keyframes::checked(g)?;
    }
    if props.gain_by.is_some() && props.gain_db.is_some() {
        return Err(Error::usage("give `gain_db` or `gain_by`, not both"));
    }
    let pan = props
        .pan
        .map(vidcut_project::keyframes::clamped_pan)
        .transpose()?;
    if let Some(Some(set)) = &props.equalizer {
        vidcut_project::equalizer::check(set)?;
    }
    if let Some(Some(set)) = &props.dialogue_leveler {
        vidcut_project::leveler::check(set)?;
    }
    if let Some(Some(set)) = &props.compressor {
        vidcut_project::compressor::check(set)?;
    }
    if let Some(Some(set)) = &props.noise_reduction {
        vidcut_project::noise_reduction::check(set)?;
    }
    if let Some(Some(set)) = &props.reverb {
        vidcut_project::reverb::check(set)?;
    }
    if let Some(Some(c)) = &props.color {
        check_clip_color(c)?;
    }
    if let Some(n) = props.channel {
        set_channel(p, sheet_id, ids, n)?;
    }
    let sound = props.muted.is_some()
        || props.gain_db.is_some()
        || props.pan.is_some()
        || props.pan_on.is_some()
        || props.equalizer.is_some()
        || props.dialogue_leveler.is_some()
        || props.compressor.is_some()
        || props.noise_reduction.is_some()
        || props.reverb.is_some()
        || props.fade_in.is_some()
        || props.fade_out.is_some()
        || props.voice_isolation.is_some()
        || props.voice_isolation_on.is_some()
        || props.elastic_wave.is_some();
    let heard = match sound {
        true => lookup::linked::sounds(p, sheet_id, ids),
        false => Vec::new(),
    };
    if props.gain_db.is_some() {
        keyframes::check_keyed_gain(p, sheet_id, &heard, props.at)?;
    }
    if props.pan.is_some() {
        keyframes::check_keyed_pan(p, sheet_id, &heard, props.at)?;
    }
    for &id in ids {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let mut c = p.tracks_mut(sheet_id).clip_mut(ti, ci);
        if let Some(e) = props.enabled {
            c.enabled = e;
        }
        if let Some(n) = &props.name {
            c.name = n.clone();
        }
        if let Some(color) = &props.color {
            c.color = color.clone();
        }
        if let Some(r) = props.retime {
            if !c.video || c.media().is_none() {
                return Err(Error::invalid(format!("{id} has no picture of its media")));
            }
            c.retime = r;
        }
        if let Some(r) = props.render_cache {
            if !c.video || c.media().is_none() {
                return Err(Error::invalid(format!("{id} has no picture of its media")));
            }
            c.render_cache = r;
        }
    }
    let mut flips = Vec::new();
    for &id in &heard {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let channels = p.tracks(sheet_id).at(ti).format.channels();
        let mut c = p.tracks_mut(sheet_id).clip_mut(ti, ci);
        let at = props.at.map(|t| c.view().content_at(t));
        let duration = c.duration;
        {
            let a = c
                .audio
                .as_mut()
                .ok_or_else(|| Error::invalid(format!("{id} has no audio")))?;
            if let Some(m) = props.muted {
                a.muted = m;
            }
            if let Some(w) = props.elastic_wave {
                if a.elastic_wave.is_off() != w.is_off() {
                    flips.push((id, w.is_off()));
                }
                a.elastic_wave = w;
            }
            match (pan, at) {
                (Some(pan), Some(frame)) if a.is_pan_keyed() => {
                    vidcut_project::keyframes::put_value(&mut a.pan_keys, frame, pan);
                }
                (Some(_), None) if a.is_pan_keyed() => {}
                (Some(pan), _) => a.pan = pan,
                (None, _) => {}
            }
            if let Some(on) = props.pan_on {
                a.pan_on = on;
            }
            if let Some(change) = &props.equalizer {
                a.equalizer = change
                    .as_ref()
                    .map(|set| vidcut_project::equalizer::patched(a.equalizer.as_ref(), set))
                    .transpose()?;
            }
            if let Some(change) = &props.dialogue_leveler {
                a.dialogue_leveler = change
                    .as_ref()
                    .map(|set| vidcut_project::leveler::patched(a.dialogue_leveler, set))
                    .transpose()?;
            }
            if let Some(change) = &props.compressor {
                a.compressor = change
                    .as_ref()
                    .map(|set| vidcut_project::compressor::patched(a.compressor, set))
                    .transpose()?;
            }
            if let Some(change) = &props.noise_reduction {
                a.noise_reduction = change
                    .as_ref()
                    .map(|set| vidcut_project::noise_reduction::patched(a.noise_reduction, set))
                    .transpose()?;
            }
            if let Some(change) = &props.reverb {
                let reverb = change
                    .as_ref()
                    .map(|set| vidcut_project::reverb::patched(a.reverb, set))
                    .transpose()?;
                if reverb.is_some_and(|r| r.on) && channels > vidcut_project::reverb::MOST_CHANNELS
                {
                    return Err(Error::invalid(format!(
                        "{id} is on a track of {channels} channels: a Reverb takes 2 at most"
                    )));
                }
                a.reverb = reverb;
            }
            match (props.gain_db, at) {
                (Some(g), Some(frame)) if a.is_keyed() => {
                    vidcut_project::keyframes::put_value(&mut a.gain_keys, frame, g);
                }
                (Some(_), None) if a.is_keyed() => {}
                (Some(g), _) => a.gain_db = g,
                (None, _) => {}
            }
            a.voice_isolation = changed_isolation(
                a.voice_isolation,
                props.voice_isolation_on,
                props.voice_isolation,
            );
            if let Some(change) = &props.fade_in {
                a.fade_in = change
                    .as_ref()
                    .map(|set| vidcut_project::fades::patched(a.fade_in, set))
                    .transpose()?;
            }
            if let Some(change) = &props.fade_out {
                a.fade_out = change
                    .as_ref()
                    .map(|set| vidcut_project::fades::patched(a.fade_out, set))
                    .transpose()?;
            }
            if props.fade_in.is_some() || props.fade_out.is_some() {
                vidcut_project::fades::fitted(id, a, duration)?;
            }
        }
    }
    if let Some(by) = props.gain_by {
        let mut raised = false;
        for id in lookup::linked::sounds(p, sheet_id, ids) {
            let (ti, ci) = locate(p, sheet_id, id)?;
            if let Some(a) = p.tracks_mut(sheet_id).clip_mut(ti, ci).audio.as_mut() {
                a.raise(by);
                raised = true;
            }
        }
        if !raised {
            return Err(Error::invalid("none of these clips has sound"));
        }
    }
    for (id, off) in flips {
        speed::relength(p, sheet_id, id, off)?;
    }
    Ok(())
}

pub(crate) fn extend_to_media_end(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    ripple: Option<bool>,
    across: bool,
) -> Result<()> {
    for &id in &lookup::linked::leads(p, sheet_id, ids) {
        let c = p
            .clip(sheet_id, id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        if !c.is_generator() && !c.is_frozen() && p.source_limit_at(&c, p.fps()).is_none() {
            let id = c.media().map(|m| m.to_string()).unwrap_or_default();
            return Err(Error::not_found(format!("no media {id}")));
        }
    }
    let room = |p: &Project, id: ClipId| -> Result<Option<Tail>> {
        let Some(c) = (p.clip(sheet_id, id)).filter(|c| !c.is_generator() && !c.is_frozen()) else {
            return Ok(None);
        };
        let room = p.clip_room(&c, true, p.fps()).ok_or_else(|| {
            Error::not_found(format!(
                "no media {}",
                c.media().map(|m| m.to_string()).unwrap_or_default()
            ))
        })?;
        Ok(Some(Tail::new(p, sheet_id, id, room, 0)))
    };
    let groups = by_end(p, sheet_id, &lookup::linked::leads(p, sheet_id, ids))?;
    if !(across && ripple == Some(true)) {
        let ids = groups.into_iter().flatten().collect();
        return trim_tails(p, sheet_id, ids, ripple, |p, id| room(p, id));
    }
    let mut later = Later::default();
    for group in groups {
        let tails = group.iter().filter_map(|&id| room(p, id).transpose());
        let tails = tails.collect::<Result<_>>()?;
        tails_across(p, sheet_id, tails, &mut later)?;
    }
    later.settle(p, sheet_id);
    Ok(())
}

pub(crate) fn set_marks(
    p: &mut Project,
    sheet_id: &SheetId,
    part: Option<MarkPart>,
    mark_in: Option<Option<i64>>,
    mark_out: Option<Option<i64>>,
) -> Result<()> {
    let marks = p.marks(sheet_id).with(part, mark_in, mark_out);
    for pair in [marks.video(), marks.audio()] {
        ordered(pair)?;
        if pair.mark_in.is_some_and(|i| i < 0) || pair.mark_out.is_some_and(|o| o < 1) {
            return Err(Error::invalid("marks must be on the timeline"));
        }
    }
    *p.marks_mut(sheet_id) = marks;
    if let Some(t) = p.timeline_of_mut(sheet_id)
        && t.render == vidcut_project::model::RenderRange::Filtered
    {
        t.render = vidcut_project::model::RenderRange::InOut;
    }
    Ok(())
}

fn check_track_color(color: &str) -> Result<()> {
    if track_colors().iter().any(|(c, _)| *c == color) {
        return Ok(());
    }
    let names: Vec<&str> = track_colors().iter().map(|(c, _)| *c).collect();
    Err(Error::invalid(format!(
        "\"{color}\" isn't a track color. Use one of these: {}",
        names.join(", ")
    )))
}

pub fn leave_out(
    p: &mut Project,
    media: MediaId,
    spans: &[(i64, i64)],
    back: bool,
) -> Result<Vec<(i64, i64)>> {
    let m = p
        .pooled(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
    let frames = p.clip_frames(m);
    for &(a, b) in spans {
        if a >= b || a < 0 || b > frames {
            return Err(Error::invalid(format!(
                "{a}..{b} isn't inside {media} (0..{frames})"
            )));
        }
    }
    let m = p.media.get_mut(media).expect("found above");
    let mut all: Vec<(i64, i64)> = match back {
        true => m
            .left_out
            .iter()
            .flat_map(|&(a, b)| vidcut_project::model::uncovered(a, b, spans))
            .collect(),
        false => m.left_out.iter().chain(spans).copied().collect(),
    };
    all.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (a, b) in all {
        match merged.last_mut() {
            Some((_, e)) if a <= *e => *e = (*e).max(b),
            _ => merged.push((a, b)),
        }
    }
    m.left_out.clone_from(&merged);
    Ok(merged)
}

pub(crate) fn set_media_color_space(
    p: &mut Project,
    ids: &[MediaId],
    space: ColorSpace,
) -> Result<()> {
    for id in ids {
        let m = p
            .media
            .iter_mut()
            .find(|m| m.id == *id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
        if m.info.video.is_none() {
            return Err(Error::invalid(format!("{id} has no pictures")));
        }
        m.color_space = space;
    }
    Ok(())
}

pub(crate) fn set_media_input_lut(
    p: &mut Project,
    ids: &[MediaId],
    lut: Option<PathBuf>,
) -> Result<()> {
    for id in ids {
        let m = p
            .media
            .iter_mut()
            .find(|m| m.id == *id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
        if m.info.video.is_none() {
            return Err(Error::invalid(format!("{id} has no pictures")));
        }
        m.input_lut.clone_from(&lut);
    }
    Ok(())
}

pub(crate) fn set_media_alpha_mode(
    p: &mut Project,
    ids: &[MediaId],
    mode: AlphaMode,
) -> Result<()> {
    for id in ids {
        let m = p
            .media
            .iter_mut()
            .find(|m| m.id == *id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
        if !m.info.video.as_ref().is_some_and(|v| v.alpha) {
            return Err(Error::invalid(format!("{id} has no alpha channel")));
        }
        m.alpha_mode = mode;
    }
    Ok(())
}

pub(crate) fn ai_retimes(
    p: &Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
) -> Vec<vidcut_project::model::Retime> {
    let mut out = Vec::new();
    for c in ids
        .iter()
        .filter_map(|&id| p.clip(sheet_id, id))
        .filter(|c| c.video)
    {
        let Some(m) = p.clip_media(&c) else {
            continue;
        };
        for (a, _) in c.runs(c.start, c.end()) {
            let r = vidcut_project::pace::retime_of(c, a, m, &p.flat_settings());
            if r.ai() && !out.contains(&r) {
                out.push(r);
            }
        }
    }
    out
}

pub(crate) fn smooth_retimes(
    p: &Project,
    sheet_id: &SheetId,
) -> Vec<vidcut_project::model::Retime> {
    let mut out = Vec::new();
    for t in p.tracks(sheet_id).iter().flat_map(|t| &t.head.transitions) {
        if let Some(vidcut_project::model::PictureTransition::SmoothCut { process, .. }) =
            vidcut_project::transitions::kind_of(t)
        {
            let r = process.retime();
            if r.ai() && !out.contains(&r) {
                out.push(r);
            }
        }
    }
    out
}

pub(crate) fn set_media_upscale(p: &mut Project, ids: &[MediaId], set: UpscaleSet) -> Result<()> {
    for id in ids {
        let m = p
            .media
            .iter_mut()
            .find(|m| m.id == *id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
        if m.info.video.is_none() {
            return Err(Error::invalid(format!("{id} has no pictures")));
        }
        let s = &mut m.upscale;
        s.on = set.on.unwrap_or(s.on);
        s.sharpness = set.sharpness.unwrap_or(s.sharpness);
        s.upscaler = set.upscaler.unwrap_or(s.upscaler);
    }
    Ok(())
}

pub(crate) fn set_media_color(
    p: &mut Project,
    ids: &[MediaId],
    color: Option<String>,
) -> Result<()> {
    if let Some(c) = &color {
        check_clip_color(c)?;
    }
    for id in ids {
        let m = p
            .media
            .iter_mut()
            .find(|m| m.id == *id)
            .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
        m.color.clone_from(&color);
    }
    Ok(())
}

pub(super) fn check_flag(color: &str) -> Result<()> {
    match MARKER_COLORS.contains(&color) {
        true => Ok(()),
        false => Err(Error::invalid(format!(
            "unknown flag color {color:?}; use one of {}",
            MARKER_COLORS.join(", ")
        ))),
    }
}

fn flagged(p: &mut Project, id: MediaId) -> Result<&mut Media> {
    (p.media.get_mut(id))
        .filter(|m| !m.removed)
        .ok_or_else(|| Error::not_found(format!("no media {id}")))
}

pub fn add_flag(p: &mut Project, ids: &[MediaId], color: &str) -> Result<()> {
    check_flag(color)?;
    for id in ids {
        let m = flagged(p, *id)?;
        if !m.flags.iter().any(|f| f == color) {
            m.flags.push(color.to_string());
            m.flags
                .sort_by_key(|f| MARKER_COLORS.iter().position(|c| c == f));
        }
    }
    Ok(())
}

pub(crate) fn clear_flags(p: &mut Project, ids: &[MediaId], color: Option<&str>) -> Result<()> {
    if let Some(c) = color {
        check_flag(c)?;
    }
    for id in ids {
        flagged(p, *id)?
            .flags
            .retain(|f| color.is_some_and(|c| c != f));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn add_marker(
    p: &mut Project,
    sheet_id: &SheetId,
    at: i64,
    duration: i64,
    name: String,
    color: Option<String>,
    note: String,
    keywords: Vec<String>,
) -> Result<MarkerId> {
    let k = NewMarker {
        kept: None,
        at,
        duration,
        name,
        color,
        note,
        keywords,
    };
    Ok(add_markers(p, sheet_id, vec![k])?.remove(0))
}

fn marker_ids(p: &Project, sheet_id: &SheetId) -> HashSet<MarkerId> {
    let on_clips = p.tracks(sheet_id).iter().flat_map(|t| t.every_clip());
    let markers = (p.markers(sheet_id).iter())
        .chain(p.media.iter().flat_map(|m| &m.markers))
        .chain(on_clips.flat_map(|c| &c.clip.markers));
    markers.map(|m| m.id).collect()
}

pub(crate) fn build_markers(
    p: &mut Project,
    sheet_id: &SheetId,
    markers: Vec<NewMarker>,
) -> Result<Vec<Marker>> {
    let mut taken = match markers.iter().any(|k| k.kept.is_some()) {
        true => marker_ids(p, sheet_id),
        false => HashSet::new(),
    };
    let mut out = Vec::with_capacity(markers.len());
    for k in markers {
        let marker = new_marker(p, k, &taken)?;
        taken.insert(marker.id);
        out.push(marker);
    }
    out.sort_by_key(|k| k.at);
    Ok(out)
}

pub(crate) fn add_markers(
    p: &mut Project,
    sheet_id: &SheetId,
    markers: Vec<NewMarker>,
) -> Result<Vec<MarkerId>> {
    let built = build_markers(p, sheet_id, markers)?;
    let ids: Vec<MarkerId> = built.iter().map(|m| m.id).collect();
    p.markers_mut(sheet_id).extend(built);
    p.markers_mut(sheet_id).sort_by_key(|k| k.at);
    Ok(ids)
}

pub(crate) fn add_source_marker(p: &mut Project, media: MediaId, k: NewMarker) -> Result<MarkerId> {
    let m = p
        .pooled(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
    let frames = p.clip_limit(m);
    if k.at >= frames {
        return Err(Error::invalid(format!(
            "marker at frame {} is past the end of {media} ({frames} frames)",
            k.at
        )));
    }
    let marker = new_marker(p, k, &HashSet::new())?;
    let id = marker.id;
    let m = p
        .media
        .get_mut(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
    m.markers.push(marker);
    m.markers.sort_by_key(|k| k.at);
    Ok(id)
}

pub(crate) fn add_clip_marker(
    p: &mut Project,
    sheet_id: &SheetId,
    clip_id: ClipId,
    mut k: NewMarker,
) -> Result<MarkerId> {
    let found = p.tracks(sheet_id).find(clip_id);
    let at = found.ok_or_else(|| Error::not_found(format!("no clip {clip_id}")))?;
    let c = p.tracks(sheet_id).clip(clip_id).expect("found above");
    if k.at < c.start || k.at >= c.end() {
        return Err(Error::invalid(format!(
            "marker at frame {} is outside clip {clip_id} ({}..{})",
            k.at,
            c.start,
            c.end()
        )));
    }
    k.at = c.source_at(k.at).max(0);
    let marker = new_marker(p, k, &HashSet::new())?;
    let id = marker.id;
    let mut c = p.tracks_mut(sheet_id).edit(at);
    c.markers.push(marker);
    c.markers.sort_by_key(|k| k.at);
    Ok(id)
}

fn markers_with<'a>(
    p: &'a mut Project,
    sheet_id: &SheetId,
    id: MarkerId,
) -> Result<&'a mut Vec<Marker>> {
    if p.markers(sheet_id).iter().any(|k| k.id == id) {
        return Ok(p.markers_mut(sheet_id));
    }
    let in_media = (p.media.iter()).position(|m| m.markers.iter().any(|k| k.id == id));
    if let Some(i) = in_media {
        return (p.media.iter_mut().nth(i).map(|m| &mut m.markers))
            .ok_or_else(|| Error::not_found(format!("no marker {id}")));
    }
    let found = p.tracks_mut(sheet_id).markers_with(id);
    found.ok_or_else(|| Error::not_found(format!("no marker {id}")))
}

pub(crate) fn move_marker(
    p: &mut Project,
    sheet_id: &SheetId,
    id: MarkerId,
    to: i64,
) -> Result<()> {
    if to < 0 {
        return Err(Error::invalid("marker before 0"));
    }
    let list = markers_with(p, sheet_id, id)?;
    if let Some(k) = list.iter_mut().find(|k| k.id == id) {
        k.at = to;
    }
    list.sort_by_key(|k| k.at);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn set_marker(
    p: &mut Project,
    sheet_id: &SheetId,
    id: MarkerId,
    name: Option<String>,
    color: Option<String>,
    note: Option<String>,
    keywords: Option<Vec<String>>,
    duration: Option<i64>,
) -> Result<()> {
    if let Some(c) = &color {
        check_marker_color(c)?;
    }
    if let Some(d) = duration {
        check_duration(d)?;
    }
    let k = markers_with(p, sheet_id, id)?
        .iter_mut()
        .find(|k| k.id == id)
        .ok_or_else(|| Error::not_found(format!("no marker {id}")))?;
    if let Some(d) = duration {
        k.duration = d;
    }
    if let Some(n) = name {
        k.name = n;
    }
    if let Some(c) = color {
        k.color = c;
    }
    if let Some(n) = note {
        k.note = n;
    }
    if let Some(kw) = keywords {
        k.keywords = clean_keywords(kw);
    }
    Ok(())
}

pub(crate) fn remove_marker(p: &mut Project, sheet_id: &SheetId, id: MarkerId) -> Result<()> {
    markers_with(p, sheet_id, id)?.retain(|k| k.id != id);
    Ok(())
}

pub fn create_subclip(
    p: &mut Project,
    media: MediaId,
    (a, b): (i64, i64),
    name: &str,
    bin: Option<&str>,
    now_ms: u64,
) -> Result<MediaId> {
    let m = p
        .pooled(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
    if m.subtitles.is_some() {
        return Err(Error::invalid(format!("{media} is a subtitle file")));
    }
    if m.font.is_some() {
        return Err(Error::invalid(format!("{media} is a font file")));
    }
    let frames = p.clip_limit(m);
    if a < 0 || b > frames || b <= a {
        return Err(Error::invalid(format!(
            "subclip {a}..{b} is outside {media} ({frames} frames)"
        )));
    }
    if let Some(bin) = bin.filter(|b| !has_bin(p, b)) {
        return Err(Error::not_found(format!(
            "no bin {bin:?}; add it with bins.add"
        )));
    }
    let start = p.subclip_span(m).map_or(0, |s| s.0) + a;
    let base = m.clone();
    let id = p.alloc_media_id();
    let sub = Media {
        id,
        name: name.to_string(),
        imported_ms: now_ms,
        bin: bin.map_or_else(|| base.bin.clone(), str::to_string),
        marks: Default::default(),
        left_out: Vec::new(),
        markers: Vec::new(),
        subclip: Some(Subclip {
            start,
            end: start + b - a,
            rate: base.rate(p.settings.fps),
        }),
        ..base
    };
    p.media.push(sub);
    p.speakers.share(media, id);
    Ok(id)
}

pub(crate) fn is_date(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    let [year, month, day] = parts[..] else {
        return false;
    };
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(year, 4) || !digits(month, 2) || !digits(day, 2) {
        return false;
    }
    let number = |s: &str| s.parse::<u32>().unwrap_or(0);
    let (year, month, day) = (number(year), number(month), number(day));
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=last).contains(&day)
}

fn shift_source(c: &mut Clip, (per, file_by): (vidcut_project::time::Rational, i64)) {
    let old_in = c.source_in;
    let delta = vidcut_project::pace::at_rate(file_by as f64, per);
    c.set_source_pos(c.source_pos() + delta);
    let by = c.source_in - old_in;
    motion::shift(c, file_by);
    if let Some(k) = c.picture.as_mut().and_then(|x| x.composition.as_mut()) {
        k.start += file_by;
    }
    let steady = c.picture.as_mut().and_then(|x| x.stabilization.as_mut());
    if let Some(m) = steady.and_then(|s| s.made.as_mut()) {
        m.first += file_by;
    }
    if c.speed.is_none() {
        c.renumber(&Moved(by));
    }
}

fn shift_clips(tracks: &mut Tracks, media: MediaId, by: (vidcut_project::time::Rational, i64)) {
    tracks.each_clip(
        |c| c.media() == Some(media),
        |c| {
            if c.media() == Some(media) {
                shift_source(c, by);
            }
        },
    );
}

pub(crate) fn set_subclip_limits(
    p: &mut Project,
    sheet_id: &SheetId,
    media: MediaId,
    (a, b): (i64, i64),
) -> Result<()> {
    let m = p
        .pooled(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
    let Some((first, end)) = p.subclip_span(m) else {
        return Err(Error::invalid(format!("{media} is not a subclip")));
    };
    let frames = p.whole_clip_frames(m);
    if a < 0 || b > frames || b <= a {
        return Err(Error::invalid(format!(
            "subclip {a}..{b} is outside the file of {media} ({frames} frames)"
        )));
    }
    let (by, len, more) = (first - a, b - a, b - end);
    let rate = m.rate(p.settings.fps);
    let project = p.settings.fps;
    let clip_outside = |tracks: &Tracks, fps: vidcut_project::time::Rational| -> Option<ClipId> {
        if m.is_still() {
            return None;
        }
        let old_limit = if m.is_sound() {
            vidcut_project::pace::at_rate((end - first) as f64, fps.over(rate))
        } else {
            (end - first) as f64
        };
        let new_limit = if m.is_sound() {
            vidcut_project::pace::at_rate((b - a) as f64, fps.over(rate))
        } else {
            (b - a) as f64
        };
        let per = if m.is_sound() {
            vidcut_project::time::Rational::ONE
        } else {
            rate.over(fps)
        };
        let delta = vidcut_project::pace::at_rate(by as f64, fps.over(rate));
        let shifted = |c: &Clip| {
            let (new_in, new_phase) =
                vidcut_project::pace::split_source_pos(c.source_pos() + delta);
            let old_play = vidcut_project::pace::ClipPlay::new(c.source_in, c.phase, c.pace(), per);
            let new_play = vidcut_project::pace::ClipPlay::new(new_in, new_phase, c.pace(), per);
            (old_play.fits(c.duration, old_limit, vidcut_project::pace::Fit::Part)
                && !new_play.fits(c.duration, new_limit, vidcut_project::pace::Fit::Part))
                || (0..c.duration).any(|k| {
                    old_play.frame_overlaps(k, old_limit) && !new_play.frame_overlaps(k, new_limit)
                })
        };
        for c in tracks.every_clip() {
            if c.media() != Some(media) {
                continue;
            }
            let h = c.heard();
            if shifted(&h) {
                return Some(c.id);
            }
        }
        None
    };
    let outside = clip_outside(p.tracks(sheet_id), p.fps())
        .or_else(|| (p.timelines.iter()).find_map(|t| clip_outside(&t.sheet.tracks, t.sheet.fps)))
        .or_else(|| {
            p.compounds
                .iter()
                .find_map(|k| clip_outside(&k.sheet.tracks, k.sheet.fps))
        });
    if !m.is_still()
        && let Some(c) = outside
    {
        return Err(Error::invalid(format!(
            "{c} uses frames of {media} outside {a}..{b}"
        )));
    }
    let per = project.over(rate);
    let (head, tail) = (
        (by as f64 * per.as_f64()).round() as i64,
        (more as f64 * per.as_f64()).round() as i64,
    );
    for g in &mut p.groups {
        let id = g.id;
        for c in g.rows.iter_mut().flat_map(|r| &mut r.clips) {
            if c.media == media {
                c.head += head;
                c.tail += tail;
                if c.head < 0 || c.tail < 0 {
                    return Err(Error::invalid(format!(
                        "sync group {id} uses frames of {media} outside {a}..{b}"
                    )));
                }
            }
        }
    }
    shift_clips(&mut p.draft.tracks, media, (project.over(rate), by));
    for t in &mut p.timelines {
        let per = t.sheet.fps.over(rate);
        shift_clips(&mut t.sheet.tracks, media, (per, by));
    }
    for k in &mut p.compounds {
        let per = k.sheet.fps.over(rate);
        shift_clips(&mut k.sheet.tracks, media, (per, by));
    }
    let m = p
        .media
        .get_mut(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
    m.marks.mark_in = m
        .marks
        .mark_in
        .map(|f| f + by)
        .filter(|f| (0..len).contains(f));
    m.marks.mark_out = m
        .marks
        .mark_out
        .map(|f| f + by)
        .filter(|f| (1..=len).contains(f));
    for k in &mut m.markers {
        k.at += by;
    }
    for v in &mut m.remote_versions {
        let per = v.fps().over(rate);
        if let Some(g) = &mut v.raw_mut().grade {
            g.renumber(&Moved((by * per.num()).div_euclid(per.den())));
        }
    }
    for (x, y) in &mut m.left_out {
        *x += by;
        *y += by;
    }
    m.subclip = Some(Subclip {
        start: a,
        end: b,
        rate,
    });
    Ok(())
}

pub(crate) fn use_full_extents(p: &mut Project, sheet_id: &SheetId, media: MediaId) -> Result<()> {
    let m = p
        .pooled(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
    let frames = p.whole_clip_frames(m);
    set_subclip_limits(p, sheet_id, media, (0, frames))
}

pub(crate) fn set_media_marks(
    p: &mut Project,
    media: MediaId,
    part: Option<MarkPart>,
    mark_in: Option<Option<i64>>,
    mark_out: Option<Option<i64>>,
) -> Result<()> {
    let m = p
        .pooled(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
    let what = media.to_string();
    let marks = merged_marks(&m.marks, part, mark_in, mark_out, p.clip_limit(m), &what)?;
    let m = p.media.get_mut(media).expect("found");
    m.marks = marks;
    Ok(())
}

pub(crate) fn merged_marks(
    held: &vidcut_project::model::Marks,
    part: Option<MarkPart>,
    mark_in: Option<Option<i64>>,
    mark_out: Option<Option<i64>>,
    frames: i64,
    what: &str,
) -> Result<vidcut_project::model::Marks> {
    let marks = held.with(part, mark_in, mark_out);
    for pair in [marks.video(), marks.audio()] {
        ordered(pair)?;
        if pair.mark_in.is_some_and(|i| i < 0 || i >= frames)
            || pair.mark_out.is_some_and(|o| o < 1 || o > frames)
        {
            return Err(Error::invalid(format!(
                "source marks must be inside {what} (0..{frames} frames)"
            )));
        }
    }
    Ok(marks)
}

fn ordered(pair: vidcut_project::model::MarkPair) -> Result<()> {
    match (pair.mark_in, pair.mark_out) {
        (Some(i), Some(o)) if i >= o => {
            Err(Error::invalid(format!("In ({i}) must be before Out ({o})")))
        }
        _ => Ok(()),
    }
}

fn mirrored_piece(
    entries: &[vidcut_project::tape::TapeEntry],
    marks: &vidcut_project::model::TapeMarks,
) -> Option<vidcut_project::tape::SpanPiece> {
    let (a, b) = vidcut_project::tape::active_span(entries, marks.mark_in, marks.mark_out)?;
    let mut pieces = vidcut_project::tape::span_pieces(entries, a, b);
    (pieces.len() == 1).then(|| pieces.remove(0))
}

fn clip_span(p: &Project, piece: &vidcut_project::tape::SpanPiece) -> (i64, i64) {
    match p.media(piece.media) {
        Some(m) => p.clip_span(m, piece.range),
        None => piece.range,
    }
}

fn clear_owned_mirror(
    p: &mut Project,
    marks: &vidcut_project::model::TapeMarks,
    entries: &[vidcut_project::tape::TapeEntry],
) {
    let Some(piece) = mirrored_piece(entries, marks) else {
        return;
    };
    let (a, b) = clip_span(p, &piece);
    let Some(m) = p.media.get_mut(piece.media) else {
        return;
    };
    if marks.mark_in.is_some() && m.marks.mark_in == Some(a) {
        m.marks.mark_in = None;
    }
    if marks.mark_out.is_some() && m.marks.mark_out == Some(b) {
        m.marks.mark_out = None;
    }
}

fn write_mirror(
    p: &mut Project,
    marks: &vidcut_project::model::TapeMarks,
    entries: &[vidcut_project::tape::TapeEntry],
) -> Result<()> {
    let Some(piece) = mirrored_piece(entries, marks) else {
        return Ok(());
    };
    let (a, b) = clip_span(p, &piece);
    set_media_marks(
        p,
        piece.media,
        None,
        marks.mark_in.map(|_| Some(a)),
        marks.mark_out.map(|_| Some(b)),
    )
}

pub(crate) fn set_tape_marks(
    p: &mut Project,
    new_in: Option<i64>,
    new_out: Option<i64>,
    order: &[MediaId],
    entries: &[vidcut_project::tape::TapeEntry],
) -> Result<()> {
    let tape_end = entries.last().map(|e| e.start + e.frames).unwrap_or(0);
    if tape_end <= 0 {
        return Err(Error::invalid("no media to mark"));
    }
    let same_order = p.tape_marks.order == order;
    let mut marks = if same_order {
        p.tape_marks.clone()
    } else {
        vidcut_project::model::TapeMarks::default()
    };
    let previous = marks.clone();
    if let Some(i) = new_in {
        marks.mark_in = Some(i);
    }
    if let Some(o) = new_out {
        marks.mark_out = Some(o);
    }
    if marks.mark_in.is_some_and(|i| !(0..tape_end).contains(&i))
        || marks.mark_out.is_some_and(|o| o < 1 || o > tape_end)
    {
        return Err(Error::invalid(format!(
            "tape marks must lie on the tape (0..{tape_end} frames)"
        )));
    }
    if let (Some(i), Some(o)) = (marks.mark_in, marks.mark_out)
        && i >= o
    {
        return Err(Error::invalid(format!("In ({i}) must be before Out ({o})")));
    }
    marks.order = order.to_vec();
    if same_order {
        clear_owned_mirror(p, &previous, entries);
    } else if !p.tape_marks.order.is_empty() {
        let old = p.tape_marks.clone();
        if let Ok(old_entries) = vidcut_project::tape::entries(p, &old.order, p.fps()) {
            clear_owned_mirror(p, &old, &old_entries);
        }
    }
    write_mirror(p, &marks, entries)?;
    p.tape_marks = marks;
    Ok(())
}

pub(crate) fn clear_tape_marks(p: &mut Project, media: Option<MediaId>) -> Result<()> {
    let previous = std::mem::take(&mut p.tape_marks);
    let crossed = if previous.order.is_empty() {
        false
    } else if let Ok(entries) = vidcut_project::tape::entries(p, &previous.order, p.fps()) {
        let crossed =
            vidcut_project::tape::crossing_span(&entries, previous.mark_in, previous.mark_out)
                .is_some();
        if !crossed {
            clear_owned_mirror(p, &previous, &entries);
        }
        crossed
    } else {
        false
    };
    if !crossed && let Some(media) = media {
        set_media_marks(p, media, None, Some(None), Some(None))?;
    }
    Ok(())
}

pub(crate) fn copy_range_on(
    p: &Project,
    sheet_id: &SheetId,
    a: i64,
    b: i64,
    auto_select: bool,
) -> Result<Vec<TrackClip>> {
    if a >= b {
        return Err(Error::usage(format!("empty range {a}..{b}")));
    }
    let mut q = p.clone();
    let mut out = Vec::new();
    for ti in 0..q.tracks(sheet_id).len() {
        if q.tracks(sheet_id).at(ti).locked
            || (auto_select && !q.tracks(sheet_id).at(ti).auto_select)
        {
            continue;
        }
        split_at(&mut q, sheet_id, ti, a);
        split_at(&mut q, sheet_id, ti, b);
        let t = &q.tracks(sheet_id).at(ti);
        out.extend(
            t.clips
                .iter()
                .filter(|c| a <= c.start && c.end() <= b)
                .map(|c| TrackClip {
                    track: TrackSlot::of(*t),
                    clip: c.cloned(),
                    automation: lookup::automation::of_clip(*t, c),
                }),
        );
    }
    if out.is_empty() {
        return Err(Error::invalid(format!("no clips in {a}..{b}")));
    }
    out.sort_by_key(|c| c.clip.start);
    Ok(out)
}

pub(crate) fn copy_ranges_on(
    p: &Project,
    sheet_id: &SheetId,
    ranges: &[vidcut_commands::FrameRange],
    auto_select: bool,
) -> Result<Vec<TrackClip>> {
    let merged = vidcut_commands::FrameRange::coalesce(ranges.to_vec());
    if merged.is_empty() {
        return Err(Error::usage("give at least one non-empty range"));
    }
    let mut q = p.clone();
    let mut out = Vec::new();
    for ti in 0..q.tracks(sheet_id).len() {
        if q.tracks(sheet_id).at(ti).locked
            || (auto_select && !q.tracks(sheet_id).at(ti).auto_select)
        {
            continue;
        }
        for r in &merged {
            split_at(&mut q, sheet_id, ti, r.start);
            split_at(&mut q, sheet_id, ti, r.end);
        }
        let t = &q.tracks(sheet_id).at(ti);
        out.extend(
            t.clips
                .iter()
                .filter(|c| {
                    merged
                        .iter()
                        .any(|r| r.start <= c.start && c.end() <= r.end)
                })
                .map(|c| TrackClip {
                    track: TrackSlot::of(*t),
                    clip: c.cloned(),
                    automation: lookup::automation::of_clip(*t, c),
                }),
        );
    }
    if out.is_empty() {
        return Err(Error::invalid("no clips in those ranges"));
    }
    out.sort_by_key(|c| c.clip.start);
    Ok(out)
}

pub(crate) fn cut_to(clips: &[TrackClip], len: i64) -> Vec<TrackClip> {
    let Some(first) = clips.iter().map(|c| c.clip.start).min() else {
        return Vec::new();
    };
    let end = first + len;
    clips
        .iter()
        .filter(|c| c.clip.start < end)
        .cloned()
        .map(|mut c| {
            if c.clip.end() > end {
                c.clip.duration = end - c.clip.start;
                c.automation = c.automation.cut((0, c.clip.duration - 1));
                if let Some(a) = c.clip.audio.as_mut() {
                    a.cut(false, true);
                }
                cut(&mut c.clip.effects, false, true);
            }
            c
        })
        .collect()
}

fn paste_room(p: &Project, sheet_id: &SheetId, clips: &[TrackClip], at: i64) -> Result<i64> {
    compound::check_no_cycle(p, clips)?;
    let first = clips.iter().map(|c| c.clip.start).min();
    let end = clips.iter().map(|c| c.clip.end()).max();
    let (Some(first), Some(end)) = (first, end) else {
        return Err(Error::usage("nothing to paste"));
    };
    if at < 0 {
        return Err(Error::invalid("paste position before 0"));
    }
    unlocked(p, sheet_id, main_index(p, sheet_id))?;
    Ok(end - first)
}

pub(crate) fn paste_open_all(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[TrackClip],
    at: i64,
) -> Result<Vec<ClipId>> {
    let len = paste_room(p, sheet_id, clips, at)?;
    open_all(p, sheet_id, at, len, |_| true);
    paste(p, sheet_id, clips, at)
}

pub(crate) fn auto_select_tracks(
    p: &Project,
    sheet_id: &SheetId,
    clips: &mut [TrackClip],
) -> Result<()> {
    for kind in [TrackKind::Video, TrackKind::Audio] {
        let all = p.tracks_of(sheet_id, kind);
        if all.iter().all(|&ti| p.tracks(sheet_id).at(ti).auto_select) {
            continue;
        }
        let Some(low) = clips
            .iter()
            .filter(|c| c.track.kind == kind)
            .map(|c| c.track.number)
            .min()
        else {
            continue;
        };
        let base = (all.iter().map(|&ti| p.tracks(sheet_id).at(ti)))
            .filter(|t| t.auto_select)
            .map(|t| t.number())
            .min()
            .unwrap_or(all.len() + 1);
        for c in clips.iter_mut() {
            if c.track.kind == kind {
                let n = base + c.track.number - low;
                c.track = TrackSlot::new(kind, n).ok_or_else(|| {
                    Error::usage(format!(
                        "{:?} is not a track (V1, A2…)",
                        format!("{}{n}", kind.letter())
                    ))
                })?;
            }
        }
    }
    Ok(())
}

pub(crate) fn paste_across(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[TrackClip],
    at: i64,
) -> Result<Vec<ClipId>> {
    compound::check_no_cycle(p, clips)?;
    let first = clips.iter().map(|c| c.clip.start).min();
    let end = clips.iter().map(|c| c.clip.end()).max();
    let (Some(first), Some(end)) = (first, end) else {
        return Err(Error::usage("nothing to paste"));
    };
    if at < 0 {
        return Err(Error::invalid("paste position before 0"));
    }
    let takes: HashSet<TrackId> = clips
        .iter()
        .filter_map(|c| {
            let list = p.tracks_of(sheet_id, c.track.kind);
            list.get(c.track.index())
                .map(|&ti| p.tracks(sheet_id).at(ti).id)
        })
        .collect();
    open_all(p, sheet_id, at, end - first, |t| {
        takes.contains(&t.id) || t.sync_lock || t.auto_select
    });
    paste(p, sheet_id, clips, at)
}

pub fn paste_insert(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[TrackClip],
    at: i64,
) -> Result<Vec<ClipId>> {
    paste_room(p, sheet_id, clips, at)?;
    let first = clips.iter().map(|c| c.clip.start).min().unwrap_or_default();
    let on_main = clips.iter().filter(|c| c.track == TrackSlot::MAIN);
    let (Some(start), Some(end)) = (
        on_main.clone().map(|c| c.clip.start).min(),
        on_main.map(|c| c.clip.end()).max(),
    ) else {
        return paste(p, sheet_id, clips, at);
    };
    let main = main_index(p, sheet_id);
    let main_end = p.tracks(sheet_id).at(main).end();
    if at >= main_end {
        return paste(p, sheet_id, clips, (main_end - (start - first)).max(0));
    }
    let len = end - first;
    linked::split_main(p, sheet_id, at, &[]);
    split_at(p, sheet_id, main, at);
    follow::ripple(p, sheet_id, &[(at, len)]);
    paste(p, sheet_id, clips, at)
}

pub fn paste(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[TrackClip],
    at: i64,
) -> Result<Vec<ClipId>> {
    if clips.is_empty() {
        return Err(Error::usage("nothing to paste"));
    }
    if at < 0 {
        return Err(Error::invalid("paste position before 0"));
    }
    compound::check_no_cycle(p, clips)?;
    let mut clips = clips.to_vec();
    clips.sort_by_key(|c| c.clip.start);
    let first = clips[0].clip.start;
    let mut ids = Vec::new();
    let mut links = linked::Relink::new(p, sheet_id);
    for TrackClip { track, clip: c, .. } in clips {
        check_pasted(p, &c)?;
        takes::streamed(p, &c)?;
        if let Some(why) = takes::problem(p, &c) {
            return Err(Error::invalid(why));
        }
        let has_video = match p.clip_media(&c) {
            Some(m) => m.info.video.is_some(),
            None => c.video,
        };
        let ti = ensure_track(p, sheet_id, track);
        unlocked(p, sheet_id, ti)?;
        let start = at + (c.start - first);
        let mut clip = c;
        clip.id = p.alloc_clip_id();
        for k in &mut clip.markers {
            k.id = p.alloc_marker_id();
        }
        clip.start = start;
        clip.rendered = false;
        links.clip(&mut clip);
        if clip.color_group.is_some_and(|g| p.color_group(g).is_none()) {
            clip.color_group = None;
        }
        let on_video = p.tracks(sheet_id).at(ti).kind == TrackKind::Video;
        let sound_block = clip.is_sound_block();
        clip.video = clip.video && has_video && on_video;
        if !clip.video {
            clip.picture = None;
        }
        if on_video {
            clip.audio = None;
        }
        if (!clip.video && clip.audio.is_none() && !sound_block) || (sound_block && on_video) {
            return Err(Error::invalid(format!(
                "pasted clip has nothing for track {}",
                p.tracks(sheet_id).at(ti).place()
            )));
        }
        clear_range(p, sheet_id, ti, start, start + clip.duration);
        ids.push(clip.id);
        place(p, sheet_id, ti, clip);
    }
    Ok(ids)
}

fn check_bin(path: &str) -> Result<()> {
    if path.split('/').any(str::is_empty) {
        return Err(Error::usage(format!(
            "bin {path:?}: use names separated by '/', like \"Interviews/Day 1\""
        )));
    }
    Ok(())
}

pub fn has_bin(p: &Project, path: &str) -> bool {
    path.is_empty() || p.bins.iter().any(|b| b == path)
}

pub fn within(path: &str, bin: &str) -> bool {
    path == bin || path.starts_with(&format!("{bin}/"))
}

pub fn add_bin(p: &mut Project, path: &str) -> Result<()> {
    check_bin(path)?;
    let mut prefix = String::new();
    for name in path.split('/') {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(name);
        if !has_bin(p, &prefix) {
            p.bins.push(prefix.clone());
        }
    }
    p.bins.sort();
    Ok(())
}

pub(crate) fn remove_bin(p: &mut Project, path: &str) -> Result<()> {
    if !has_bin(p, path) || path.is_empty() {
        return Err(Error::not_found(format!("no bin {path:?}")));
    }
    if p.compound_path.first().is_some_and(|c| {
        matches!(c.target, vidcut_project::model::CompoundTarget::Pooled { compound }
            if p.compounds.iter().any(|k| k.id == compound && within(&k.bin, path)))
    }) {
        compound::close_all(p)?;
    }
    let timelines: Vec<TimelineId> = (p.timelines.iter())
        .filter(|t| within(&t.bin, path))
        .map(|t| t.id)
        .collect();
    timelines::delete_ids(p, &timelines)?;
    p.bins.retain(|b| !within(b, path));
    p.groups.retain(|g| !within(&g.bin, path));
    for k in &mut p.compounds {
        if !k.removed && within(&k.bin, path) {
            k.removed = true;
            k.bin.clear();
        }
    }
    for t in p.timelines.iter_mut() {
        if matches!(&t.clip_filter, vidcut_project::model::ClipFilter::Bin { bin } if within(bin, path))
        {
            t.clip_filter = vidcut_project::model::ClipFilter::All;
            if t.render == vidcut_project::model::RenderRange::Filtered {
                t.render = vidcut_project::model::RenderRange::InOut;
            }
        }
    }
    Ok(())
}

pub(crate) fn rename_bin(p: &mut Project, path: &str, to: &str) -> Result<()> {
    if !has_bin(p, path) || path.is_empty() {
        return Err(Error::not_found(format!("no bin {path:?}")));
    }
    check_bin(to)?;
    if within(to, path) {
        return Err(Error::invalid(format!(
            "can't move bin {path:?} into itself"
        )));
    }
    if has_bin(p, to) {
        return Err(Error::invalid(format!("bin {to:?} exists")));
    }
    let rebase = |b: &str| format!("{to}{}", &b[path.len()..]);
    for b in &mut p.bins {
        if within(b, path) {
            *b = rebase(b);
        }
    }
    p.media
        .each(|m| within(&m.bin, path), |m| m.bin = rebase(&m.bin));
    for g in &mut p.groups {
        if within(&g.bin, path) {
            g.bin = rebase(&g.bin);
        }
    }
    for k in &mut p.compounds {
        if within(&k.bin, path) {
            k.bin = rebase(&k.bin);
        }
    }
    for t in &mut p.timelines {
        if within(&t.bin, path) {
            t.bin = rebase(&t.bin);
        }
        if let vidcut_project::model::ClipFilter::Bin { bin } = &mut t.clip_filter
            && within(bin, path)
        {
            *bin = rebase(bin);
        }
    }
    add_bin(p, to)?;
    p.bins.sort();
    p.bins.dedup();
    Ok(())
}

pub(crate) fn move_media(p: &mut Project, ids: &[PoolItemId], bin: &str) -> Result<()> {
    if !has_bin(p, bin) {
        return Err(Error::not_found(format!(
            "no bin {bin:?}; add it with bins.add"
        )));
    }
    let media = |id: &PoolItemId| match id {
        PoolItemId::Media(m) => Some(*m),
        PoolItemId::Timeline(_) => None,
    };
    let moving: HashSet<MediaId> = ids.iter().filter_map(media).collect();
    for id in ids {
        let file = media(id).and_then(|m| p.media.get_mut(m));
        if let Some(m) = file.filter(|m| !m.removed) {
            match m.matte.as_ref().and_then(|x| x.of) {
                Some(of) if moving.contains(&of) => {}
                Some(of) => {
                    return Err(Error::invalid(format!(
                        "{id} is a clip matte of {of}: it moves with {of}"
                    )));
                }
                None => m.bin = bin.to_string(),
            }
        } else if let PoolItemId::Timeline(tid) = *id
            && let Some(t) = p.timelines.iter_mut().find(|t| t.id == tid)
        {
            t.bin = bin.to_string();
        } else {
            return Err(Error::not_found(format!("no media or timeline {id}")));
        }
    }
    Ok(())
}
