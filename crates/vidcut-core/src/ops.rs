pub mod attributes;
pub mod automation;
pub mod beside;
pub mod buses;
pub mod clip_filter;
pub mod close_up;
pub mod color_groups;
pub mod comp;
pub mod compound;
pub mod conform;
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
pub mod implied;
pub mod index;
pub mod input_sizing;
pub mod inserts;
pub mod keyframes;
pub mod layers;
pub mod linked;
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
pub mod ripple;
pub mod shared;
pub mod smart_switch;
mod source_overwrite;
pub mod speed;
pub mod subtitles;
pub mod takes;
pub mod timelines;
pub mod titles;
mod tracks;
#[cfg(test)]
pub(crate) use tracks::insert_at as insert_track_at;
mod transition;
pub mod vcas;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

pub use close_up::close_up;
use serde_json::json;
pub use source_overwrite::{
    Placed, SourceLining, Synced, file_start_at, source_overwrite, synced_at,
};
pub use tracks::{
    TrackProps, add_track, denoise_latency_samples, last_of_kind, move_track, remove_track,
    set_track, track_latency_samples,
};
pub use transition::{
    Align, Made, Shape, cross_fade_joins, default_audio_length as default_audio_transition_length,
    default_length as default_transition_length, dissolve, dissolve_clips,
    planned as dissolve_sides, room_at as dissolve_room, set_audio_transition, set_transition,
    sound_paired, split as dissolve_frames, to_cut,
};

use crate::error::{Error, Result};
use crate::model::TrackMut;
use crate::model::TrackView;
use crate::model::Tracks;
use crate::model::{
    AlphaMode, Clip, ClipAudio, ColorSpace, Generator, MarkPart, Marker, Media, MediaUpscaler,
    Project, Sharpness, Speed, Subclip, Title, TrackClip, TrackFormat, TrackKind, Upscaler,
};
use crate::otio::effects::{self, cut};
use crate::request::KeyTiming;
use follow::{Before, Edit};

pub const MAIN: &str = "V1";

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Source {
    pub media: String,
    pub range: (i64, i64),
    pub phase: f64,
    pub video_only: bool,
    pub audio_only: bool,
    pub track: Option<String>,
    pub generator: Option<Generator>,
    pub compound: Option<String>,
    pub decompose: bool,
    pub inner_tracks: BTreeMap<String, Option<String>>,
    pub adjustment: bool,
    pub sound_rows: BTreeMap<usize, Option<String>>,
    pub lead_sound: usize,
    pub fixed_tracks: bool,
    pub backtime: bool,
    pub parts: Option<parts::Parts>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    Head,
    Tail,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum MoveMode {
    /// Insert at an edit point; later clips move right.
    Insert,
    /// Write over whatever is at the target; nothing else moves.
    Overwrite,
}

fn main_index(p: &Project) -> usize {
    p.track_index(MAIN).expect("every project has V1")
}

fn unlocked(p: &Project, ti: usize) -> Result<()> {
    if p.tracks.at(ti).locked {
        return Err(Error::invalid(format!(
            "track {} is locked",
            p.tracks.at(ti).id
        )));
    }
    Ok(())
}

fn locate(p: &Project, id: &str) -> Result<(usize, usize)> {
    let (ti, ci) = p
        .find_clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    unlocked(p, ti)?;
    Ok((ti, ci))
}

fn clip_index(t: TrackView<'_>, id: &str) -> usize {
    t.index_of(id).expect("clip present")
}

fn main_empty_from(p: &Project, t: i64) -> bool {
    p.tracks
        .at(main_index(p))
        .clips
        .iter()
        .all(|c| c.end() <= t)
}

fn ripples(p: &Project, ti: usize, from: i64, ripple: Option<bool>) -> bool {
    ripple.unwrap_or(p.settings.ripple_on) && (ti == main_index(p) || main_empty_from(p, from))
}

fn right_link(p: &Project, ti: usize, link: u32, t: i64) -> u32 {
    let continues = |x: &Clip, y: &Clip| {
        x.link == Some(link)
            && x.end() == t
            && y.start == t
            && y.link.is_some_and(|l| l != link)
            && (&x.media, &x.compound) == (&y.media, &y.compound)
            && y.source_in == x.source_at(t)
    };
    p.tracks
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != ti)
        .flat_map(|(_, o)| o.clips.pairs())
        .find(|w| continues(w[0], w[1]))
        .and_then(|w| w[1].link)
        .unwrap_or_else(|| p.free_link())
}

fn split_at(p: &mut Project, ti: usize, t: i64) -> Option<String> {
    let ci = p
        .tracks
        .at(ti)
        .clips
        .iter()
        .position(|c| c.start < t && t < c.end())?;
    let new_id = p.alloc_clip_id();
    let link = (p.tracks.at(ti).clips[ci].link).map(|l| right_link(p, ti, l, t));
    let mut left = p.tracks.clip_mut(ti, ci);
    let offset = t - left.start;
    let mut right = left.clone();
    right.id = new_id.clone();
    right.link = link;
    right.linked_at = link.and(right.linked_at);
    right.move_head(offset);
    left.duration = offset;
    let (l_lo, l_hi) = left.shown();
    let (r_lo, r_hi) = right.shown();
    left.markers.retain(|k| k.at >= l_lo && k.at < l_hi);
    right.markers.retain(|k| k.at >= r_lo && k.at < r_hi);
    let left_marker_ids: HashSet<String> = left.markers.iter().map(|k| k.id.clone()).collect();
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
    let left_id = left.id.clone();
    drop(left);
    p.tracks.clips_mut(ti).insert(ci + 1, right);
    for x in &mut p.tracks.head_mut(ti).transitions {
        if x.from.as_deref() == Some(left_id.as_str()) {
            x.from = Some(new_id.clone());
        }
    }
    if !dup_indices.is_empty() {
        let fresh: Vec<String> = (0..dup_indices.len())
            .map(|_| p.alloc_marker_id())
            .collect();
        let mut right = p.tracks.clip_mut(ti, ci + 1);
        for (idx, id) in dup_indices.into_iter().zip(fresh) {
            right.markers[idx].id = id;
        }
    }
    motion::retarget_split(p, &left_id, &new_id, t);
    Some(new_id)
}

fn clear_range(p: &mut Project, ti: usize, a: i64, b: i64) {
    if a >= b {
        return;
    }
    let cut: Vec<(i64, u32)> = p
        .tracks
        .at(ti)
        .clips
        .iter()
        .filter(|c| c.start < b && b < c.end())
        .filter_map(|c| Some((c.start, c.link?)))
        .collect();
    let headed = p
        .tracks
        .at(ti)
        .clips
        .iter()
        .find(|c| a <= c.start && c.start < b && b < c.end())
        .map(|c| c.id.clone());
    split_at(p, ti, a);
    let rest = split_at(p, ti, b);
    p.tracks
        .clips_mut(ti)
        .retain(|c| c.end() <= a || c.start >= b);
    if let (Some(id), Some(rest)) = (headed, rest) {
        rename_clip(p.tracks.track_mut(ti), &rest, &id);
    }
    for (start, link) in cut {
        let Some(ci) = p
            .tracks
            .at(ti)
            .clip_at(b)
            .filter(|&i| p.tracks.at(ti).clips[i].start == b)
        else {
            continue;
        };
        let l = if start >= a {
            link
        } else {
            piece_link(p, ti, &p.tracks.at(ti).clips[ci])
        };
        p.tracks.clip_mut(ti, ci).link = Some(l);
    }
}

fn rename_clip(mut track: TrackMut<'_>, from: &str, to: &str) {
    if let Some(at) = track.view().index_of(from) {
        track.clips().rename(at, to.to_string());
    }
    for x in &mut track.transitions {
        if x.from.as_deref() == Some(from) {
            x.from = Some(to.to_string());
        }
        if x.to.as_deref() == Some(from) {
            x.to = Some(to.to_string());
        }
    }
}

fn piece_link(p: &Project, ti: usize, piece: &Clip) -> u32 {
    p.tracks
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != ti)
        .flat_map(|(_, t)| t.clips)
        .find(|y| {
            y.start == piece.start
                && y.link.is_some()
                && (&y.media, &y.compound) == (&piece.media, &piece.compound)
                && y.source_in == piece.source_in
        })
        .and_then(|y| y.link)
        .or(piece.link)
        .unwrap_or_else(|| p.free_link())
}

fn clear_tied(p: &mut Project, ti: usize, a: i64, b: i64) -> Result<()> {
    let hit: Vec<(String, i64, i64)> = p
        .tracks
        .at(ti)
        .clips
        .iter()
        .filter(|c| c.start < b && a < c.end())
        .map(|c| (c.id.clone(), c.start, c.end()))
        .collect();
    for (id, start, end) in hit {
        for (other, _) in linked::tied_to(p, &id) {
            let tied = locate(p, &other)?.0;
            unlocked(p, tied)?;
            clear_range(p, tied, a.max(start), b.min(end));
        }
    }
    Ok(())
}

fn shift_from(p: &mut Project, ti: usize, from: i64, d: i64) {
    let mut clips = p.tracks.clips_mut(ti);
    clips.each(|c| c.start >= from, |c| c.start += d);
    layers::shift(p, ti, from, d);
}

fn close_span(p: &mut Project, ti: usize, a: i64, b: i64) -> Result<()> {
    let mut clips = p.tracks.clips_mut(ti);
    clips.each(|c| c.start >= b, |c| c.start -= b - a);
    layers::close(p, ti, a, b)
}

fn place(p: &mut Project, ti: usize, clip: Clip) {
    p.tracks.clips_mut(ti).place(clip);
}

pub(crate) fn block_clip(
    id: String,
    (start, duration): (i64, i64),
    title: Option<Title>,
    generator: Option<Generator>,
    adjustment: bool,
) -> Clip {
    Clip {
        id,
        media: String::new(),
        start,
        duration,
        source_in: 0,
        phase: 0.0,
        video: true,
        audio: None,
        enabled: true,
        name: None,
        effects: None,
        generator,
        title,
        adjustment,
        picture: None,
        compound: None,
        speed: None,
        retime: crate::model::ClipRetime::Project,
        color: None,
        render_cache: crate::model::ClipCache::Auto,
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

fn make_clip(p: &mut Project, src: &Source) -> Result<Clip> {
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
        return Ok(block_clip(id, (0, b - a), None, None, true));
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
            None,
            Some(generator.clone()),
            false,
        ));
    }
    if let Some(cid) = &src.compound {
        return compound_clip(p, src, cid);
    }
    let media = p
        .media(&src.media)
        .ok_or_else(|| Error::not_found(format!("no media {}", src.media)))?;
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
    let id = p.alloc_clip_id();
    let mut c = Clip {
        id,
        media: src.media.clone(),
        start: 0,
        duration: b - a,
        source_in: a,
        phase: src.phase,
        video,
        audio: sound,
        enabled: true,
        name: None,
        effects: None,
        generator: None,
        title: None,
        adjustment: false,
        picture: None,
        compound: None,
        speed: None,
        retime: crate::model::ClipRetime::Project,
        color: None,
        render_cache: crate::model::ClipCache::Auto,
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
    };
    grade_versions::for_new_clip(p, &mut c);
    Ok(c)
}

fn lead_sound(m: &Media, k: usize) -> ClipAudio {
    m.info
        .sound_tracks()
        .get(k)
        .map_or_else(|| ClipAudio::of(0), ClipAudio::of_track)
}

fn compound_clip(p: &mut Project, src: &Source, cid: &str) -> Result<Clip> {
    let k = p
        .source_compound(cid)
        .ok_or_else(|| Error::not_found(format!("no compound clip {cid}")))?;
    let video = !src.audio_only && (k.has_picture() || !k.has_sound());
    if !video && (src.video_only || !k.has_sound()) {
        return Err(Error::invalid(format!(
            "{} has no {}",
            k.name,
            if src.audio_only { "audio" } else { "video" }
        )));
    }
    let frames = p.compound_frames(k);
    let multicam = k.multicam;
    let layout = (multicam && !video).then(|| crate::multicam::audio_layout(p, k));
    let lead = layout
        .as_ref()
        .and_then(|l| l.get(src.lead_sound).or_else(|| l.first()));
    let (a, b) = src.range;
    if a < 0 || b > frames || a >= b {
        return Err(Error::invalid(format!(
            "source range {a}..{b} is outside {} (0..{frames} frames)",
            k.name
        )));
    }
    let mut c = block_clip(p.alloc_clip_id(), (0, b - a), None, None, false);
    c.source_in = a;
    c.video = video;
    c.compound = Some(cid.to_string());
    c.angle = multicam.then(|| lead.and_then(|t| t.angle).unwrap_or(1));
    if let Some(t) = lead {
        c.sound_channels = t.channels.clone();
    }
    Ok(c)
}

fn home(p: &mut Project, clips: &mut [Clip], src: &Source) -> Result<usize> {
    let had = p.tracks_of(TrackKind::Audio).len();
    let picture = clips.iter().any(|c| c.video);
    let ti = match &src.track {
        Some(id) => tracks::resolve(p, id)?,
        None if picture => main_index(p),
        None => tracks::nth(p, TrackKind::Audio, 0),
    };
    let ti = match p.tracks.at(ti).kind {
        TrackKind::Video if !picture => tracks::nth(p, TrackKind::Audio, 0),
        _ => ti,
    };
    if p.tracks.at(ti).kind == TrackKind::Audio {
        for clip in clips.iter_mut().filter(|c| c.video) {
            if clip.adjustment {
                return Err(Error::invalid(format!(
                    "an adjustment clip goes on a video track, not {}",
                    p.tracks.at(ti).id
                )));
            }
            if clip.generator.is_some() {
                return Err(Error::invalid(format!(
                    "a generator goes on a video track, not {}",
                    p.tracks.at(ti).id
                )));
            }
            let (what, sound) = match p.clip_compound(clip) {
                Some(k) if k.multicam => (
                    k.name.clone(),
                    !crate::multicam::audio_layout(p, k).is_empty(),
                ),
                Some(k) => (k.name.clone(), k.has_sound()),
                None => (
                    clip.media.clone(),
                    !src.video_only
                        && p.media(&clip.media)
                            .is_some_and(|m| !m.info.audio.is_empty()),
                ),
            };
            if !sound {
                return Err(Error::invalid(format!(
                    "{what} has no audio for audio track {}",
                    p.tracks.at(ti).id
                )));
            }
            clip.video = false;
            if let Some(k) = p.clip_compound(clip).cloned() {
                if k.multicam {
                    let layout = crate::multicam::audio_layout(p, &k);
                    if let Some(first) = layout.get(src.lead_sound).or_else(|| layout.first()) {
                        clip.angle = first.angle.or(Some(1));
                        clip.sound_channels = first.channels.clone();
                    }
                }
            } else {
                clip.audio = p.media(&clip.media).map(|m| lead_sound(m, src.lead_sound));
            }
        }
        if let Some(c) = clips.first() {
            let format = sound_format(p, c);
            type_new(p, ti, had, format);
        }
    }
    unlocked(p, ti)?;
    Ok(ti)
}

fn make_clips(p: &mut Project, srcs: &[Source]) -> Result<Vec<Clip>> {
    if srcs.is_empty() {
        return Err(Error::invalid("nothing to edit in"));
    }
    srcs.iter().map(|s| make_clip(p, s)).collect()
}

fn block_len(clips: &[Clip]) -> i64 {
    clips.iter().map(|c| c.duration).sum()
}

fn place_block(p: &mut Project, ti: usize, clips: Vec<Clip>, start: i64) -> Vec<String> {
    let mut at = start;
    clips
        .into_iter()
        .map(|mut clip| {
            clip.start = at;
            at += clip.duration;
            let id = clip.id.clone();
            place(p, ti, clip);
            id
        })
        .collect()
}

fn put(
    p: &mut Project,
    ti: usize,
    clips: Vec<Clip>,
    start: i64,
    src: &Source,
) -> Result<Vec<String>> {
    if src.decompose {
        let mut at = start;
        let id = p.tracks.at(ti).id.clone();
        let blocks = clips
            .into_iter()
            .map(|mut clip| {
                clip.start = at;
                at += clip.duration;
                (id.clone(), clip)
            })
            .collect();
        return compound::spread_blocks(p, blocks, src);
    }
    let ids = place_block(p, ti, clips, start);
    compound::landed(p, ids, src)
}

fn put_over(
    p: &mut Project,
    ti: usize,
    clips: Vec<Clip>,
    start: i64,
    src: &Source,
) -> Result<Vec<String>> {
    if !src.decompose {
        clear_range(p, ti, start, start + block_len(&clips));
    }
    put(p, ti, clips, start, src)
}

fn only(ids: Vec<String>) -> String {
    ids.into_iter().next().expect("one source makes one clip")
}

pub const VIDEO_TRACKS: u32 = 99;
pub const AUDIO_TRACKS: u32 = 999;

pub fn ensure_sound_track(p: &mut Project, id: &str, format: TrackFormat) -> Result<usize> {
    let had = p.tracks_of(TrackKind::Audio).len();
    let ti = ensure_track(p, id)?;
    type_new(p, ti, had, format);
    Ok(ti)
}

fn type_new(p: &mut Project, ti: usize, had: usize, format: TrackFormat) {
    if p.tracks.at(ti).kind == TrackKind::Audio && p.tracks.at(ti).number() > had.max(1) {
        p.tracks.head_mut(ti).format = format;
    }
}

fn new_sound_track(p: &mut Project, c: &Clip) -> usize {
    let had = p.tracks_of(TrackKind::Audio).len();
    let ti = tracks::nth(p, TrackKind::Audio, had);
    let format = sound_format(p, c);
    type_new(p, ti, had, format);
    ti
}

pub(crate) fn sound_format(p: &Project, c: &Clip) -> TrackFormat {
    if let Some(k) = p.clip_compound(c).filter(|k| k.multicam) {
        let layout = crate::multicam::audio_layout(p, k);
        return layout
            .iter()
            .find(|t| {
                !c.sound_channels.is_empty()
                    && t.channels == c.sound_channels
                    && (t.angle.is_none() || t.angle == c.angle)
            })
            .or_else(|| layout.first())
            .map_or(TrackFormat::Stereo, |t| t.format);
    }
    match (c.audio.as_ref(), p.media(&c.media)) {
        (Some(a), Some(m)) => TrackFormat::of_stream(m.info.heard(a).len() as u16),
        _ => TrackFormat::Stereo,
    }
}

pub fn ensure_track(p: &mut Project, id: &str) -> Result<usize> {
    let (kind, most) = match id.chars().next() {
        Some('V') => (TrackKind::Video, VIDEO_TRACKS),
        Some('A') => (TrackKind::Audio, AUDIO_TRACKS),
        _ => return Err(Error::usage(format!("{id:?} is not a track (V1, A2…)"))),
    };
    let n: usize = id[1..]
        .parse()
        .ok()
        .filter(|&n| (1..=most as usize).contains(&n))
        .ok_or_else(|| Error::usage(format!("{id:?} is not a track (V1, A2…)")))?;
    Ok(tracks::nth(p, kind, n - 1))
}

fn is_main(p: &Project, ti: usize) -> bool {
    p.tracks.at(ti).id == MAIN
}

pub fn append(p: &mut Project, src: &Source) -> Result<String> {
    append_block(p, std::slice::from_ref(src), 0, false).map(only)
}

fn above_main_row(p: &mut Project) -> usize {
    let links: HashSet<u32> = p
        .tracks
        .at(main_index(p))
        .clips
        .iter()
        .filter_map(|c| c.link)
        .collect();
    let row = p.tracks_of(TrackKind::Audio).into_iter().rposition(|ti| {
        p.tracks
            .at(ti)
            .clips
            .iter()
            .any(|c| c.link.is_some_and(|l| links.contains(&l)))
    });
    tracks::nth(p, TrackKind::Audio, row.map_or(1, |k| k + 1))
}

pub fn append_block(
    p: &mut Project,
    srcs: &[Source],
    lead: i64,
    across: bool,
) -> Result<Vec<String>> {
    let mut clips = make_clips(p, srcs)?;
    let (ti, end) = if srcs[0].track.is_none() && !clips.iter().any(|c| c.video) {
        let had = p.tracks_of(TrackKind::Audio).len();
        let ti = above_main_row(p);
        let format = sound_format(p, &clips[0]);
        type_new(p, ti, had, format);
        unlocked(p, ti)?;
        (ti, p.end())
    } else {
        let ti = home(p, &mut clips, &srcs[0])?;
        let end = match across {
            true => p.end(),
            false => p.tracks.at(ti).end(),
        };
        (ti, end)
    };
    let start = end + lead.max(0);
    if srcs[0].decompose {
        return put(p, ti, clips, start, &srcs[0]);
    }
    let ids = place_block(p, ti, clips, start);
    linked::with_sound_around(p, ids, &srcs[0])
}

pub fn nearest_edit(p: &Project, playhead: i64) -> i64 {
    let main = p.track(MAIN);
    let end = main.and_then(|t| t.clips.last()).map_or(0, Clip::end);
    let points = main.map_or(vec![0], |t| t.edits_beside(playhead));
    points
        .into_iter()
        .min_by_key(|&e| ((e - playhead).abs(), e == end, std::cmp::Reverse(e)))
        .unwrap_or(0)
}

pub fn edit_has_handles(p: &Project, e: i64) -> bool {
    let Some(t) = p.track(MAIN) else {
        return true;
    };
    let stuck = |c: Option<&Clip>, tail| {
        c.filter(|c| !c.is_generator())
            .and_then(|c| Some(c.room(tail, p.source_range(c)?) == 0))
            .unwrap_or(false)
    };
    !stuck(t.clips.ending(e), true) && !stuck(t.clips.starting(e), false)
}

pub fn smart_insert(p: &mut Project, src: &Source, playhead: i64) -> Result<String> {
    smart_insert_block(p, std::slice::from_ref(src), playhead, 0).map(only)
}

pub fn smart_insert_block(
    p: &mut Project,
    srcs: &[Source],
    playhead: i64,
    lead: i64,
) -> Result<Vec<String>> {
    let at = nearest_edit(p, playhead);
    insert_at_block(p, srcs, at, lead, false)
}

pub fn insert_at(p: &mut Project, src: &Source, at: i64) -> Result<String> {
    insert_at_block(p, std::slice::from_ref(src), at, 0, false).map(only)
}

pub fn insert_at_block(
    p: &mut Project,
    srcs: &[Source],
    at: i64,
    lead: i64,
    gap: bool,
) -> Result<Vec<String>> {
    if at < 0 {
        return Err(Error::invalid("insert position before 0"));
    }
    let mut clips = make_clips(p, srcs)?;
    let ti = home(p, &mut clips, &srcs[0])?;
    let lead = lead.max(0);
    let len = block_len(&clips);
    if !is_main(p, ti) {
        return put_over(p, ti, clips, at + lead, &srcs[0]);
    }
    linked::split_main(p, at, &[]);
    let before = Before::of(p);
    let at = if p.settings.ripple_on && !gap {
        at.min(p.tracks.at(ti).end())
    } else {
        at
    };
    split_at(p, ti, at);
    shift_from(p, ti, at, lead + len);
    let ids = place_block(p, ti, clips, at + lead);
    follow::follow(
        p,
        &before,
        &Edit {
            created: &ids,
            ..Edit::default()
        },
    );
    compound::landed(p, ids, &srcs[0])
}

pub fn insert_across(p: &mut Project, srcs: &[Source], at: i64) -> Result<Vec<String>> {
    if at < 0 {
        return Err(Error::invalid("insert position before 0"));
    }
    let mut clips = make_clips(p, srcs)?;
    let ti = home(p, &mut clips, &srcs[0])?;
    let mut probe = p.clone();
    let takes: Vec<String> = put(&mut probe, ti, clips.clone(), at, &srcs[0])?
        .iter()
        .filter_map(|id| probe.find_clip(id))
        .map(|(t, _)| probe.tracks.at(t).id.clone())
        .collect();
    open_all(p, at, block_len(&clips), |t| {
        takes.contains(&t.id) || t.sync_lock || t.auto_select
    });
    put(p, ti, clips, at, &srcs[0])
}

fn open_all(p: &mut Project, at: i64, len: i64, joins: impl Fn(TrackView<'_>) -> bool) {
    for ti in 0..p.tracks.len() {
        if p.tracks.at(ti).locked || !joins(p.tracks.at(ti)) {
            continue;
        }
        split_at(p, ti, at);
        shift_from(p, ti, at, len);
    }
    subtitles::remap(p, |x| Some(if x >= at { x + len } else { x }));
}

pub fn marked_start(
    p: &Project,
    srcs: &[Source],
    at: i64,
    lead: Option<i64>,
) -> (i64, Vec<Source>) {
    let len: i64 = srcs.iter().map(|s| s.range.1 - s.range.0).sum();
    let gap = lead.unwrap_or(0).max(0);
    let backtime = srcs.first().is_some_and(|s| s.backtime);
    match (p.marks.mark_in, p.marks.mark_out) {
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

pub fn fit_to_fill_block(p: &mut Project, srcs: &[Source], at: i64) -> Result<Vec<String>> {
    let srcs: Vec<Source> = srcs
        .iter()
        .map(|s| Source {
            decompose: false,
            ..s.clone()
        })
        .collect();
    let mut clips = make_clips(p, &srcs)?;
    let ti = home(p, &mut clips, &srcs[0])?;
    let (a, b) = match (p.marks.mark_in, p.marks.mark_out) {
        (Some(i), Some(o)) if i < o => (i, o),
        _ => fill_range(p.tracks.at(ti), at)?,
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
    put_over(p, ti, clips, a, &srcs[0])
}

fn fill_range(t: TrackView<'_>, at: i64) -> Result<(i64, i64)> {
    if at < 0 {
        return Err(Error::invalid("the playhead is before 0"));
    }
    if let Some(ci) = t.clip_at(at) {
        return Ok((t.clips[ci].start, t.clips[ci].end()));
    }
    let a = t
        .clips
        .iter()
        .map(Clip::end)
        .filter(|&e| e <= at)
        .max()
        .unwrap_or(0);
    let b = t.clips.iter().map(|c| c.start).filter(|&s| s > at).min();
    b.map(|b| (a, b)).ok_or_else(|| {
        Error::invalid(format!(
            "no clip or gap on {} under the playhead to fill",
            t.id
        ))
    })
}

pub fn overwrite(p: &mut Project, src: &Source, at: i64) -> Result<String> {
    overwrite_block(p, std::slice::from_ref(src), at).map(only)
}

pub fn overwrite_block(p: &mut Project, srcs: &[Source], at: i64) -> Result<Vec<String>> {
    let (start, srcs) = marked_start(p, srcs, at, None);
    if start < 0 {
        return Err(Error::invalid("overwrite would start before 0"));
    }
    let mut clips = make_clips(p, &srcs)?;
    let ti = home(p, &mut clips, &srcs[0])?;
    put_over(p, ti, clips, start, &srcs[0])
}

pub fn replace_clip(p: &mut Project, src: &Source, at: i64, aligned: i64) -> Result<Vec<String>> {
    let (lo, hi) = src.range;
    let mut probe = make_clips(p, std::slice::from_ref(src))?;
    let ti = home(p, &mut probe, src)?;
    let t = &p.tracks.at(ti);
    let (a, b) = match (p.marks.mark_in, p.marks.mark_out) {
        (Some(i), Some(o)) => (Some(i), Some(o)),
        _ => match t.clip_at(at) {
            Some(ci) => (Some(t.clips[ci].start), Some(t.clips[ci].end())),
            None => gap_around(*t, at),
        },
    };
    let first = a.map_or(lo, |a| (aligned - (at - a)).max(lo));
    let last = b.map_or(hi, |b| (aligned + (b - at)).min(hi));
    if last <= first {
        return Err(Error::invalid("the media has no frames for the range"));
    }
    let left_out = (p.media(&src.media))
        .map(|m| p.left_out_frames(m, src.phase))
        .unwrap_or_default();
    let kept: Vec<Source> = crate::model::uncovered(first, last, &left_out)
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
    p.marks = Default::default();
    overwrite_block(p, &kept, at - (aligned - first))
}

fn gap_around(t: TrackView<'_>, at: i64) -> (Option<i64>, Option<i64>) {
    let before = t.clips.iter().map(Clip::end).filter(|&e| e <= at).max();
    let after = t.clips.iter().map(|c| c.start).filter(|&s| s > at).min();
    (before.or(after.map(|_| 0)), after)
}

pub fn ripple_overwrite(p: &mut Project, src: &Source, at: i64) -> Result<String> {
    ripple_overwrite_block(p, std::slice::from_ref(src), at, 0).map(only)
}

pub fn ripple_overwrite_block(
    p: &mut Project,
    srcs: &[Source],
    at: i64,
    lead: i64,
) -> Result<Vec<String>> {
    let lead = lead.max(0);
    let mut clips = make_clips(p, srcs)?;
    let ti = home(p, &mut clips, &srcs[0])?;
    let (a, b) = match (p.marks.mark_in, p.marks.mark_out) {
        (Some(i), Some(o)) => (i, o),
        _ => {
            let t = &p.tracks.at(ti);
            let ci = t.clip_at(at).ok_or_else(|| {
                Error::invalid(format!("no clip on {} under the playhead to replace", t.id))
            })?;
            (t.clips[ci].start, t.clips[ci].end())
        }
    };
    let len = block_len(&clips);
    if !is_main(p, ti) {
        let reach = match srcs[0].decompose {
            true => b,
            false => b.max(a + lead + len),
        };
        clear_tied(p, ti, a, reach)?;
        clear_range(p, ti, a, reach);
        return put(p, ti, clips, a + lead, &srcs[0]);
    }
    let before = Before::of(p);
    clear_tied(p, ti, a, b)?;
    clear_range(p, ti, a, b);
    shift_from(p, ti, b, lead + len - (b - a));
    let ids = place_block(p, ti, clips, a + lead);
    follow::follow(
        p,
        &before,
        &Edit {
            created: &ids,
            kept: &[(a, a + (lead + len).min(b - a))],
            replaced: (b > a).then_some((a + lead + len, b)),
            ..Edit::default()
        },
    );
    compound::landed(p, ids, &srcs[0])
}

fn busy(t: TrackView<'_>, start: i64, end: i64) -> bool {
    t.clips.any_within(start, end)
}

fn track_above(p: &mut Project, start: i64, end: i64) -> usize {
    let video = p.tracks_of(TrackKind::Video);
    let top = video
        .iter()
        .rposition(|&i| busy(p.tracks.at(i), start, end));
    tracks::nth(p, TrackKind::Video, top.map_or(0, |k| k + 1))
}

pub fn place_on_top(
    p: &mut Project,
    src: &Source,
    playhead: i64,
    to_edit: bool,
) -> Result<(String, String)> {
    let (ids, track) = place_on_top_block(p, std::slice::from_ref(src), playhead, None, to_edit)?;
    Ok((only(ids), track))
}

pub fn place_on_top_block(
    p: &mut Project,
    srcs: &[Source],
    playhead: i64,
    lead: Option<i64>,
    to_edit: bool,
) -> Result<(Vec<String>, String)> {
    let marked = p.marks.mark_in.is_some() || p.marks.mark_out.is_some();
    let edit = nearest_edit(p, playhead);
    let at = if to_edit && !marked && (edit - playhead).abs() <= 5 {
        edit
    } else {
        playhead
    };
    let (start, srcs) = marked_start(p, srcs, at, lead);
    if start < 0 {
        return Err(Error::invalid("the clip would start before 0"));
    }
    let clips = make_clips(p, &srcs)?;
    let end = start + block_len(&clips);
    let ti = if clips.iter().any(|c| c.video) {
        let ti = track_above(p, start, end);
        match is_main(p, ti) && !p.tracks.at(ti).clips.is_empty() {
            true => tracks::nth(p, TrackKind::Video, 1),
            false => ti,
        }
    } else {
        new_sound_track(p, &clips[0])
    };
    unlocked(p, ti)?;
    let track = p.tracks.at(ti).id.clone();
    Ok((put_over(p, ti, clips, start, &srcs[0])?, track))
}

pub fn split(p: &mut Project, at: &[i64], selected: &[String]) -> Result<Vec<String>> {
    let selected = &linked::with_ties(p, selected);
    for id in selected {
        locate(p, id)?;
    }
    let mut created = Vec::new();
    let mut points: Vec<i64> = at.to_vec();
    points.sort_unstable();
    points.dedup();
    for t in points {
        let covering: Vec<(usize, String)> = (0..p.tracks.len())
            .filter(|&ti| !p.tracks.at(ti).locked)
            .filter_map(|ti| {
                let track = &p.tracks.at(ti);
                track
                    .clips
                    .iter()
                    .find(|c| c.start < t && t < c.end())
                    .map(|c| (ti, c.id.clone()))
            })
            .collect();
        let chosen: Vec<&(usize, String)> = covering
            .iter()
            .filter(|(_, id)| selected.contains(id))
            .collect();
        let targets: Vec<usize> = if chosen.is_empty() {
            covering.iter().map(|(ti, _)| *ti).collect()
        } else {
            chosen.iter().map(|(ti, _)| *ti).collect()
        };
        for ti in targets {
            if let Some(id) = split_at(p, ti, t) {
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

pub(crate) fn joined(t: TrackView<'_>, a: &Clip, b: &Clip) -> Option<Clip> {
    let between = |x: &crate::model::Transition| {
        x.from.as_deref() == Some(a.id.as_str()) && x.to.as_deref() == Some(b.id.as_str())
    };
    if a.end() != b.start || t.transitions.iter().any(between) {
        return None;
    }
    let effects = effects::join(&a.effects, &b.effects)?;
    let sound = match (&a.audio, &b.audio) {
        (Some(x), Some(y)) if x.fade_out.is_none() && y.fade_in.is_none() => {
            Some(effects::join(&x.effects, &y.effects)?)
        }
        (None, None) => None,
        _ => return None,
    };
    let mut whole = a.clone();
    whole.duration += b.duration;
    let mut rest = whole.clone();
    rest.move_head(a.duration);
    rest.id.clone_from(&b.id);
    rest.link = b.link;
    rest.linked_at = b.linked_at;
    rest.effects.clone_from(&b.effects);
    if let (Some(r), Some(y)) = (rest.audio.as_mut(), &b.audio) {
        r.effects.clone_from(&y.effects);
        r.fade_in = y.fade_in;
        r.fade_out = y.fade_out;
    }
    if rest != *b {
        return None;
    }
    whole.effects = effects;
    if let (Some(w), Some(e)) = (whole.audio.as_mut(), sound) {
        w.effects = e;
        w.fade_out = b.audio.as_ref().and_then(|y| y.fade_out);
    }
    Some(whole)
}

pub fn join(p: &mut Project, at: Option<i64>, selected: &[String]) -> Result<Vec<String>> {
    for id in selected {
        locate(p, id)?;
    }
    let mut pairs = Vec::new();
    for (ti, t) in p.tracks.iter().enumerate().filter(|(_, t)| !t.locked) {
        for w in t.clips.pairs() {
            if joined(t, w[0], w[1]).is_some() {
                pairs.push((ti, w[0].id.clone(), w[1].id.clone(), w[1].start));
            }
        }
    }
    let has = |id: &String| selected.contains(id);
    let mut chosen: Vec<_> = pairs
        .iter()
        .filter(|(_, a, b, _)| has(a) && has(b))
        .cloned()
        .collect();
    if chosen.is_empty() {
        let at = at.ok_or_else(|| Error::usage("edit.join needs `at` or two clips"))?;
        let there: Vec<_> = pairs.iter().filter(|x| x.3 == at).cloned().collect();
        let meets = |id: &String| p.clip(id).is_some_and(|c| c.start == at || c.end() == at);
        chosen = match selected.iter().any(meets) {
            true => there
                .into_iter()
                .filter(|(_, a, b, _)| has(a) || has(b))
                .collect(),
            false => there,
        };
    }
    if chosen.is_empty() {
        return Err(Error::invalid(
            "nothing to join: no clip there continues the one before it",
        ));
    }
    let beside = |x: &String, y: &String| match (p.find_clip(x), p.find_clip(y)) {
        (Some((tx, cx)), Some((ty, cy))) => {
            tx == ty && p.tracks.at(tx).clips[cx].end() == p.tracks.at(ty).clips[cy].start
        }
        _ => false,
    };
    for (_, a, b, _) in chosen.clone() {
        let (tx, ty) = (p.tied(&a), p.tied(&b));
        for x in tx.iter().filter(|x| **x != b && !ty.contains(x)) {
            for y in ty.iter().filter(|y| **y != a && !tx.contains(y)) {
                if !beside(x, y) {
                    continue;
                }
                let Some(q) = pairs.iter().find(|q| &q.1 == x && &q.2 == y) else {
                    return Err(Error::invalid(format!(
                        "{x} and {y}, linked to {a} and {b}, do not join: nothing was joined"
                    )));
                };
                if !chosen.contains(q) {
                    chosen.push(q.clone());
                }
            }
        }
    }
    chosen.sort_by_key(|x| (x.0, x.3));
    let (mut kept, mut gone) = (Vec::new(), Vec::new());
    for (ti, a, b, _) in chosen.iter().rev() {
        let t = p.tracks.at(*ti);
        let (ia, ib) = (clip_index(t, a), clip_index(t, b));
        let Some(whole) = joined(t, &t.clips[ia], &t.clips[ib]) else {
            continue;
        };
        *p.tracks.clip_mut(*ti, ia) = whole;
        p.tracks.clips_mut(*ti).remove(ib);
        for x in &mut p.tracks.head_mut(*ti).transitions {
            if x.from.as_ref() == Some(b) {
                x.from = Some(a.clone());
            }
        }
        kept.insert(0, a.clone());
        gone.push(b.clone());
    }
    kept.retain(|a| !gone.contains(a));
    Ok(kept)
}

pub fn delete(
    p: &mut Project,
    ids: &[String],
    lift: bool,
    across: bool,
) -> Result<Vec<(i64, i64)>> {
    let ripple = !lift && (across || p.settings.ripple_on) && !(across && position_held(p));
    let lower = |p: &Project, id: &str| {
        (p.find_clip(id).is_none())
            .then(|| p.tracks.iter().position(|t| t.layer_of(id).is_some()))?
    };
    let (under, ids): (Vec<String>, Vec<String>) =
        ids.iter().cloned().partition(|id| lower(p, id).is_some());
    for id in &under {
        if let Some(ti) = lower(p, id) {
            unlocked(p, ti)?;
            layers::take(p, id);
        }
    }
    if ids.is_empty() && !under.is_empty() {
        return Ok(Vec::new());
    }
    let ids = linked::with_ties(p, &ids);
    let mut on = Vec::new();
    for id in &ids {
        let found = p.find_clip(id);
        on.push(found.ok_or_else(|| Error::not_found(format!("no clip {id}")))?);
    }
    if let Some(&(ti, _)) = on.first()
        && on.iter().all(|&(ti, _)| p.tracks.at(ti).locked)
    {
        unlocked(p, ti)?;
    }
    if !ripple {
        for &(ti, _) in &on {
            unlocked(p, ti)?;
        }
    }
    if !(ripple && across) {
        let ids: Vec<String> = ids
            .iter()
            .zip(&on)
            .filter(|&(_, &(ti, _))| !across || !p.tracks.at(ti).locked)
            .map(|(id, _)| id.clone())
            .collect();
        return delete_clips(p, &ids, ripple);
    }
    let on: Vec<(usize, usize)> = (on.into_iter())
        .filter(|&(ti, _)| !p.tracks.at(ti).locked)
        .collect();
    let spans: Vec<(i64, i64)> = (on.iter())
        .map(|&(ti, ci)| {
            let c = &p.tracks.at(ti).clips[ci];
            (c.start, c.end())
        })
        .collect();
    if spans.is_empty() {
        return Err(Error::usage("no clips to delete"));
    }
    let spans = merged(spans);
    let homes: Vec<String> = on
        .iter()
        .map(|&(ti, _)| p.tracks.at(ti).id.clone())
        .collect();
    for &(a, b) in spans.iter().rev() {
        take_out(p, a, b, true, |t| {
            homes.contains(&t.id) || t.sync_lock || t.auto_select
        })?;
    }
    Ok(spans)
}

pub fn position_held(p: &Project) -> bool {
    p.settings.position_lock || p.tracks.iter().any(|t| t.position_lock && !t.locked)
}

pub fn past_cuts(at: i64, spans: &[(i64, i64)]) -> i64 {
    merged(spans.to_vec())
        .iter()
        .rev()
        .fold(at, |x, &(a, b)| match x {
            x if x >= b => x - (b - a),
            x if x >= a => a,
            x => x,
        })
}

pub fn back_by(at: i64, spans: &[(i64, i64)], floor: i64) -> i64 {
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

pub fn first_start(p: &Project, ids: &[String], alone: bool) -> i64 {
    let gone = match alone {
        true => ids.to_vec(),
        false => linked::with_ties(p, ids),
    };
    gone.iter()
        .filter_map(|id| p.find_clip(id))
        .map(|(ti, ci)| p.tracks.at(ti).clips[ci].start)
        .min()
        .unwrap_or(0)
}

fn empty_run(p: &Project, main: usize, a: i64, b: i64) -> (i64, i64) {
    let covered = merged(
        p.tracks
            .iter()
            .enumerate()
            .filter(|&(ti, _)| ti != main)
            .flat_map(|(_, t)| t.clips)
            .filter(|c| c.start < b && c.end() > a)
            .map(|c| (c.start.max(a), c.end().min(b)))
            .collect(),
    );
    let (to, before) = match covered.split_last() {
        Some((&(s, e), rest)) if e == b => (s, rest),
        _ => (b, &covered[..]),
    };
    (before.last().map_or(a, |&(_, e)| e), to)
}

fn delete_clips(p: &mut Project, ids: &[String], ripple: bool) -> Result<Vec<(i64, i64)>> {
    if ids.is_empty() {
        return Err(Error::usage("no clips to delete"));
    }
    let main = main_index(p);
    let mut main_spans = Vec::new();
    let mut others: BTreeMap<usize, Vec<(i64, i64, String)>> = BTreeMap::new();
    for id in ids {
        let (ti, ci) = p
            .find_clip(id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        let c = &p.tracks.at(ti).clips[ci];
        let span = (c.start, c.end(), c.id.clone());
        if ti == main {
            main_spans.push(span);
        } else {
            others.entry(ti).or_default().push(span);
        }
    }
    let mut taken = Vec::new();
    for (ti, mut spans) in others {
        spans.sort();
        spans.dedup();
        for (start, end, id) in spans.into_iter().rev() {
            p.tracks.clips_mut(ti).retain(|c| c.id != id);
            if ripple && !p.tracks.at(ti).locked && main_empty_from(p, start) {
                close_span(p, ti, start, end)?;
                taken.push((start, end));
            }
        }
    }
    if main_spans.is_empty() {
        return Ok(taken);
    }
    let before = Before::of(p);
    let gone: HashSet<&str> = main_spans.iter().map(|(_, _, id)| id.as_str()).collect();
    p.tracks
        .clips_mut(main)
        .retain(|c| !gone.contains(c.id.as_str()));
    if !ripple || p.tracks.at(main).locked {
        return Ok(taken);
    }
    let kept = merged(main_spans.iter().map(|&(a, b, _)| (a, b)).collect());
    let mut placed: Vec<String> = Vec::new();
    for &(start, end) in kept.iter().rev() {
        let (from, to) = empty_run(p, main, start, end);
        if from == to {
            continue;
        }
        close_span(p, main, from, to)?;
        for ti in 0..p.tracks.len() {
            if ti == main || p.tracks.at(ti).locked {
                continue;
            }
            let over = |c: &Clip| (to..end).contains(&c.start);
            let mut row = p.tracks.clips_mut(ti);
            let now: Vec<String> = (row.view().iter().filter(|c| over(c)))
                .map(|c| c.id.clone())
                .collect();
            row.each(
                |c| over(c) || (c.start >= end && placed.contains(&c.id)),
                |c| c.start -= to - from,
            );
            placed.extend(now);
        }
        taken.push((from, to));
    }
    follow::follow(
        p,
        &before,
        &Edit {
            placed: &placed,
            kept: &kept,
            ..Edit::default()
        },
    );
    Ok(taken)
}

pub fn split_clip(p: &mut Project, id: &str, at: &[i64]) -> Result<Vec<String>> {
    let (ti, ci) = locate(p, id)?;
    let (start, end) = {
        let c = &p.tracks.at(ti).clips[ci];
        (c.start, c.end())
    };
    let mut points: Vec<i64> = at
        .iter()
        .copied()
        .filter(|&t| start < t && t < end)
        .collect();
    points.sort_unstable();
    points.dedup();
    let created: Vec<String> = points
        .into_iter()
        .filter_map(|t| split_at(p, ti, t))
        .collect();
    Ok(created)
}

pub type ClipSpans = (String, Vec<(i64, i64)>);

fn merged(mut spans: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    spans.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (a, b) in spans {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

pub fn remove_parts(p: &mut Project, parts: &[ClipSpans]) -> Result<Vec<(usize, i64)>> {
    let mut owned = Vec::new();
    for (id, spans) in parts {
        let (ti, _) = locate(p, id)?;
        unlocked(p, ti)?;
        for x in std::iter::once(id.clone()).chain(p.tied(id)) {
            let (ti, ci) = locate(p, &x)?;
            let c = &p.tracks.at(ti).clips[ci];
            owned.extend(spans.iter().map(|&span| (ti, c.start, c.end(), span)));
        }
    }
    let gone = merged(owned.iter().map(|o| o.3).filter(|(a, b)| a < b).collect());
    for &(a, b) in gone.iter().rev() {
        take_out(p, a, b, true, |_| true)?;
    }
    let after = |x: i64| {
        x - gone
            .iter()
            .filter(|&&(_, b)| b <= x)
            .map(|(a, b)| b - a)
            .sum::<i64>()
    };
    let mut joins: Vec<(usize, i64)> = owned
        .iter()
        .filter_map(|&(ti, start, end, (a, _))| {
            let &(x, y) = gone.iter().find(|&&(x, y)| x <= a && a < y)?;
            (start < x && y < end).then(|| (ti, after(x)))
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

pub fn slide(p: &mut Project, ids: &[String], by: i64, attached: bool) -> Result<()> {
    let blocks = slide_blocks(p, ids)?;
    let (least, most) = (blocks.iter()).fold((i64::MIN, i64::MAX), |(lo, hi), &(ti, i0, i1)| {
        let (l, m) = slide_gaps(p.tracks.at(ti), i0, i1);
        (lo.max(l), hi.min(m))
    });
    let by = by.clamp(least, most.max(least));
    if by == 0 {
        return Ok(());
    }
    let firsts: Vec<(String, usize)> = (blocks.iter())
        .map(|&(ti, i0, i1)| (p.tracks.at(ti).clips[i0].id.clone(), i1 - i0))
        .collect();
    let run: Vec<String> = (blocks.iter())
        .flat_map(|&(ti, i0, i1)| {
            let t = p.tracks.at(ti);
            let (left, right) = slide_sides(t, i0, i1);
            (left.unwrap_or(i0)..=right.unwrap_or(i1)).map(move |i| t.clips[i].id.clone())
        })
        .collect();
    let parts = linked::tied_to_run(p, &run);
    let mut taken = linked::take(p, &parts)?;
    for (first, n) in firsts {
        let (ti, i0) = locate(p, &first)?;
        slide_block(p, ti, (i0, i0 + n), by, &mut taken, attached)?;
    }
    for part in taken {
        check_source(p, &part.clip)?;
        linked::put(p, &part.track, part.clip)?;
    }
    Ok(())
}

fn slide_blocks(p: &Project, ids: &[String]) -> Result<Vec<(usize, usize, usize)>> {
    let mut at: Vec<(usize, usize)> = (linked::anchors(p, ids).iter())
        .map(|id| locate(p, id))
        .collect::<Result<_>>()?;
    at.sort_unstable();
    at.dedup();
    let mut blocks: Vec<(usize, usize, usize)> = Vec::new();
    for (ti, ci) in at {
        let clips = &p.tracks.at(ti).clips;
        match blocks.last_mut() {
            Some(b) if b.0 == ti && b.2 + 1 == ci && clips[b.2].end() == clips[ci].start => {
                b.2 = ci;
            }
            _ => blocks.push((ti, ci, ci)),
        }
    }
    Ok(blocks)
}

fn slide_block(
    p: &mut Project,
    ti: usize,
    (i0, i1): (usize, usize),
    by: i64,
    taken: &mut [linked::Taken],
    attached: bool,
) -> Result<()> {
    let t = p.tracks.at(ti);
    let (left, right) = slide_sides(t, i0, i1);
    let block = t.clips.iter().skip(i0).take(i1 + 1 - i0);
    let mut moved: Vec<Clip> = block.cloned().collect();
    let mut before_c = left.map(|i| t.clips[i].clone());
    let mut after_c = right.map(|i| t.clips[i].clone());
    let run = left.unwrap_or(i0)..=right.unwrap_or(i1);
    let first = t.clips[*run.start()].id.clone();
    for part in taken {
        match t.index_of(&part.lead).filter(|ci| run.contains(ci)) {
            None => {}
            Some(ci) if ci < i0 => part.clip.duration += by,
            Some(ci) if ci > i1 => part.clip.move_head(by),
            Some(_) => part.clip.start += by,
        }
    }
    for c in &mut moved {
        c.start += by;
    }
    if let Some(c) = &mut before_c {
        c.duration += by;
        check_source(p, c)?;
    }
    if let Some(c) = &mut after_c {
        c.move_head(by);
        check_source(p, c)?;
    }
    let before = (attached && ti == main_index(p)).then(|| Before::of(p));
    let first = clip_index(p.tracks.at(ti), &first);
    for (at, c) in (first..).zip(before_c.into_iter().chain(moved).chain(after_c)) {
        *p.tracks.clip_mut(ti, at) = c;
    }
    if let Some(before) = before {
        follow::follow(p, &before, &Edit::default());
    }
    Ok(())
}

fn slide_sides(t: TrackView<'_>, i0: usize, i1: usize) -> (Option<usize>, Option<usize>) {
    let (a, b) = (&t.clips[i0], &t.clips[i1]);
    let left = i0.checked_sub(1).filter(|&i| t.clips[i].end() == a.start);
    let right = Some(i1 + 1).filter(|&i| t.clips.get(i).is_some_and(|x| x.start == b.end()));
    (left, right)
}

fn slide_gaps(t: TrackView<'_>, i0: usize, i1: usize) -> (i64, i64) {
    let (a, b) = (&t.clips[i0], &t.clips[i1]);
    let least = match i0.checked_sub(1).map(|i| &t.clips[i]) {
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

pub fn slide_room(p: &Project, ids: &[String]) -> Option<(i64, i64)> {
    let blocks = slide_blocks(p, ids).ok()?;
    let have = |x: &Clip| {
        p.media(&x.media)
            .map_or(0..i64::MAX / 4, |m| p.media_range(m, x))
    };
    let (mut least, mut most) = (i64::MIN, i64::MAX);
    for &(ti, i0, i1) in &blocks {
        let t = &p.tracks.at(ti);
        let (l, m) = slide_gaps(*t, i0, i1);
        least = least.max(l);
        most = most.min(m);
        let (left, right) = slide_sides(*t, i0, i1);
        if let Some(l) = left.map(|i| &t.clips[i]) {
            most = most.min(l.room(true, have(l)));
            least = least.max(1 - l.duration);
        }
        if let Some(r) = right.map(|i| &t.clips[i]) {
            least = least.max(-r.room(false, have(r)));
            most = most.min(r.duration - 1);
        }
    }
    (!blocks.is_empty()).then(|| (least, most.max(least)))
}

pub fn cut_ranges(p: &mut Project, spans: &[(i64, i64)], lift: bool) -> Result<Vec<(i64, i64)>> {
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
    merged
        .iter()
        .rev()
        .try_for_each(|&(s, e)| delete_range(p, s, e, !lift))?;
    Ok(merged)
}

pub fn delete_range(p: &mut Project, a: i64, b: i64, ripple: bool) -> Result<()> {
    delete_range_on(p, a, b, ripple, false)
}

pub fn delete_range_on(
    p: &mut Project,
    a: i64,
    b: i64,
    ripple: bool,
    auto_select: bool,
) -> Result<()> {
    delete_range_tracks(p, a, b, ripple, false, auto_select, None)?;
    Ok(())
}

pub fn delete_range_tracks(
    p: &mut Project,
    a: i64,
    b: i64,
    ripple: bool,
    across: bool,
    auto_select: bool,
    track: Option<&str>,
) -> Result<bool> {
    if a >= b {
        return Err(Error::usage(format!("empty range {a}..{b}")));
    }
    if let Some(id) = track {
        let ti = p
            .tracks
            .iter()
            .position(|t| t.id == id)
            .ok_or_else(|| Error::not_found(format!("there is no {id}")))?;
        unlocked(p, ti)?;
    }
    if p.tracks.iter().all(|t| t.locked) {
        unlocked(p, main_index(p))?;
    }
    take_out(p, a, b, ripple, |t| {
        let home = track == Some(t.id.as_str());
        if auto_select {
            home || t.auto_select || (ripple && t.sync_lock)
        } else if across && ripple {
            home || t.sync_lock
        } else {
            true
        }
    })
}

pub fn delete_ranges_tracks(
    p: &mut Project,
    ranges: &[crate::request::FrameRange],
    ripple: bool,
    across: bool,
    auto_select: bool,
) -> Result<(bool, Vec<(i64, i64)>)> {
    let merged = crate::request::FrameRange::coalesce(ranges.to_vec());
    if merged.is_empty() {
        return Err(Error::usage("give at least one non-empty range"));
    }
    let mut moved = false;
    for r in merged.iter().rev() {
        moved |= delete_range_tracks(p, r.start, r.end, ripple, across, auto_select, None)?;
    }
    let pairs = merged.into_iter().map(|r| (r.start, r.end)).collect();
    Ok((moved, pairs))
}

fn take_out(
    p: &mut Project,
    a: i64,
    b: i64,
    ripple: bool,
    joins: impl Fn(TrackView<'_>) -> bool,
) -> Result<bool> {
    let mut any = false;
    for ti in 0..p.tracks.len() {
        if p.tracks.at(ti).locked || !joins(p.tracks.at(ti)) {
            continue;
        }
        any = true;
        clear_range(p, ti, a, b);
        if ripple {
            close_span(p, ti, a, b)?;
        }
    }
    if any {
        subtitles::remap(p, |x| match x {
            x if a <= x && x < b => None,
            x if ripple && x >= b => Some(x - (b - a)),
            x => Some(x),
        });
    }
    Ok(any)
}

pub fn gap_at(t: TrackView<'_>, f: i64) -> Option<(i64, i64)> {
    let next = t.clips.partition_point(|c| c.start <= f);
    let prev = next.checked_sub(1).map_or(0, |i| t.clips[i].end());
    (prev <= f.max(0)).then_some((prev, t.clips.get(next)?.start))
}

pub fn gaps_on(p: &Project, auto_select: bool) -> Vec<(i64, i64)> {
    let filled = merged(
        p.tracks
            .iter()
            .filter(|t| !auto_select || t.auto_select)
            .flat_map(|t| t.clips.iter().map(|c| (c.start, c.end())))
            .collect(),
    );
    let mut gaps = Vec::new();
    if let Some(&(first, _)) = filled.first()
        && first > 0
    {
        gaps.push((0, first));
    }
    gaps.extend(filled.windows(2).map(|w| (w[0].1, w[1].0)));
    gaps
}

pub fn mark_clip_span_on(tracks: &Tracks, at: i64, auto_select: bool) -> Option<(i64, i64)> {
    let mut tracks: Vec<TrackView<'_>> = tracks
        .iter()
        .filter(|t| !auto_select || t.auto_select)
        .collect();
    tracks.sort_by_key(|t| match t.kind {
        TrackKind::Video => (0, t.number()),
        _ => (1, t.number()),
    });
    tracks
        .iter()
        .find_map(|t| t.clip_at(at).map(|i| (t.clips[i].start, t.clips[i].end())))
        .or_else(|| tracks.iter().find_map(|t| gap_at(*t, at)))
}

pub fn mark_clip_span(p: &Project, at: i64, auto_select: bool) -> Option<(i64, i64)> {
    mark_clip_span_on(&p.tracks, at, auto_select)
}

pub fn mark_clip(p: &mut Project, at: i64, auto_select: bool) -> Result<(i64, i64)> {
    let (a, b) = mark_clip_span(p, at, auto_select)
        .ok_or_else(|| Error::invalid(format!("no clip or gap under {}", p.timecode(at))))?;
    set_marks(p, None, Some(Some(a)), Some(Some(b)))?;
    Ok((a, b))
}

pub fn mark_clip_timeline(
    p: &mut Project,
    id: &str,
    at: i64,
    auto_select: bool,
) -> Result<crate::model::Marks> {
    let (a, b) = {
        let (t, sheet) = p
            .sheets()
            .find(|(t, _)| t.id == id)
            .ok_or_else(|| Error::not_found(format!("no timeline {id}")))?;
        let own = t
            .own
            .unwrap_or_else(|| crate::model::TimelineSettings::of(&p.settings));
        mark_clip_span_on(sheet.tracks, at, auto_select).ok_or_else(|| {
            let tc = crate::time::format_timecode(at, own.fps, t.start_tc, own.counts_drop_frame());
            Error::invalid(format!("no clip or gap under {tc}"))
        })?
    };
    timelines::set_marks(p, id, None, Some(Some(a)), Some(Some(b)))
}

pub fn delete_gaps(p: &mut Project) -> Result<Vec<(i64, i64)>> {
    let filled = merged(
        (p.tracks.iter())
            .flat_map(|t| t.clips.iter().map(|c| (c.start, c.end())))
            .collect(),
    );
    let gaps: Vec<(i64, i64)> = filled.windows(2).map(|w| (w[0].1, w[1].0)).collect();
    if gaps.is_empty() {
        return Err(Error::invalid("the timeline has no gap between its clips"));
    }
    let first = gaps[0].1;
    let moves = (p.tracks.iter())
        .any(|t| !t.locked && t.sync_lock && t.clips.last().is_some_and(|c| c.end() > first));
    if !moves {
        return Err(Error::invalid(
            "no unlocked track with Sync Lock on has clips after a gap",
        ));
    }
    for &(a, b) in gaps.iter().rev() {
        take_out(p, a, b, true, |t| t.sync_lock)?;
    }
    Ok(gaps)
}

pub fn close_gap(p: &mut Project, at: i64) -> Result<(i64, i64)> {
    let ti = main_index(p);
    unlocked(p, ti)?;
    let t = &p.tracks.at(ti);
    let mut gap_start = 0;
    let mut gap = None;
    for c in &t.clips {
        if gap_start <= at && at < c.start {
            gap = Some((gap_start, c.start));
            break;
        }
        gap_start = c.end();
    }
    let (a, b) = gap.ok_or_else(|| Error::invalid(format!("no gap at frame {at}")))?;
    let before = Before::of(p);
    close_span(p, ti, a, b)?;
    follow::follow(
        p,
        &before,
        &Edit {
            kept: &[(a, b)],
            ..Edit::default()
        },
    );
    Ok((a, b))
}

fn extract(p: &mut Project, ti: usize, clips: &[Clip], to: i64) -> Result<i64> {
    if let Some(c) = clips.iter().find(|c| c.start < to && to < c.end()) {
        return Err(Error::invalid(format!("cannot move {} into itself", c.id)));
    }
    let mut mapped = to;
    for c in clips.iter().rev() {
        p.tracks.clips_mut(ti).retain(|x| x.id != c.id);
        shift_from(p, ti, c.end(), -c.duration);
        if c.end() <= to {
            mapped -= c.duration;
        }
    }
    Ok(mapped)
}

fn fits_track(p: &Project, ti: usize, c: &Clip) -> Result<()> {
    let t = &p.tracks.at(ti);
    if t.kind == TrackKind::Audio && c.video {
        return Err(Error::invalid(format!(
            "{} is an audio track: only audio clips go there",
            t.id
        )));
    }
    if t.kind == TrackKind::Video && c.is_sound_block() {
        return Err(Error::invalid(format!(
            "{} is a video track: the sound of a block goes on audio tracks",
            t.id
        )));
    }
    Ok(())
}

fn track_shift(p: &mut Project, ids: &[String], track: &str) -> Result<isize> {
    let dest = tracks::resolve(p, track)?;
    let named = ids
        .iter()
        .filter_map(|id| p.find_clip(id))
        .find(|&(ti, ci)| fits_track(p, dest, &p.tracks.at(ti).clips[ci]).is_ok());
    let Some((ti, _)) = named else {
        let (ti, ci) = locate(p, &ids[0])?;
        return fits_track(p, dest, &p.tracks.at(ti).clips[ci]).map(|()| 0);
    };
    let at = |t: usize| {
        let of = p.tracks_of(p.tracks.at(t).kind);
        of.iter().position(|&x| x == t).unwrap_or(0) as isize
    };
    Ok(at(dest) - at(ti))
}

fn shifted(p: &mut Project, id: &str, shift: Option<isize>) -> Option<String> {
    let (ti, _) = p.find_clip(id)?;
    let kind = p.tracks.at(ti).kind;
    let at = p.tracks_of(kind).iter().position(|&t| t == ti)? as isize;
    let to = tracks::nth(p, kind, usize::try_from(at + shift?).unwrap_or(0));
    Some(p.tracks.at(to).id.clone())
}

fn onto_main(p: &Project, track: Option<&str>, leads: &[String]) -> bool {
    match track {
        Some(t) => t == MAIN,
        None => leads
            .first()
            .and_then(|id| p.find_clip(id))
            .is_some_and(|(ti, _)| ti == main_index(p)),
    }
}

pub fn move_clips(
    p: &mut Project,
    ids: &[String],
    to: i64,
    mode: MoveMode,
    track: Option<&str>,
    gap: bool,
) -> Result<()> {
    let parts = linked::parts(p, ids);
    if parts.rest.is_empty() {
        if mode == MoveMode::Insert && onto_main(p, track, &parts.leads) {
            linked::split_main(p, to, &parts.leads);
        }
        return move_leads(p, ids, to, mode, track, gap);
    }
    let shift = track.map(|t| track_shift(p, ids, t)).transpose()?;
    for id in &parts.leads {
        locate(p, id)?;
    }
    let lead_track = match parts.leads.first() {
        Some(l) => shifted(p, l, shift),
        None => None,
    };
    if mode == MoveMode::Insert && onto_main(p, lead_track.as_deref(), &parts.leads) {
        linked::split_main(p, to, &parts.leads);
    }
    let locked = |p: &Project, t: Option<usize>| t.is_some_and(|ti| p.tracks.at(ti).locked);
    let mut rest = Vec::new();
    let mut goes = Vec::new();
    for (id, lead) in parts.rest {
        if locked(p, p.find_clip(&id).map(|(ti, _)| ti)) {
            continue;
        }
        let target = shifted(p, &id, shift);
        if locked(p, target.as_deref().and_then(|t| p.track_index(t))) {
            continue;
        }
        rest.push((id, lead));
        goes.push(target);
    }
    if rest.is_empty() {
        return move_leads(p, &parts.leads, to, mode, lead_track.as_deref(), gap);
    }
    let from: HashMap<String, i64> = parts
        .leads
        .iter()
        .filter_map(|id| Some((id.clone(), p.clip(id)?.start)))
        .collect();
    let taken = linked::take(p, &rest)?;
    move_leads(p, &parts.leads, to, mode, lead_track.as_deref(), gap)?;
    for (part, target) in taken.into_iter().zip(goes) {
        let mut c = part.clip;
        if let (Some(l), Some(was)) = (p.clip(&part.lead), from.get(&part.lead)) {
            c.start += l.start - was;
        }
        linked::put(p, target.as_deref().unwrap_or(&part.track), c)?;
    }
    Ok(())
}

fn move_leads(
    p: &mut Project,
    ids: &[String],
    to: i64,
    mode: MoveMode,
    track: Option<&str>,
    gap: bool,
) -> Result<()> {
    if ids.is_empty() {
        return Err(Error::usage("no clips to move"));
    }
    let magnetic = p.settings.ripple_on && !gap;
    if to < 0 {
        return Err(Error::invalid("move target before 0"));
    }
    let dest = track.map(|id| tracks::resolve(p, id)).transpose()?;
    let main = main_index(p);
    let mut clips: Vec<(usize, Clip)> = Vec::new();
    for id in ids {
        let (ti, ci) = locate(p, id)?;
        clips.push((ti, p.tracks.at(ti).clips[ci].clone()));
    }
    clips.sort_by_key(|(_, c)| c.start);
    clips.dedup_by(|a, b| a.1.id == b.1.id);
    let from = clips[0].0;
    let dest = dest.unwrap_or(from);
    unlocked(p, dest)?;
    if dest != from && clips.iter().any(|(ti, _)| *ti != from) {
        return Err(Error::usage(
            "clips from several tracks keep their tracks; move them to another track one track at a time",
        ));
    }
    for (_, c) in &clips {
        fits_track(p, dest, c)?;
    }
    let on_main: Vec<Clip> = clips
        .iter()
        .filter(|(ti, _)| *ti == main)
        .map(|(_, c)| c.clone())
        .collect();
    if dest == main && from == main {
        let before = Before::of(p);
        match mode {
            MoveMode::Insert => move_insert(p, main, &on_main, to)?,
            MoveMode::Overwrite => move_overwrite(p, main, &on_main, to, magnetic),
        }
        follow::follow(p, &before, &Edit::default());
        return Ok(());
    }
    if !on_main.is_empty() && dest == from {
        let before = Before::of(p);
        let to = to + (on_main[0].start - clips[0].1.start);
        match mode {
            MoveMode::Insert => move_insert(p, main, &on_main, to)?,
            MoveMode::Overwrite => move_overwrite(p, main, &on_main, to, magnetic),
        }
        follow::follow(p, &before, &Edit::default());
        return Ok(());
    }
    let before = Before::of(p);
    let delta = to - clips[0].1.start;
    for (ti, c) in &clips {
        p.tracks.clips_mut(*ti).retain(|x| x.id != c.id);
    }
    let moved: Vec<Clip> = clips
        .iter()
        .map(|(_, c)| Clip {
            start: c.start + delta,
            ..c.clone()
        })
        .collect();
    if dest == main {
        match mode {
            MoveMode::Insert => {
                let total: i64 = moved.iter().map(|c| c.duration).sum();
                let at = if magnetic {
                    to.min(p.tracks.at(main).end())
                } else {
                    to
                };
                split_at(p, main, at);
                shift_from(p, main, at, total);
                let mut t = at;
                for mut c in moved {
                    c.start = t;
                    t += c.duration;
                    place(p, main, c);
                }
            }
            MoveMode::Overwrite => {
                let first = if magnetic {
                    to.min(p.tracks.at(main).end())
                } else {
                    to
                };
                for mut c in moved {
                    c.start += first - to;
                    clear_range(p, main, c.start, c.end());
                    place(p, main, c);
                }
            }
        }
        follow::follow(p, &before, &Edit::default());
        return Ok(());
    }
    let placed: Vec<String> = moved.iter().map(|c| c.id.clone()).collect();
    for ((own, _), c) in clips.iter().zip(moved) {
        let ti = if dest != from { dest } else { *own };
        clear_range(p, ti, c.start, c.end());
        place(p, ti, c);
    }
    if from == main && magnetic {
        let mut spans: Vec<(i64, i64)> = clips.iter().map(|(_, c)| (c.start, c.end())).collect();
        spans.sort_unstable();
        for (a, b) in spans.into_iter().rev() {
            shift_from(p, main, b, -(b - a));
        }
        follow::follow(
            p,
            &before,
            &Edit {
                placed: &placed,
                ..Edit::default()
            },
        );
        return Ok(());
    }
    Ok(())
}

fn move_insert(p: &mut Project, ti: usize, clips: &[Clip], to: i64) -> Result<()> {
    let to = extract(p, ti, clips, to)?;
    let total: i64 = clips.iter().map(|c| c.duration).sum();
    let to = to.min(p.tracks.at(ti).end());
    split_at(p, ti, to);
    shift_from(p, ti, to, total);
    let mut at = to;
    for c in clips {
        let mut c = c.clone();
        c.start = at;
        at += c.duration;
        place(p, ti, c);
    }
    Ok(())
}

fn move_overwrite(p: &mut Project, ti: usize, clips: &[Clip], to: i64, magnetic: bool) {
    p.tracks
        .clips_mut(ti)
        .retain(|c| !clips.iter().any(|m| m.id == c.id));
    let total: i64 = clips.iter().map(|c| c.duration).sum();
    let to = if magnetic {
        to.min(p.tracks.at(ti).end())
    } else {
        to
    };
    clear_range(p, ti, to, to + total);
    let mut at = to;
    for c in clips {
        let mut c = c.clone();
        c.start = at;
        at += c.duration;
        place(p, ti, c);
    }
    if magnetic {
        let mut gaps: Vec<(i64, i64)> = Vec::new();
        for c in clips {
            for (a, b) in [
                (c.start, c.end().min(to)),
                (c.start.max(to + total), c.end()),
            ] {
                if a < b {
                    gaps.push((a, b));
                }
            }
        }
        gaps.sort_unstable();
        gaps.dedup();
        for (a, b) in gaps.into_iter().rev() {
            let occupied = p
                .tracks
                .at(ti)
                .clips
                .iter()
                .any(|c| c.start < b && a < c.end());
            if !occupied {
                shift_from(p, ti, b, -(b - a));
            }
        }
    }
}

pub fn nudge(p: &mut Project, ids: &[String], by: i64, attached: bool) -> Result<()> {
    let mut ids = linked::with_ties(p, ids);
    if attached {
        let riders = riders(p, &ids);
        ids.extend(riders);
    }
    let mut moving = Vec::new();
    for id in &ids {
        let (ti, ci) = locate(p, id)?;
        moving.push((ti, p.tracks.at(ti).clips[ci].clone()));
    }
    let first = moving.iter().map(|(_, c)| c.start).min();
    let first = first.ok_or_else(|| Error::usage("no clips to nudge"))?;
    let by = by.max(-first);
    if by == 0 {
        return Ok(());
    }
    for (ti, c) in &moving {
        p.tracks.clips_mut(*ti).retain(|x| x.id != c.id);
    }
    for (ti, c) in &moving {
        let mut c = c.clone();
        c.start += by;
        clear_range(p, *ti, c.start, c.end());
        place(p, *ti, c);
    }
    Ok(())
}

fn riders(p: &Project, ids: &[String]) -> Vec<String> {
    let main = main_index(p);
    let spans: Vec<(i64, i64)> = p
        .tracks
        .at(main)
        .clips
        .iter()
        .filter(|c| ids.contains(&c.id))
        .map(|c| (c.start, c.end()))
        .collect();
    let free = |id: &String| {
        p.find_clip(id)
            .is_some_and(|(ti, _)| ti != main && !p.tracks.at(ti).locked)
    };
    let mut out: Vec<String> = Vec::new();
    for c in p.tracks.iter().flat_map(|t| t.clips) {
        let over = spans.iter().any(|&(a, b)| a <= c.start && c.start < b);
        if !over || ids.contains(&c.id) || out.contains(&c.id) {
            continue;
        }
        let group: Vec<String> = std::iter::once(c.id.clone()).chain(p.tied(&c.id)).collect();
        if group.iter().all(free) {
            out.extend(group.into_iter().filter(|x| !ids.contains(x)));
        }
    }
    out.sort();
    out.dedup();
    out
}

pub fn move_replace(p: &mut Project, id: &str, onto: &str) -> Result<()> {
    let main = main_index(p);
    if id == onto {
        return Err(Error::invalid("a clip cannot replace itself"));
    }
    let (ti, ci) = locate(p, id)?;
    let (ui, _) = locate(p, onto)?;
    if ti != main || ui != main {
        return Err(Error::invalid(
            "Replace works on Track 1; on other tracks a dropped clip overwrites",
        ));
    }
    let clip = p.tracks.at(main).clips[ci].clone();
    let parts = linked::tied_to_run(p, &[id.to_string(), onto.to_string()]);
    let taken = linked::take(p, &parts)?;
    let before = Before::of(p);
    extract(p, main, std::slice::from_ref(&clip), 0)?;
    let target = &p.tracks.at(main).clips[clip_index(p.tracks.at(main), onto)];
    let (a, b) = (target.start, target.end());
    let (ka, kb) = {
        let t = before.main_clip(onto).expect("on Track 1");
        (t.start, t.start + clip.duration.min(t.duration))
    };
    clear_range(p, main, a, b);
    shift_from(p, main, b, clip.duration - (b - a));
    place(p, main, Clip { start: a, ..clip });
    follow::follow(
        p,
        &before,
        &Edit {
            kept: &[(ka, kb)],
            ..Edit::default()
        },
    );
    for part in taken.into_iter().filter(|part| part.lead == id) {
        let mut c = part.clip;
        c.start += a - clip.start;
        linked::put(p, &part.track, c)?;
    }
    Ok(())
}

fn check_source(p: &Project, c: &Clip) -> Result<()> {
    let heard = c.heard();
    let c: &Clip = &heard;
    if c.duration < 1 {
        return Err(Error::invalid(format!(
            "{} would be shorter than one frame",
            c.id
        )));
    }
    if c.is_generator() {
        return Ok(());
    }
    let (lo, hi) = c.shown();
    if let Some(cid) = &c.compound {
        let k = p
            .compound(cid)
            .ok_or_else(|| Error::not_found(format!("no compound clip {cid}")))?;
        let frames = p.compound_frames(k);
        if lo < 0 || hi > frames {
            return Err(Error::invalid(format!(
                "{} would need frames {lo}..{hi} of its compound, which has 0..{frames}",
                c.id
            )));
        }
        return Ok(());
    }
    let m = p
        .media(&c.media)
        .ok_or_else(|| Error::not_found(format!("no media {}", c.media)))?;
    let frames = p.media_limit(m);
    let have = p.media_range(m, c);
    if lo < have.start || hi > have.end {
        return Err(Error::invalid(if m.is_still() {
            format!(
                "{} would show {} frames of {}, but a still lasts at most {frames}",
                c.id,
                hi - lo,
                m.id
            )
        } else {
            format!(
                "{} would need source frames {lo}..{hi}, but {} has 0..{frames}",
                c.id, m.id
            )
        }));
    }
    if c.audio.is_some() {
        let span = c.sound_span();
        if span.is_some_and(|(s, e)| s < -1e-6 || e > frames as f64 + 1e-6) {
            let (s, e) = span.map_or((lo, hi), |(s, e)| (s.floor() as i64, e.ceil() as i64));
            return Err(Error::invalid(format!(
                "{}'s audio would need source frames {s}..{e}, but {} has 0..{frames}",
                c.id, m.id
            )));
        }
    }
    Ok(())
}

pub fn trim(p: &mut Project, id: &str, edge: Edge, delta: i64, ripple: Option<bool>) -> Result<()> {
    let parts = linked::parts(p, &[id.to_string()]);
    let lead = parts.leads.first().map_or(id, String::as_str);
    if parts.rest.is_empty() {
        return trim_one(p, id, edge, delta, ripple);
    }
    let (ti, ci) = locate(p, lead)?;
    let was = p.tracks.at(ti).clips[ci].start;
    let taken = linked::take(p, &parts.rest)?;
    trim_one(p, lead, edge, delta, ripple)?;
    let main = ti == main_index(p);
    let moved = p.clip(lead).map_or(0, |c| c.start - was);
    for part in taken {
        let mut c = part.clip;
        let (from, old_end) = (c.start, c.end());
        match edge {
            Edge::Tail => c.duration += delta,
            Edge::Head => c.move_head(delta),
        }
        c.start = from + moved;
        check_source(p, &c)?;
        let own = p.track_index(&part.track).expect("tracks stay");
        if !main && ripples(p, own, from, ripple) {
            let at = if edge == Edge::Head { from } else { old_end };
            layers::spanning(p, own, at, old_end, c.end() - old_end)?;
            shift_from(p, own, old_end, c.end() - old_end);
        }
        linked::put(p, &part.track, c)?;
    }
    Ok(())
}

fn trim_one(p: &mut Project, id: &str, edge: Edge, delta: i64, ripple: Option<bool>) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let main = ti == main_index(p);
    let c = p.tracks.at(ti).clips[ci].clone();
    let ripple = ripples(p, ti, c.start, ripple);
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
    check_source(p, &new)?;
    if new.start < 0 {
        return Err(Error::invalid(format!("{id} would start before 0")));
    }
    let before = (main && ripple).then(|| Before::of(p));
    if ripple {
        let at = if edge == Edge::Head { c.start } else { old_end };
        layers::spanning(p, ti, at, old_end, new.end() - old_end)?;
        shift_from(p, ti, old_end, new.end() - old_end);
    } else {
        match edge {
            Edge::Tail if delta > 0 => clear_range(p, ti, old_end, new.end()),
            Edge::Head if delta < 0 => clear_range(p, ti, new.start, c.start),
            _ => {}
        }
    }
    let ci = clip_index(p.tracks.at(ti), id);
    *p.tracks.clip_mut(ti, ci) = new;
    p.tracks.clips_mut(ti).sort();
    if let Some(before) = before {
        follow::follow(
            p,
            &before,
            &Edit {
                trimmed: Some(id),
                ..Edit::default()
            },
        );
    }
    Ok(())
}

pub fn trim_across(p: &mut Project, edges: &[(String, Edge)], by: i64) -> Result<()> {
    ripple_across(p, edges, by, &[])
}

fn edit_near(p: &Project, t: TrackView<'_>, at: i64, least: i64) -> Option<i64> {
    let fps = p.fps();
    let edits = || {
        let start = t.clips.first().map(|_| 0);
        let cuts = t.clips.iter().flat_map(|c| [c.start, c.end()]);
        start
            .into_iter()
            .chain(cuts)
            .filter(|&x| (x - at).abs() * fps.den() <= fps.num() && x >= least)
    };
    (edits().filter(|&x| x <= at).max()).or_else(|| edits().filter(|&x| x > at).min())
}

fn ripple_across(p: &mut Project, edges: &[(String, Edge)], by: i64, cut: &[String]) -> Result<()> {
    if by == 0 {
        return Ok(());
    }
    let mut taken: Vec<(String, Clip, Edge)> = Vec::new();
    for (id, edge) in edges {
        if taken.iter().any(|(_, c, _)| c.id == *id) {
            continue;
        }
        let parts = linked::parts(p, std::slice::from_ref(id));
        let lead = parts.leads.first().unwrap_or(id).clone();
        let (ti, ci) = locate(p, &lead)?;
        let c = p.tracks.clips_mut(ti).remove(ci);
        taken.push((p.tracks.at(ti).id.clone(), c, *edge));
        for t in linked::take(p, &parts.rest)? {
            taken.push((t.track, t.clip, *edge));
        }
    }
    let from = |c: &Clip, edge: Edge| match edge {
        Edge::Tail => c.end(),
        Edge::Head => c.start + (-by).max(0),
    };
    let old = |c: &Clip, edge: Edge| match edge {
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
    for ti in 0..p.tracks.len() {
        let home = taken.iter().find(|(t, ..)| *t == p.tracks.at(ti).id);
        if p.tracks.at(ti).locked || (home.is_none() && !p.tracks.at(ti).sync_lock) {
            continue;
        }
        let edit = (home.is_none() && !cut.contains(&p.tracks.at(ti).id))
            .then(|| edit_near(p, p.tracks.at(ti), was, least))
            .flatten()
            .map(|x| match edge {
                Edge::Tail => x,
                Edge::Head => x + (-by).max(0),
            });
        let at = home.map_or(edit.unwrap_or(first), |(_, c, e)| from(c, *e));
        if by < 0 {
            clear_range(p, ti, at + by, at);
        } else {
            split_at(p, ti, at);
        }
        if home.is_some() {
            layers::spanning(p, ti, at, at, by)?;
        }
        shift_from(p, ti, at, by);
    }
    subtitles::remap(p, |x| match x {
        x if x >= first => Some(x + by),
        x if x >= first + by => None,
        x => Some(x),
    });
    for (track, mut x, edge) in taken {
        let start = x.start;
        match edge {
            Edge::Tail => x.duration += by,
            Edge::Head => x.move_head(-by),
        }
        x.start = start;
        check_source(p, &x)?;
        linked::put(p, &track, x)?;
    }
    Ok(())
}

fn edit_pair(t: TrackView<'_>, ci: usize, edge: Edge) -> Option<(usize, usize)> {
    let (a, b) = match edge {
        Edge::Tail => (ci, ci + 1),
        Edge::Head => (ci.wrapping_sub(1), ci),
    };
    (a < t.clips.len() && b < t.clips.len() && t.clips[a].end() == t.clips[b].start)
        .then_some((a, b))
}

fn gap_room(t: TrackView<'_>, ci: usize, edge: Edge, delta: i64, stop: bool) -> i64 {
    let c = &t.clips[ci];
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

fn movable(p: &Project, run: &[String], free: bool) -> Vec<(String, String)> {
    let open = |x: &String| {
        p.find_clip(x)
            .is_some_and(|(ti, _)| !p.tracks.at(ti).locked)
    };
    linked::tied_to_run(p, run)
        .into_iter()
        .filter(|(x, _)| !free || open(x))
        .collect()
}

fn gap_delta(p: &Project, ti: usize, ci: usize, edge: Edge, delta: i64, free: bool) -> i64 {
    let id = &p.tracks.at(ti).clips[ci].id;
    movable(p, std::slice::from_ref(id), free)
        .iter()
        .filter_map(|(id, _)| p.find_clip(id))
        .fold(
            gap_room(p.tracks.at(ti), ci, edge, delta, !free),
            |d, (pt, pc)| gap_room(p.tracks.at(pt), pc, edge, d, !free),
        )
}

fn roll_next_to_gap(
    p: &mut Project,
    (ti, ci): (usize, usize),
    edge: Edge,
    delta: i64,
    free: bool,
) -> Result<()> {
    let mut c = p.tracks.at(ti).clips[ci].clone();
    let parts = movable(p, std::slice::from_ref(&c.id), free);
    let delta = gap_delta(p, ti, ci, edge, delta, free);
    let moved = |c: &mut Clip| match edge {
        Edge::Head => c.move_head(delta),
        Edge::Tail => c.duration += delta,
    };
    moved(&mut c);
    check_source(p, &c)?;
    p.tracks.clips_mut(ti).remove(ci);
    clear_range(p, ti, c.start, c.end());
    place(p, ti, c);
    for mut part in linked::take(p, &parts)? {
        moved(&mut part.clip);
        check_source(p, &part.clip)?;
        linked::put(p, &part.track, part.clip)?;
    }
    Ok(())
}

pub fn roll(p: &mut Project, id: &str, edge: Edge, delta: i64) -> Result<()> {
    let anchor = linked::anchors(p, &[id.to_string()]);
    let id = anchor.first().map_or(id, String::as_str);
    roll_with(p, id, edge, delta, false)
}

fn roll_with(p: &mut Project, id: &str, edge: Edge, delta: i64, free: bool) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let Some((a, b)) = edit_pair(p.tracks.at(ti), ci, edge) else {
        return roll_next_to_gap(p, (ti, ci), edge, delta, free);
    };
    let mut out = p.tracks.at(ti).clips[a].clone();
    let mut inc = p.tracks.at(ti).clips[b].clone();
    let outgoing = out.id.clone();
    let parts = movable(p, &[out.id.clone(), inc.id.clone()], free);
    out.duration += delta;
    inc.move_head(delta);
    check_source(p, &out)?;
    check_source(p, &inc)?;
    *p.tracks.clip_mut(ti, a) = out;
    *p.tracks.clip_mut(ti, b) = inc;
    let taken = linked::take(p, &parts)?;
    for mut part in taken {
        if part.lead == outgoing {
            part.clip.duration += delta;
        } else {
            part.clip.move_head(delta);
        }
        check_source(p, &part.clip)?;
        linked::put(p, &part.track, part.clip)?;
    }
    Ok(())
}

pub fn slip(p: &mut Project, id: &str, delta: i64) -> Result<()> {
    for id in linked::with_ties(p, &[id.to_string()]) {
        let (ti, ci) = locate(p, &id)?;
        let mut c = p.tracks.at(ti).clips[ci].clone();
        c.walk(delta);
        check_source(p, &c)?;
        *p.tracks.clip_mut(ti, ci) = c;
    }
    Ok(())
}

struct AudioEdit {
    ti: usize,
    out: Option<usize>,
    inc: Option<usize>,
    least: i64,
    most: i64,
}

fn sound_clips(p: &Project, id: &str) -> Result<Vec<String>> {
    let (ti, _) = locate(p, id)?;
    if p.tracks.at(ti).kind == TrackKind::Audio {
        return Ok(vec![id.to_string()]);
    }
    let on_audio = |x: &String| {
        p.find_clip(x)
            .is_some_and(|(t, _)| p.tracks.at(t).kind == TrackKind::Audio)
    };
    let sounds: Vec<String> = p.tied(id).into_iter().filter(on_audio).collect();
    if sounds.is_empty() {
        return Err(Error::invalid("no clip at this edit has sound"));
    }
    Ok(sounds)
}

fn audio_edit(p: &Project, id: &str, edge: Edge) -> Result<AudioEdit> {
    let (ti, ci) = locate(p, id)?;
    let t = &p.tracks.at(ti);
    let (out, inc) = match (edit_pair(*t, ci, edge), edge) {
        (Some((a, b)), _) => (Some(a), Some(b)),
        (None, Edge::Tail) => (Some(ci), None),
        (None, Edge::Head) => (None, Some(ci)),
    };
    let c = |i: usize| &t.clips[i];
    let (least, most) = match (out, inc) {
        (Some(a), Some(b)) => (1 - c(a).duration, c(b).duration - 1),
        (Some(i), _) => (
            1 - c(i).duration,
            t.clips
                .get(i + 1)
                .map_or(i64::MAX, |n| n.start - c(i).end()),
        ),
        (_, Some(i)) => (
            i.checked_sub(1).map_or(0, |k| t.clips[k].end()) - c(i).start,
            c(i).duration - 1,
        ),
        (None, None) => (0, 0),
    };
    Ok(AudioEdit {
        ti,
        out,
        inc,
        least: least.min(0),
        most: most.max(0),
    })
}

fn audio_moved(p: &Project, e: &AudioEdit, by: i64) -> Result<Vec<(usize, Clip)>> {
    let mut moved = Vec::new();
    for (i, tail) in [(e.out, true), (e.inc, false)] {
        let Some(i) = i else {
            continue;
        };
        let mut c = p.tracks.at(e.ti).clips[i].clone();
        if tail {
            c.duration += by;
        } else {
            c.move_head(by);
        }
        check_source(p, &c)?;
        moved.push((i, c));
    }
    Ok(moved)
}

pub fn furthest(from: i64, dir: i64, fits: impl Fn(i64) -> bool) -> i64 {
    let (mut ok, mut step) = (from, 1i64);
    while step < 1 << 40 && fits(from + dir * step) {
        ok = from + dir * step;
        step *= 2;
    }
    let mut bad = from + dir * step;
    while (bad - ok).abs() > 1 {
        let mid = ok + (bad - ok) / 2;
        if fits(mid) {
            ok = mid;
        } else {
            bad = mid;
        }
    }
    ok
}

pub fn audio_roll_room(p: &Project, id: &str, edge: Edge) -> Result<(i64, i64)> {
    let (mut least, mut most) = (i64::MIN, i64::MAX);
    for s in sound_clips(p, id)? {
        let e = audio_edit(p, &s, edge)?;
        let fits = |by: i64| (e.least..=e.most).contains(&by) && audio_moved(p, &e, by).is_ok();
        least = least.max(furthest(0, -1, fits));
        most = most.min(furthest(0, 1, fits));
    }
    Ok((least, most))
}

pub fn audio_roll(p: &mut Project, id: &str, edge: Edge, delta: i64) -> Result<()> {
    let (least, most) = audio_roll_room(p, id, edge)?;
    for s in sound_clips(p, id)? {
        let e = audio_edit(p, &s, edge)?;
        for (i, c) in audio_moved(p, &e, delta.clamp(least, most))? {
            *p.tracks.clip_mut(e.ti, i) = c;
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

fn playhead_targets(p: &Project, edge: Edge, at: i64, ids: &[String]) -> Result<Vec<String>> {
    if !ids.is_empty() {
        return Ok(ids.to_vec());
    }
    let t = &p.tracks.at(main_index(p));
    let ci =
        under_playhead(*t, edge, at).ok_or_else(|| Error::invalid("no clip under the playhead"))?;
    Ok(vec![t.clips[ci].id.clone()])
}

fn roll_targets(p: &Project, edge: Edge, at: i64, ids: &[String]) -> Result<Vec<String>> {
    if !ids.is_empty() {
        return Ok(ids.to_vec());
    }
    let found: Vec<String> = p
        .tracks
        .iter()
        .filter_map(|t| under_playhead(t, edge, at).map(|ci| t.clips[ci].id.clone()))
        .collect();
    match found.is_empty() {
        true => Err(Error::invalid("no clip under the playhead")),
        false => Ok(found),
    }
}

fn short_of_source(p: &Project, id: &str, edge: Edge, delta: i64) -> bool {
    let Some((ti, ci)) = p.find_clip(id) else {
        return false;
    };
    let t = &p.tracks.at(ti);
    let (ends, delta) = match edit_pair(*t, ci, edge) {
        Some((a, b)) => (vec![(a, false), (b, true)], delta),
        None => (
            vec![(ci, edge == Edge::Head)],
            gap_delta(p, ti, ci, edge, delta, true),
        ),
    };
    let run: Vec<String> = ends.iter().map(|&(k, _)| t.clips[k].id.clone()).collect();
    let heads = |id: &String| ends.iter().any(|&(k, head)| head && t.clips[k].id == *id);
    (run.iter().map(|id| (id.clone(), id.clone())))
        .chain(movable(p, &run, true))
        .filter_map(|(x, lead)| Some((p.clip(&x)?.clone(), heads(&lead))))
        .any(|(mut c, head)| {
            match head {
                true => c.move_head(delta),
                false => c.duration += delta,
            }
            c.duration >= 1 && check_source(p, &c).is_err()
        })
}

fn frames_to_playhead(p: &Project, id: &str, edge: Edge, at: i64) -> Result<i64> {
    let c = p
        .clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    Ok(match edge {
        Edge::Head => at - c.start,
        Edge::Tail => at - c.end(),
    })
}

pub fn trim_to(
    p: &mut Project,
    edge: Edge,
    at: i64,
    ids: &[String],
    ripple: Option<bool>,
) -> Result<()> {
    for id in playhead_targets(p, edge, at, ids)? {
        let delta = frames_to_playhead(p, &id, edge, at)?;
        if delta != 0 {
            trim(p, &id, edge, delta, ripple)?;
        }
    }
    Ok(())
}

pub fn trim_to_across(
    p: &mut Project,
    edge: Edge,
    at: i64,
    ids: &[String],
    ripple: bool,
) -> Result<Option<i64>> {
    let found: Vec<String> = match ids.is_empty() {
        false => ids.to_vec(),
        true => (p.tracks.iter())
            .filter(|t| t.auto_select && !t.locked)
            .filter_map(|t| under_playhead(t, edge, at).map(|ci| t.clips[ci].id.clone()))
            .collect(),
    };
    if found.is_empty() {
        return Err(Error::invalid("no clip under the playhead"));
    }
    let mut moves = Vec::new();
    for id in &found {
        let (ti, ci) = locate(p, id)?;
        let c = &p.tracks.at(ti).clips[ci];
        let frame = if edge == Edge::Head { c.start } else { c.end() };
        let rank = (p.tracks.at(ti).kind == TrackKind::Audio, ti);
        let delta = frames_to_playhead(p, id, edge, at)?;
        moves.push((rank, frame, id.clone(), delta));
    }
    unlinked(p, &found, |p| {
        if !ripple {
            for (.., id, delta) in moves.into_iter().filter(|m| m.3 != 0) {
                trim(p, &id, edge, delta, Some(false))?;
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
            cut.push(p.tracks.at(locate(p, &id)?.0).id.clone());
            if delta != 0 {
                trim(p, &id, edge, delta, Some(false))?;
            }
        }
        let edges: Vec<(String, Edge)> = group.into_iter().map(|(.., id, _)| (id, edge)).collect();
        let by = if edge == Edge::Head { -delta } else { delta };
        ripple_across(p, &edges, by, &cut)?;
        Ok((edge == Edge::Head).then_some(frame))
    })
}

fn unlinked<T>(
    p: &mut Project,
    ids: &[String],
    edit: impl FnOnce(&mut Project) -> Result<T>,
) -> Result<T> {
    let mut kept = Vec::new();
    for id in ids {
        let (ti, ci) = locate(p, id)?;
        if let Some(l) = p.tracks.clip_mut(ti, ci).link.take() {
            kept.push((id.clone(), l));
        }
    }
    let out = edit(p);
    for (id, l) in kept {
        if let Some((ti, ci)) = p.find_clip(&id) {
            p.tracks.clip_mut(ti, ci).link = Some(l);
        }
    }
    out
}

pub fn ripple_gap(p: &mut Project, track: &str, at: i64, edge: Edge, by: i64) -> Result<()> {
    let ti = (p.tracks.iter())
        .position(|t| t.id == track)
        .ok_or_else(|| Error::not_found(format!("there is no {track}")))?;
    unlocked(p, ti)?;
    let t = &p.tracks.at(ti);
    let inside = t.clip_at(at).is_some();
    let next = (t.clips.get(t.clips.partition_point(|c| c.start <= at))).map(|c| c.start);
    let (Some(b), false) = (next, inside) else {
        return Err(Error::invalid(format!(
            "{track} has no gap with a clip after it at frame {at}"
        )));
    };
    let a = (t.clips.iter())
        .map(Clip::end)
        .filter(|&e| e <= at)
        .max()
        .unwrap_or(0);
    let grow = if edge == Edge::Head { -by } else { by };
    if b - a + grow < 0 {
        return Err(Error::invalid(format!("the gap is {} frames long", b - a)));
    }
    let joins = |t: TrackView<'_>| t.id == track || t.sync_lock;
    match (grow < 0, edge) {
        _ if grow == 0 => {}
        (true, Edge::Head) => {
            take_out(p, a, a - grow, true, joins)?;
        }
        (true, Edge::Tail) => {
            take_out(p, b + grow, b, true, joins)?;
        }
        (false, Edge::Head) => open_all(p, a, grow, joins),
        (false, Edge::Tail) => open_all(p, b, grow, joins),
    }
    Ok(())
}

pub fn roll_to(p: &mut Project, edge: Edge, at: i64, ids: &[String]) -> Result<()> {
    let targets = roll_targets(p, edge, at, ids)?;
    let main = main_index(p);
    let open =
        |p: &Project, x: &String| p.find_clip(x).map(|(ti, _)| (ti, !p.tracks.at(ti).locked));
    let mut seen = HashSet::new();
    let mut leads = Vec::new();
    for id in &targets {
        if seen.contains(id) || open(p, id).is_none_or(|(_, free)| !free) {
            continue;
        }
        let group: Vec<String> = std::iter::once(id.clone())
            .chain(p.tied(id))
            .filter(|x| open(p, x).is_some_and(|(_, free)| free))
            .collect();
        let lead = group
            .iter()
            .find(|x| open(p, x).is_some_and(|(ti, _)| ti == main))
            .unwrap_or(id)
            .clone();
        seen.extend(group);
        leads.push(lead);
    }
    for id in leads {
        let delta = frames_to_playhead(p, &id, edge, at)?;
        if delta != 0 && !short_of_source(p, &id, edge, delta) {
            roll_with(p, &id, edge, delta, true)?;
        }
    }
    Ok(())
}

pub(super) fn grouped_by_end(p: &Project, ids: &[String]) -> Result<Vec<Vec<String>>> {
    let mut items: Vec<(i64, i64, String)> = Vec::new();
    for id in &linked::leads(p, ids) {
        let c = p
            .clip(id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        items.push((c.end(), c.start, id.clone()));
    }
    items.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    let mut groups: Vec<(i64, Vec<String>)> = Vec::new();
    for (end, _, id) in items {
        match groups.last_mut() {
            Some((g_end, list)) if *g_end == end => list.push(id),
            _ => groups.push((end, vec![id])),
        }
    }
    Ok(groups.into_iter().map(|(_, list)| list).collect())
}

pub(super) fn group_with_links(p: &Project, leads: &[String]) -> Vec<(String, bool)> {
    let mut items: Vec<(bool, String)> = linked::with_ties(p, leads)
        .into_iter()
        .map(|id| (leads.contains(&id), id))
        .collect();
    items.sort_by_key(|(lead, _)| *lead);
    items.into_iter().map(|(lead, id)| (id, lead)).collect()
}

pub(super) fn ripple_tail_group_across(p: &mut Project, moves: &[(String, i64)]) -> Result<()> {
    let mut active: Vec<(usize, String, i64)> = moves
        .iter()
        .filter(|(_, by)| *by != 0)
        .map(|(id, by)| Ok((locate(p, id)?.0, id.clone(), *by)))
        .collect::<Result<_>>()?;
    if active.is_empty() {
        return Ok(());
    }
    active.sort_by_key(|(ti, _, _)| *ti);
    let sync_by = active[0].2;
    if moves.iter().all(|(_, by)| *by == sync_by) {
        let edges: Vec<(String, Edge)> = active
            .into_iter()
            .map(|(_, id, _)| (id, Edge::Tail))
            .collect();
        return trim_across(p, &edges, sync_by);
    }
    let mut taken: Vec<(String, Clip, i64)> = Vec::new();
    for (_, id, by) in &active {
        if taken.iter().any(|(_, c, _)| c.id == *id) {
            continue;
        }
        let parts = linked::parts(p, std::slice::from_ref(id));
        let lead = parts.leads.first().unwrap_or(id).clone();
        let (ti, ci) = locate(p, &lead)?;
        let c = p.tracks.clips_mut(ti).remove(ci);
        let lead_by = moves
            .iter()
            .find(|(mid, _)| *mid == lead)
            .map_or(*by, |(_, b)| *b);
        taken.push((p.tracks.at(ti).id.clone(), c, lead_by));
        for t in linked::take(p, &parts.rest)? {
            let own_by = moves
                .iter()
                .find(|(mid, _)| *mid == t.clip.id)
                .map_or(*by, |(_, b)| *b);
            taken.push((t.track, t.clip, own_by));
        }
    }
    let Some(first) = taken
        .iter()
        .find(|(_, c, _)| c.id == active[0].1)
        .map(|(_, c, _)| c.end())
    else {
        return Ok(());
    };
    let least = (-sync_by).max(0);
    for ti in 0..p.tracks.len() {
        let home = taken.iter().find(|(t, ..)| *t == p.tracks.at(ti).id);
        if p.tracks.at(ti).locked || (home.is_none() && !p.tracks.at(ti).sync_lock) {
            continue;
        }
        let (at, by) = match home {
            Some((_, c, by)) => (c.end(), *by),
            None => (
                edit_near(p, p.tracks.at(ti), first, least).unwrap_or(first),
                sync_by,
            ),
        };
        if by < 0 {
            clear_range(p, ti, at + by, at);
        } else if by > 0 {
            split_at(p, ti, at);
        }
        if by != 0 {
            if home.is_some() {
                layers::spanning(p, ti, at, at, by)?;
            }
            shift_from(p, ti, at, by);
        }
    }
    subtitles::remap(p, |x| match x {
        x if x >= first => Some(x + sync_by),
        x if x >= first + sync_by => None,
        x => Some(x),
    });
    for (track, mut x, by) in taken {
        x.duration += by;
        check_source(p, &x)?;
        linked::put(p, &track, x)?;
    }
    Ok(())
}

fn gap_after_group_across(p: &mut Project, gaps: &[(String, i64)]) -> Result<()> {
    let mut active: Vec<(usize, String, i64)> = gaps
        .iter()
        .filter(|(_, frames)| *frames > 0)
        .map(|(id, frames)| Ok((locate(p, id)?.0, id.clone(), *frames)))
        .collect::<Result<_>>()?;
    if active.is_empty() {
        return Ok(());
    }
    active.sort_by_key(|(ti, _, _)| *ti);
    let sync_frames = active[0].2;
    let mut first = None;
    let mut homes: Vec<(String, i64, i64)> = Vec::new();
    for (_, id, frames) in &active {
        let parts = linked::parts(p, std::slice::from_ref(id));
        let lead = parts.leads.first().map_or(id.as_str(), String::as_str);
        let (ti, ci) = locate(p, lead)?;
        let end = p.tracks.at(ti).clips[ci].end();
        first.get_or_insert(end);
        let tid = p.tracks.at(ti).id.clone();
        if !homes.iter().any(|(t, ..)| *t == tid) {
            homes.push((tid, end, *frames));
        }
        for (other, _) in &parts.rest {
            let (oti, oci) = locate(p, other)?;
            let otid = p.tracks.at(oti).id.clone();
            if !homes.iter().any(|(t, ..)| *t == otid) {
                homes.push((otid, p.tracks.at(oti).clips[oci].end(), *frames));
            }
        }
    }
    let Some(first) = first else {
        return Ok(());
    };
    for ti in 0..p.tracks.len() {
        let home = homes.iter().find(|(t, ..)| *t == p.tracks.at(ti).id);
        if p.tracks.at(ti).locked || (home.is_none() && !p.tracks.at(ti).sync_lock) {
            continue;
        }
        let (at, frames) = match home {
            Some(&(_, end, frames)) => (end, frames),
            None => (
                edit_near(p, p.tracks.at(ti), first, 0).unwrap_or(first),
                sync_frames,
            ),
        };
        if home.is_some() {
            layers::spanning(p, ti, at, at, frames)?;
        } else {
            split_at(p, ti, at);
        }
        shift_from(p, ti, at, frames);
    }
    subtitles::remap(p, |x| {
        if x >= first {
            Some(x + sync_frames)
        } else {
            Some(x)
        }
    });
    Ok(())
}

pub fn change_duration(
    p: &mut Project,
    ids: &[String],
    frames: i64,
    ripple: Option<bool>,
    extend: bool,
    across: bool,
) -> Result<()> {
    if frames < 1 {
        return Err(Error::invalid("duration must be at least one frame"));
    }
    let groups = grouped_by_end(p, ids)?;
    let ripple_across = across && ripple == Some(true);
    for group in groups {
        if ripple_across {
            let mut trims = Vec::new();
            let mut gaps = Vec::new();
            for id in &group {
                let Some(c) = p.clip(id) else {
                    continue;
                };
                let room = p
                    .source_range(c)
                    .map_or(i64::MAX / 4, |have| c.room(true, have));
                let by = (frames - c.duration).min(room);
                if by != 0 {
                    trims.push((id.clone(), by));
                }
                let rest = frames - c.duration - by;
                if extend && rest > 0 {
                    gaps.push((id.clone(), rest));
                }
            }
            ripple_tail_group_across(p, &trims)?;
            gap_after_group_across(p, &gaps)?;
        } else {
            for id in group {
                let Some(c) = p.clip(&id) else {
                    continue;
                };
                let duration = c.duration;
                let room = p
                    .source_range(c)
                    .map_or(i64::MAX / 4, |have| c.room(true, have));
                let by = (frames - duration).min(room);
                if by != 0 {
                    trim(p, &id, Edge::Tail, by, ripple)?;
                }
                let rest = frames - duration - by;
                if extend && rest > 0 {
                    gap_after(p, &id, rest, ripple)?;
                }
            }
        }
    }
    Ok(())
}

fn gap_after(p: &mut Project, id: &str, frames: i64, ripple: Option<bool>) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let c = &p.tracks.at(ti).clips[ci];
    let end = c.end();
    if !ripples(p, ti, c.start, ripple) {
        return Ok(());
    }
    let before = (ti == main_index(p)).then(|| Before::of(p));
    shift_from(p, ti, end, frames);
    if let Some(before) = before {
        follow::follow(p, &before, &Edit::default());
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
    c: &Clip,
    speed: f64,
    fit: Refit,
    at: Option<i64>,
) -> (Clip, i64, String) {
    let mut n = c.clone();
    let (first, last) = (c.source_at(c.start), c.source_at(c.end() - 1));
    let span: f64 = c
        .runs(c.start, c.end())
        .into_iter()
        .map(|(a, b)| (b - a) as f64 * c.speed_at(a).abs())
        .sum();
    let frozen = span == 0.0;
    let span = if frozen { c.duration as f64 } else { span };
    let back = match c.constant_speed() {
        Some(v) => v < 0.0,
        None => last < first,
    };
    n.source_in = if speed == 0.0 {
        at.filter(|&t| c.start <= t && t < c.end())
            .map_or(first, |t| c.source_at(t))
    } else if (speed < 0.0) != back {
        last
    } else {
        first
    };
    n.speed = (speed != 1.0).then(|| Speed {
        effect: c
            .speed
            .as_ref()
            .and_then(|s| s.effect.as_ref())
            .map(|_| time_effect(c.speed.as_ref(), speed).into()),
        ..Speed::constant(speed)
    });
    let want = if fit != Refit::Keep && speed != 0.0 && !frozen {
        ((span / speed.abs()) + 1e-6).floor().max(1.0) as i64
    } else {
        c.duration
    };
    (n, want, format!("at {}%", Speed::percent(speed)))
}

pub fn change_speed(
    p: &mut Project,
    ids: &[String],
    speed: f64,
    (fit, at): (Refit, Option<i64>),
    timing: KeyTiming,
) -> Result<()> {
    if !speed.is_finite() || (speed != 0.0 && !Speed::RANGE.contains(&speed.abs())) {
        return Err(Error::invalid(format!(
            "speed {speed} isn't 0 (a freeze frame) or 0.01% to 100000% either way: \
             speed.set also makes a freeze frame from a forward speed under 0.01%"
        )));
    }
    for id in &linked::with_ties(p, ids) {
        let c = p
            .clip(id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        if !c.takes_speed() {
            return Err(Error::invalid(format!(
                "{id} has no source media: it has no speed to change"
            )));
        }
    }
    if fit == Refit::RippleAcross {
        for group in grouped_by_end(p, ids)? {
            let mut trims = Vec::new();
            let mut to_stretch = Vec::new();
            for (id, lead) in group_with_links(p, &group) {
                let Some(c) = p.clip(&id).cloned() else {
                    continue;
                };
                let (n, want, at_speed) = plain_speed_edit(&c, speed, fit, at);
                let lo = repaced(p, &c, n, want, &at_speed)?;
                if lead && lo != c.duration {
                    trims.push((id.clone(), lo - c.duration));
                }
                let steady = c.constant_speed();
                if timing == KeyTiming::Stretch && speed != 0.0 && steady != Some(0.0) {
                    to_stretch.push((c, steady));
                }
            }
            ripple_tail_group_across(p, &trims)?;
            for (old, steady) in to_stretch {
                stretched(p, &old, speed, steady)?;
            }
        }
        return Ok(());
    }
    for (id, lead) in speed::latest_first(p, ids) {
        let c = p.clip(&id).expect("found").clone();
        let (n, want, at_speed) = plain_speed_edit(&c, speed, fit, at);
        if lead {
            retimed(p, &c, n, want, fit, &at_speed)?;
        } else {
            repaced(p, &c, n, want, &at_speed)?;
        }
        let steady = c.constant_speed();
        if timing == KeyTiming::Stretch && speed != 0.0 && steady != Some(0.0) {
            stretched(p, &c, speed, steady)?;
        }
    }
    Ok(())
}

fn stretched(p: &mut Project, old: &Clip, speed: f64, steady: Option<f64>) -> Result<()> {
    let (ti, ci) = locate(p, &old.id)?;
    let new = p.tracks.at(ti).clips[ci].clone();
    let Some(mut pic) = new.picture.clone().filter(|pic| pic.is_keyed()) else {
        return Ok(());
    };
    let (from, to) = (
        old.source_at(old.start) as f64,
        new.source_at(new.start) as f64,
    );
    let source = |t: f64| match steady {
        Some(v) => from + (t - old.start as f64) * v,
        None => old.source_at(t.round() as i64) as f64,
    };
    let conv = |k: i64| {
        let t = new.key_time(k);
        new.key_at(new.start as f64 + (source(t) - to) / speed)
            .round() as i64
    };
    let ratio = |k: i64| old.speed_at(new.key_time(k).round() as i64) / speed;
    pic.scale_value_times(&conv, &ratio);
    p.tracks.clip_mut(ti, ci).picture = Some(pic);
    Ok(())
}

pub(super) fn stretch_clip_keys(p: &mut Project, old: &Clip, id: &str) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let cur = &p.tracks.at(ti).clips[ci];
    if cur.duration == old.duration && cur.start == old.start {
        return Ok(());
    }
    let mut new = cur.clone();
    let r = new.duration as f64 / old.duration.max(1) as f64;
    let conv = |k: i64| {
        let t_old = cur.key_time(k);
        let t_new = cur.start as f64 + (t_old - old.start as f64) * r;
        cur.key_at(t_new).round() as i64
    };
    let keys = new.audio.as_ref().map(|a| {
        (
            crate::keyframes::scaled(&a.gain_keys, conv, r),
            crate::keyframes::scaled(&a.pan_keys, conv, r),
        )
    });
    if let (Some(a), Some((gain, pan))) = (new.audio.as_mut(), keys) {
        a.gain_keys = gain;
        a.pan_keys = pan;
    }
    if new.picture.as_ref().is_some_and(|pic| pic.is_keyed()) {
        let shared = new.shares_grade();
        let mut pic = new.picture.take().expect("keyed");
        pic.keeping_grade(shared, |pic| pic.scale_times(&conv, &|_| r));
        new.picture = Some(pic);
    }
    if let Some(mut v) = new.versions.take() {
        for g in v.grades_mut() {
            g.map_key_frames(conv);
        }
        new.versions = Some(v);
    }
    *p.tracks.clip_mut(ti, ci) = new;
    Ok(())
}

fn retimed(p: &mut Project, c: &Clip, n: Clip, want: i64, fit: Refit, how: &str) -> Result<()> {
    let lo = repaced(p, c, n, want, how)?;
    if lo != c.duration {
        match fit {
            Refit::RippleAcross => trim_across(p, &[(c.id.clone(), Edge::Tail)], lo - c.duration)?,
            _ => trim(
                p,
                &c.id,
                Edge::Tail,
                lo - c.duration,
                Some(fit == Refit::Ripple),
            )?,
        }
    }
    Ok(())
}

fn fitting(p: &Project, c: &Clip, n: &Clip, want: i64, how: &str) -> Result<i64> {
    let fits = |d: i64| {
        let mut x = n.clone();
        x.duration = d;
        check_source(p, &x).is_ok()
    };
    if !fits(1) {
        return Err(Error::invalid(format!(
            "{} has no media to play {how}",
            c.id
        )));
    }
    let (mut lo, mut hi) = (1, want.max(1) + 1);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(lo)
}

fn repaced(p: &mut Project, c: &Clip, mut n: Clip, want: i64, how: &str) -> Result<i64> {
    let lo = fitting(p, c, &n, want, how)?;
    let keys = n.audio.as_ref().map(|a| {
        (
            crate::keyframes::retimed(&a.gain_keys, c, &n),
            crate::keyframes::retimed(&a.pan_keys, c, &n),
        )
    });
    if let (Some(a), Some((gain, pan))) = (n.audio.as_mut(), keys) {
        a.gain_keys = gain;
        a.pan_keys = pan;
    }
    if n.picture.as_ref().is_some_and(|pic| pic.is_keyed()) {
        let shared = n.shares_grade();
        let mut pic = n.picture.take().expect("keyed");
        pic.keeping_grade(shared, |pic| pic.retimed_to(c, &n));
        n.picture = Some(pic);
    }
    if let Some(mut v) = n.versions.take() {
        for g in v.grades_mut() {
            g.map_key_frames(|f| n.key_at(c.key_time(f)).round() as i64);
        }
        n.versions = Some(v);
    }
    let (ti, ci) = locate(p, &c.id)?;
    *p.tracks.clip_mut(ti, ci) = n;
    Ok(lo)
}

pub(crate) fn time_effect(old: Option<&Speed>, speed: f64) -> serde_json::Value {
    let schema = if speed == 0.0 {
        "FreezeFrame.1"
    } else {
        "LinearTimeWarp.1"
    };
    match old.and_then(|s| s.effect.as_deref()).cloned() {
        Some(mut e) if e["OTIO_SCHEMA"] == schema => {
            e["time_scalar"] = json!(speed);
            e
        }
        _ => json!({
            "OTIO_SCHEMA": schema,
            "name": "",
            "effect_name": "",
            "time_scalar": speed,
            "metadata": {},
        }),
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClipProps {
    pub enabled: Option<bool>,
    pub muted: Option<bool>,
    pub gain_db: Option<f64>,
    pub gain_by: Option<f64>,
    pub pan: Option<f64>,
    pub pan_on: Option<bool>,
    pub equalizer: Option<Option<crate::request::EqualizerSet>>,
    pub dialogue_leveler: Option<Option<crate::request::DialogueLevelerSet>>,
    pub compressor: Option<Option<crate::request::CompressorSet>>,
    pub noise_reduction: Option<Option<crate::request::NoiseReductionSet>>,
    pub reverb: Option<Option<crate::request::ReverbSet>>,
    pub fade_in: Option<Option<crate::request::SoundFadeSet>>,
    pub fade_out: Option<Option<crate::request::SoundFadeSet>>,
    pub at: Option<i64>,
    pub name: Option<Option<String>>,
    pub color: Option<Option<String>>,
    pub voice_isolation: Option<f64>,
    pub voice_isolation_on: Option<bool>,
    pub retime: Option<crate::model::ClipRetime>,
    pub render_cache: Option<crate::model::ClipCache>,
    pub elastic_wave: Option<crate::model::ElasticWave>,
    pub channel: Option<u32>,
}

fn one_channel(p: &Project, c: &Clip) -> bool {
    match (c.audio.as_ref(), p.media(&c.media)) {
        (Some(a), Some(m)) => m.info.heard(a).len() == 1,
        _ => false,
    }
}

fn set_channel(p: &mut Project, ids: &[String], n: u32) -> Result<()> {
    let mut targets = Vec::new();
    for id in ids {
        let c = p
            .clip(id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        if !one_channel(p, c) {
            return Err(Error::invalid(format!(
                "{id} is not a sound clip of one channel"
            )));
        }
        let info = &p.media(&c.media).expect("one channel has media").info;
        let (stream, ch) = info.of_embedded(n).ok_or_else(|| {
            Error::invalid(format!(
                "{} has no channel {n} (1..{})",
                c.media,
                info.embedded_count()
            ))
        })?;
        let channels = match info.stream_channels(stream) {
            0 | 1 => Vec::new(),
            _ => vec![ch],
        };
        targets.push((id.clone(), stream, channels.clone()));
        for o in p.tied(id) {
            if let Some(oc) = p.clip(&o)
                && oc.media == c.media
                && one_channel(p, oc)
            {
                targets.push((o, stream, channels.clone()));
            }
        }
    }
    for (id, stream, channels) in targets {
        let (ti, ci) = locate(p, &id)?;
        if let Some(a) = p.tracks.clip_mut(ti, ci).audio.as_mut() {
            a.stream = stream;
            a.channels = channels;
        }
    }
    Ok(())
}

pub const ISOLATION: std::ops::RangeInclusive<f64> = 0.0..=100.0;

pub const FIRST_ISOLATION: f64 = 100.0;

pub fn checked_isolation(amount: f64) -> Result<f64> {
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

pub fn changed_isolation(
    old: Option<crate::model::VoiceIsolation>,
    on: Option<bool>,
    amount: Option<f64>,
) -> Option<crate::model::VoiceIsolation> {
    if on.is_none() && amount.is_none() {
        return old;
    }
    Some(crate::model::VoiceIsolation {
        on: on.unwrap_or(true),
        amount: amount.or(old.map(|v| v.amount)).unwrap_or(FIRST_ISOLATION),
    })
}

pub fn isolation_runs(on: Option<bool>, amount: Option<f64>) -> bool {
    match (on, amount) {
        (Some(false), _) | (None, None) => false,
        (_, Some(a)) => a > 0.0,
        (Some(true), None) => true,
    }
}

pub fn set_clips(p: &mut Project, ids: &[String], props: &ClipProps) -> Result<()> {
    if let Some(g) = props.gain_db {
        crate::keyframes::checked(g)?;
    }
    if props.gain_by.is_some() && props.gain_db.is_some() {
        return Err(Error::usage("give `gain_db` or `gain_by`, not both"));
    }
    let pan = props.pan.map(crate::keyframes::clamped_pan).transpose()?;
    if let Some(Some(set)) = &props.equalizer {
        crate::equalizer::check(set)?;
    }
    if let Some(Some(set)) = &props.dialogue_leveler {
        crate::leveler::check(set)?;
    }
    if let Some(Some(set)) = &props.compressor {
        crate::compressor::check(set)?;
    }
    if let Some(Some(set)) = &props.noise_reduction {
        crate::noise_reduction::check(set)?;
    }
    if let Some(Some(set)) = &props.reverb {
        crate::reverb::check(set)?;
    }
    if let Some(Some(c)) = &props.color {
        check_clip_color(c)?;
    }
    if let Some(n) = props.channel {
        set_channel(p, ids, n)?;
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
        true => linked::sounds(p, ids),
        false => Vec::new(),
    };
    if props.gain_db.is_some() {
        keyframes::check_keyed_gain(p, &heard, props.at)?;
    }
    if props.pan.is_some() {
        keyframes::check_keyed_pan(p, &heard, props.at)?;
    }
    for id in ids {
        let (ti, ci) = locate(p, id)?;
        let mut c = p.tracks.clip_mut(ti, ci);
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
            if !c.video || c.media.is_empty() {
                return Err(Error::invalid(format!("{id} has no picture of its media")));
            }
            c.retime = r;
        }
        if let Some(r) = props.render_cache {
            if !c.video || c.media.is_empty() {
                return Err(Error::invalid(format!("{id} has no picture of its media")));
            }
            c.render_cache = r;
        }
    }
    let mut flips = Vec::new();
    for id in &heard {
        let (ti, ci) = locate(p, id)?;
        let channels = p.tracks.at(ti).format.channels();
        let mut c = p.tracks.clip_mut(ti, ci);
        let at = props.at.map(|t| c.content_at(t));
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
                    flips.push((id.clone(), w.is_off()));
                }
                a.elastic_wave = w;
            }
            match (pan, at) {
                (Some(pan), Some(frame)) if a.is_pan_keyed() => {
                    keyframes::put_value(&mut a.pan_keys, frame, pan);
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
                    .map(|set| crate::equalizer::patched(a.equalizer.as_ref(), set))
                    .transpose()?;
            }
            if let Some(change) = &props.dialogue_leveler {
                a.dialogue_leveler = change
                    .as_ref()
                    .map(|set| crate::leveler::patched(a.dialogue_leveler, set))
                    .transpose()?;
            }
            if let Some(change) = &props.compressor {
                a.compressor = change
                    .as_ref()
                    .map(|set| crate::compressor::patched(a.compressor, set))
                    .transpose()?;
            }
            if let Some(change) = &props.noise_reduction {
                a.noise_reduction = change
                    .as_ref()
                    .map(|set| crate::noise_reduction::patched(a.noise_reduction, set))
                    .transpose()?;
            }
            if let Some(change) = &props.reverb {
                let reverb = change
                    .as_ref()
                    .map(|set| crate::reverb::patched(a.reverb, set))
                    .transpose()?;
                if reverb.is_some_and(|r| r.on) && channels > crate::reverb::MOST_CHANNELS {
                    return Err(Error::invalid(format!(
                        "{id} is on a track of {channels} channels: a Reverb takes 2 at most"
                    )));
                }
                a.reverb = reverb;
            }
            match (props.gain_db, at) {
                (Some(g), Some(frame)) if a.is_keyed() => {
                    keyframes::put_value(&mut a.gain_keys, frame, g);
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
                    .map(|set| crate::fades::patched(a.fade_in, set))
                    .transpose()?;
            }
            if let Some(change) = &props.fade_out {
                a.fade_out = change
                    .as_ref()
                    .map(|set| crate::fades::patched(a.fade_out, set))
                    .transpose()?;
            }
            if props.fade_in.is_some() || props.fade_out.is_some() {
                crate::fades::fitted(id, a, duration)?;
            }
        }
    }
    if let Some(by) = props.gain_by {
        let mut raised = false;
        for id in linked::sounds(p, ids) {
            let (ti, ci) = locate(p, &id)?;
            if let Some(a) = p.tracks.clip_mut(ti, ci).audio.as_mut() {
                a.raise(by);
                raised = true;
            }
        }
        if !raised {
            return Err(Error::invalid("none of these clips has sound"));
        }
    }
    for (id, off) in flips {
        speed::relength(p, &id, off)?;
    }
    Ok(())
}

pub fn extend_to_media_end(
    p: &mut Project,
    ids: &[String],
    ripple: Option<bool>,
    across: bool,
) -> Result<()> {
    for id in &linked::leads(p, ids) {
        let c = p
            .clip(id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        if !c.is_generator() && !c.is_frozen() && p.source_range(c).is_none() {
            return Err(Error::not_found(format!("no media {}", c.media)));
        }
    }
    let groups = grouped_by_end(p, ids)?;
    let ripple_across = across && ripple == Some(true);
    for group in groups {
        let mut trims = Vec::new();
        for id in group {
            let Some(c) = p.clip(&id) else {
                continue;
            };
            if c.is_generator() || c.is_frozen() {
                continue;
            }
            let have = p
                .source_range(c)
                .ok_or_else(|| Error::not_found(format!("no media {}", c.media)))?;
            let room = c.room(true, have);
            if room != 0 {
                trims.push((id, room));
            }
        }
        if ripple_across {
            ripple_tail_group_across(p, &trims)?;
        } else {
            for (id, room) in trims {
                trim(p, &id, Edge::Tail, room, ripple)?;
            }
        }
    }
    Ok(())
}

pub fn set_marks(
    p: &mut Project,
    part: Option<MarkPart>,
    mark_in: Option<Option<i64>>,
    mark_out: Option<Option<i64>>,
) -> Result<()> {
    let marks = p.marks.with(part, mark_in, mark_out);
    for pair in [marks.video(), marks.audio()] {
        ordered(pair)?;
        if pair.mark_in.is_some_and(|i| i < 0) || pair.mark_out.is_some_and(|o| o < 1) {
            return Err(Error::invalid("marks must be on the timeline"));
        }
    }
    p.marks = marks;
    if p.compound_path.is_empty()
        && let Some(t) = p.timeline_mut()
        && t.render == crate::model::RenderRange::Filtered
    {
        t.render = crate::model::RenderRange::InOut;
    }
    Ok(())
}

pub const CLIP_COLORS: &[(&str, [u8; 3])] = &[
    ("orange", [235, 110, 30]),
    ("apricot", [250, 165, 60]),
    ("yellow", [225, 190, 40]),
    ("lime", [160, 200, 30]),
    ("olive", [100, 150, 40]),
    ("green", [70, 145, 100]),
    ("teal", [0, 150, 150]),
    ("navy", [25, 75, 130]),
    ("blue", [70, 115, 225]),
    ("purple", [150, 110, 220]),
    ("violet", [205, 90, 145]),
    ("pink", [235, 140, 180]),
    ("tan", [185, 175, 150]),
    ("beige", [200, 160, 120]),
    ("brown", [150, 100, 20]),
    ("chocolate", [130, 85, 60]),
];

pub fn track_colors() -> &'static [(&'static str, [u8; 3])] {
    &CLIP_COLORS[..14]
}

pub fn track_color(t: TrackView<'_>) -> &str {
    t.head.color.as_deref().unwrap_or(usual_track_color(t.kind))
}

pub fn usual_track_color(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Video => "blue",
        TrackKind::Audio => "green",
    }
}

pub const USUAL_BUS_COLOR: &str = "orange";

pub fn bus_color(b: &crate::model::Bus) -> &str {
    b.color.as_deref().unwrap_or(USUAL_BUS_COLOR)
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

fn check_clip_color(color: &str) -> Result<()> {
    if CLIP_COLORS.iter().any(|(c, _)| *c == color) {
        return Ok(());
    }
    let names: Vec<&str> = CLIP_COLORS.iter().map(|(c, _)| *c).collect();
    Err(Error::invalid(format!(
        "\"{color}\" isn't a clip color. Use one of these: {}",
        names.join(", ")
    )))
}

pub fn leave_out(
    p: &mut Project,
    media: &str,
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
            .flat_map(|&(a, b)| crate::model::uncovered(a, b, spans))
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

pub fn set_media_color_space(p: &mut Project, ids: &[String], space: ColorSpace) -> Result<()> {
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

pub fn set_media_input_lut(p: &mut Project, ids: &[String], lut: Option<PathBuf>) -> Result<()> {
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

pub fn set_media_alpha_mode(p: &mut Project, ids: &[String], mode: AlphaMode) -> Result<()> {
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpscaleSet {
    pub on: Option<bool>,
    pub sharpness: Option<Sharpness>,
    pub upscaler: Option<MediaUpscaler>,
}

impl UpscaleSet {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

pub fn ai_retimes(p: &Project, ids: &[String]) -> Vec<crate::model::Retime> {
    let mut out = Vec::new();
    for c in ids.iter().filter_map(|id| p.clip(id)).filter(|c| c.video) {
        let Some(m) = p.media(&c.media) else {
            continue;
        };
        for (a, _) in c.runs(c.start, c.end()) {
            let r = crate::render::retime_of(c, a, m, &p.flat_settings());
            if r.ai() && !out.contains(&r) {
                out.push(r);
            }
        }
    }
    out
}

pub fn smooth_retimes(p: &Project) -> Vec<crate::model::Retime> {
    let mut out = Vec::new();
    for t in p.tracks.iter().flat_map(|t| &t.head.transitions) {
        if let Some(crate::model::PictureTransition::SmoothCut { process, .. }) =
            crate::otio::transitions::kind_of(t)
        {
            let r = process.retime();
            if r.ai() && !out.contains(&r) {
                out.push(r);
            }
        }
    }
    out
}

pub fn ai_upscalers(p: &Project, ids: &[String], set: &UpscaleSet) -> Vec<Upscaler> {
    let mut out = Vec::new();
    for m in ids.iter().filter_map(|id| p.media(id)) {
        let mut s = m.upscale;
        s.on = set.on.unwrap_or(s.on);
        s.upscaler = set.upscaler.unwrap_or(s.upscaler);
        let s = crate::render::upscale_of(s, &p.settings);
        if s.ai() && !out.contains(&s.upscaler) {
            out.push(s.upscaler);
        }
    }
    out
}

pub fn set_media_upscale(p: &mut Project, ids: &[String], set: UpscaleSet) -> Result<()> {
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

pub fn set_media_color(p: &mut Project, ids: &[String], color: Option<String>) -> Result<()> {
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

pub const MARKER_COLORS: &[&str] = &[
    "blue", "cyan", "green", "yellow", "red", "pink", "purple", "fuchsia", "rose", "lavender",
    "sky", "mint", "lemon", "sand", "cocoa", "cream",
];

pub fn check_marker_color(color: &str) -> Result<()> {
    check_color(color)
}

fn check_color(color: &str) -> Result<()> {
    if MARKER_COLORS.contains(&color) {
        Ok(())
    } else {
        Err(Error::invalid(format!(
            "unknown marker color {color:?}; use one of {}",
            MARKER_COLORS.join(", ")
        )))
    }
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

fn flagged<'a>(p: &'a mut Project, id: &str) -> Result<&'a mut Media> {
    (p.media.iter_mut())
        .find(|m| m.id == id && !m.removed)
        .ok_or_else(|| Error::not_found(format!("no media {id}")))
}

pub fn add_flag(p: &mut Project, ids: &[String], color: &str) -> Result<()> {
    check_flag(color)?;
    for id in ids {
        let m = flagged(p, id)?;
        if !m.flags.iter().any(|f| f == color) {
            m.flags.push(color.to_string());
            m.flags
                .sort_by_key(|f| MARKER_COLORS.iter().position(|c| c == f));
        }
    }
    Ok(())
}

pub fn clear_flags(p: &mut Project, ids: &[String], color: Option<&str>) -> Result<()> {
    if let Some(c) = color {
        check_flag(c)?;
    }
    for id in ids {
        flagged(p, id)?
            .flags
            .retain(|f| color.is_some_and(|c| c != f));
    }
    Ok(())
}

fn check_duration(frames: i64) -> Result<()> {
    if frames < 1 {
        return Err(Error::invalid("a marker lasts at least one frame"));
    }
    Ok(())
}

pub fn clean_keywords(raw: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in raw {
        for part in item.split(',') {
            let trimmed = part.trim();
            if !trimmed.is_empty() && !out.iter().any(|x| x == trimmed) {
                out.push(trimmed.to_string());
            }
        }
    }
    out
}

pub fn add_marker(
    p: &mut Project,
    at: i64,
    duration: i64,
    name: String,
    color: Option<String>,
    note: String,
    keywords: Vec<String>,
) -> Result<String> {
    let k = NewMarker {
        kept: None,
        at,
        duration,
        name,
        color,
        note,
        keywords,
    };
    Ok(add_markers(p, vec![k])?.remove(0))
}

pub struct NewMarker {
    pub kept: Option<String>,
    pub at: i64,
    pub duration: i64,
    pub name: String,
    pub color: Option<String>,
    pub note: String,
    pub keywords: Vec<String>,
}

fn new_marker(p: &mut Project, k: NewMarker, taken: &HashSet<String>) -> Result<Marker> {
    if k.at < 0 {
        return Err(Error::invalid("marker before 0"));
    }
    check_duration(k.duration)?;
    if let Some(c) = &k.color {
        check_color(c)?;
    }
    let id = match k.kept.filter(|id| !taken.contains(id)) {
        Some(id) => id,
        None => p.alloc_marker_id(),
    };
    Ok(Marker {
        id,
        at: k.at,
        duration: k.duration,
        name: k.name,
        color: k.color.unwrap_or_else(|| "blue".into()),
        note: k.note,
        keywords: clean_keywords(k.keywords),
    })
}

pub fn build_markers(p: &mut Project, markers: Vec<NewMarker>) -> Result<Vec<Marker>> {
    let mut taken: HashSet<String> = p
        .markers
        .iter()
        .chain(p.media.iter().flat_map(|m| &m.markers))
        .chain(
            p.tracks
                .iter()
                .flat_map(|t| t.every_clip())
                .flat_map(|c| &c.markers),
        )
        .map(|m| m.id.clone())
        .collect();
    let mut out = Vec::with_capacity(markers.len());
    for k in markers {
        let marker = new_marker(p, k, &taken)?;
        taken.insert(marker.id.clone());
        out.push(marker);
    }
    out.sort_by_key(|k| k.at);
    Ok(out)
}

pub fn add_markers(p: &mut Project, markers: Vec<NewMarker>) -> Result<Vec<String>> {
    let built = build_markers(p, markers)?;
    let ids: Vec<String> = built.iter().map(|m| m.id.clone()).collect();
    p.markers.extend(built);
    p.markers.sort_by_key(|k| k.at);
    Ok(ids)
}

pub fn add_source_marker(p: &mut Project, media: &str, k: NewMarker) -> Result<String> {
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
    let id = marker.id.clone();
    let m = p
        .media
        .get_mut(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
    m.markers.push(marker);
    m.markers.sort_by_key(|k| k.at);
    Ok(id)
}

pub fn add_clip_marker(p: &mut Project, clip_id: &str, mut k: NewMarker) -> Result<String> {
    let found = p.tracks.find(clip_id);
    let at = found.ok_or_else(|| Error::not_found(format!("no clip {clip_id}")))?;
    let c = p.tracks.clip(clip_id).expect("found above");
    if k.at < c.start || k.at >= c.end() {
        return Err(Error::invalid(format!(
            "marker at frame {} is outside clip {clip_id} ({}..{})",
            k.at,
            c.start,
            c.end()
        )));
    }
    k.at = c.source_at(k.at);
    let marker = new_marker(p, k, &HashSet::new())?;
    let id = marker.id.clone();
    let mut c = p.tracks.edit(at);
    c.markers.push(marker);
    c.markers.sort_by_key(|k| k.at);
    Ok(id)
}

fn markers_with<'a>(p: &'a mut Project, id: &str) -> Result<&'a mut Vec<Marker>> {
    if p.markers.iter().any(|k| k.id == id) {
        return Ok(&mut p.markers);
    }
    if let Some(m) = p
        .media
        .iter_mut()
        .find(|m| m.markers.iter().any(|k| k.id == id))
    {
        return Ok(&mut m.markers);
    }
    let found = p.tracks.markers_with(id);
    found.ok_or_else(|| Error::not_found(format!("no marker {id}")))
}

pub fn move_marker(p: &mut Project, id: &str, to: i64) -> Result<()> {
    if to < 0 {
        return Err(Error::invalid("marker before 0"));
    }
    let list = markers_with(p, id)?;
    if let Some(k) = list.iter_mut().find(|k| k.id == id) {
        k.at = to;
    }
    list.sort_by_key(|k| k.at);
    Ok(())
}

pub fn set_marker(
    p: &mut Project,
    id: &str,
    name: Option<String>,
    color: Option<String>,
    note: Option<String>,
    keywords: Option<Vec<String>>,
    duration: Option<i64>,
) -> Result<()> {
    if let Some(c) = &color {
        check_color(c)?;
    }
    if let Some(d) = duration {
        check_duration(d)?;
    }
    let k = markers_with(p, id)?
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

pub fn remove_marker(p: &mut Project, id: &str) -> Result<()> {
    markers_with(p, id)?.retain(|k| k.id != id);
    Ok(())
}

pub fn create_subclip(
    p: &mut Project,
    media: &str,
    (a, b): (i64, i64),
    name: &str,
    bin: Option<&str>,
) -> Result<String> {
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
    let mut sub = Media {
        id: String::new(),
        name: name.to_string(),
        bin: bin.map_or_else(|| m.bin.clone(), str::to_string),
        marks: Default::default(),
        left_out: Vec::new(),
        markers: Vec::new(),
        subclip: Some(Subclip {
            start,
            end: start + b - a,
            rate: m.rate(p.settings.fps),
        }),
        ..m.clone()
    };
    sub.id = p.alloc_media_id();
    let id = sub.id.clone();
    p.media.push(sub);
    p.speakers.share(media, &id);
    Ok(id)
}

pub fn is_date(text: &str) -> bool {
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

fn clip_outside(tracks: &Tracks, media: &str, part: (f64, f64)) -> Option<String> {
    for c in tracks.iter().flat_map(|t| t.clips) {
        if c.media == media {
            let (lo, hi) = c.shown();
            let (lo, hi) = (lo as f64 + c.phase, hi as f64 + c.phase);
            if lo < part.0 || hi > part.1 {
                return Some(c.id.clone());
            }
        }
    }
    None
}

fn shift_source(c: &mut Clip, (per, file_by): (crate::time::Rational, i64)) {
    let den = per.den();
    let at = c.source_in * den + (c.phase * den as f64).round() as i64 + file_by * per.num();
    let first = at.div_euclid(den);
    let by = first - c.source_in;
    c.source_in = first;
    c.phase = at.rem_euclid(den) as f64 / den as f64;
    motion::shift(c, file_by);
    if let Some(k) = c.picture.as_mut().and_then(|x| x.composition.as_mut()) {
        k.start += file_by;
    }
    let steady = c.picture.as_mut().and_then(|x| x.stabilization.as_mut());
    if let Some(m) = steady.and_then(|s| s.made.as_mut()) {
        m.first += file_by;
    }
    if c.speed.is_some() {
        return;
    }
    keys_by(c, by);
}

fn keys_by(c: &mut Clip, by: i64) {
    let shared = c.shares_grade();
    if let Some(picture) = c.picture.as_mut() {
        picture.keeping_grade(shared, |pic| pic.retarget(|f| f + by));
    }
    for g in c.kept_grades_mut() {
        g.map_key_frames(|f| f + by);
    }
    if let Some(e) = c.effects.as_mut() {
        e.from += by;
    }
    if let Some(a) = c.audio.as_mut() {
        for k in &mut a.gain_keys {
            k.frame += by;
        }
        for k in &mut a.pan_keys {
            k.frame += by;
        }
        if let Some(e) = a.effects.as_mut() {
            e.from += by;
        }
    }
}

fn shift_clips(tracks: &mut Tracks, media: &str, by: (crate::time::Rational, i64)) {
    tracks.each_clip(
        |c| c.media == media,
        |c| {
            if c.media == media {
                shift_source(c, by);
            }
        },
    );
}

pub fn set_subclip_limits(p: &mut Project, media: &str, (a, b): (i64, i64)) -> Result<()> {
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
    let fps_of = |t: &crate::model::Timeline| t.own.map_or(project, |o| o.fps);
    let part = |fps: crate::time::Rational| {
        let per = fps.over(rate);
        let slack = crate::render::grid_slack(per);
        let exact = by as f64 * per.as_f64();
        (-exact - slack, (len - by) as f64 * per.as_f64() + slack)
    };
    let outside = clip_outside(&p.tracks, media, part(p.fps()))
        .or_else(|| {
            (p.timelines.iter()).find_map(|t| clip_outside(&t.tracks, media, part(fps_of(t))))
        })
        .or_else(|| {
            p.compounds
                .iter()
                .find_map(|k| clip_outside(&k.tracks, media, part(k.fps)))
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
        let id = g.id.clone();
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
    let open = p.fps().over(rate);
    shift_clips(&mut p.tracks, media, (open, by));
    for t in &mut p.timelines {
        let per = t.own.map_or(project, |o| o.fps).over(rate);
        shift_clips(&mut t.tracks, media, (per, by));
    }
    for k in &mut p.compounds {
        let per = k.fps.over(rate);
        shift_clips(&mut k.tracks, media, (per, by));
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
    let moved = (by * open.num()).div_euclid(open.den());
    for g in m
        .remote_versions
        .iter_mut()
        .filter_map(|v| v.grade.as_mut())
    {
        g.map_key_frames(|f| f + moved);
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

pub fn use_full_extents(p: &mut Project, media: &str) -> Result<()> {
    let m = p
        .pooled(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
    let frames = p.whole_clip_frames(m);
    set_subclip_limits(p, media, (0, frames))
}

pub fn set_media_marks(
    p: &mut Project,
    media: &str,
    part: Option<MarkPart>,
    mark_in: Option<Option<i64>>,
    mark_out: Option<Option<i64>>,
) -> Result<()> {
    let m = p
        .pooled(media)
        .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
    let marks = merged_marks(&m.marks, part, mark_in, mark_out, p.clip_limit(m), media)?;
    let m = p.media.get_mut(media).expect("found");
    m.marks = marks;
    Ok(())
}

pub(crate) fn merged_marks(
    held: &crate::model::Marks,
    part: Option<MarkPart>,
    mark_in: Option<Option<i64>>,
    mark_out: Option<Option<i64>>,
    frames: i64,
    what: &str,
) -> Result<crate::model::Marks> {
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

fn ordered(pair: crate::model::MarkPair) -> Result<()> {
    match (pair.mark_in, pair.mark_out) {
        (Some(i), Some(o)) if i >= o => {
            Err(Error::invalid(format!("In ({i}) must be before Out ({o})")))
        }
        _ => Ok(()),
    }
}

fn mirrored_piece(
    entries: &[crate::render::TapeEntry],
    marks: &crate::model::TapeMarks,
) -> Option<crate::render::SpanPiece> {
    let (a, b) = crate::render::active_span(entries, marks.mark_in, marks.mark_out)?;
    let mut pieces = crate::render::span_pieces(entries, a, b);
    (pieces.len() == 1).then(|| pieces.remove(0))
}

fn clip_span(p: &Project, piece: &crate::render::SpanPiece) -> (i64, i64) {
    match p.media(&piece.media) {
        Some(m) => p.clip_span(m, piece.range),
        None => piece.range,
    }
}

fn clear_owned_mirror(
    p: &mut Project,
    marks: &crate::model::TapeMarks,
    entries: &[crate::render::TapeEntry],
) {
    let Some(piece) = mirrored_piece(entries, marks) else {
        return;
    };
    let (a, b) = clip_span(p, &piece);
    let Some(m) = p.media.iter_mut().find(|m| m.id == piece.media) else {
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
    marks: &crate::model::TapeMarks,
    entries: &[crate::render::TapeEntry],
) -> Result<()> {
    let Some(piece) = mirrored_piece(entries, marks) else {
        return Ok(());
    };
    let (a, b) = clip_span(p, &piece);
    set_media_marks(
        p,
        &piece.media,
        None,
        marks.mark_in.map(|_| Some(a)),
        marks.mark_out.map(|_| Some(b)),
    )
}

pub fn set_tape_marks(
    p: &mut Project,
    new_in: Option<i64>,
    new_out: Option<i64>,
    order: &[String],
    entries: &[crate::render::TapeEntry],
) -> Result<()> {
    let tape_end = entries.last().map(|e| e.start + e.frames).unwrap_or(0);
    if tape_end <= 0 {
        return Err(Error::invalid("no media to mark"));
    }
    let same_order = p.tape_marks.order == order;
    let mut marks = if same_order {
        p.tape_marks.clone()
    } else {
        crate::model::TapeMarks::default()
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
        if let Ok((_, old_entries)) = crate::render::tape(p, &old.order) {
            clear_owned_mirror(p, &old, &old_entries);
        }
    }
    write_mirror(p, &marks, entries)?;
    p.tape_marks = marks;
    Ok(())
}

pub fn clear_tape_marks(p: &mut Project, media: Option<&str>) -> Result<()> {
    let previous = std::mem::take(&mut p.tape_marks);
    let crossed = if previous.order.is_empty() {
        false
    } else if let Ok((_, entries)) = crate::render::tape(p, &previous.order) {
        let crossed =
            crate::render::crossing_span(&entries, previous.mark_in, previous.mark_out).is_some();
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

pub fn copy_clips(p: &Project, ids: &[String]) -> Result<Vec<TrackClip>> {
    if ids.is_empty() {
        return Err(Error::usage("no clips to copy"));
    }
    let mut clips = linked::with_ties(p, ids)
        .iter()
        .map(|id| {
            p.find_clip(id)
                .map(|(ti, ci)| TrackClip {
                    track: p.tracks.at(ti).id.clone(),
                    clip: p.tracks.at(ti).clips[ci].clone(),
                    automation: automation::of_clip(p.tracks.at(ti), &p.tracks.at(ti).clips[ci]),
                })
                .ok_or_else(|| Error::not_found(format!("no clip {id}")))
        })
        .collect::<Result<Vec<_>>>()?;
    clips.sort_by_key(|c| c.clip.start);
    clips.dedup_by(|a, b| a.clip.id == b.clip.id);
    Ok(clips)
}

pub fn copy_range(p: &Project, a: i64, b: i64) -> Result<Vec<TrackClip>> {
    copy_range_on(p, a, b, false)
}

pub fn copy_range_on(p: &Project, a: i64, b: i64, auto_select: bool) -> Result<Vec<TrackClip>> {
    if a >= b {
        return Err(Error::usage(format!("empty range {a}..{b}")));
    }
    let mut q = p.clone();
    let mut out = Vec::new();
    for ti in 0..q.tracks.len() {
        if q.tracks.at(ti).locked || (auto_select && !q.tracks.at(ti).auto_select) {
            continue;
        }
        split_at(&mut q, ti, a);
        split_at(&mut q, ti, b);
        let t = &q.tracks.at(ti);
        out.extend(
            t.clips
                .iter()
                .filter(|c| a <= c.start && c.end() <= b)
                .map(|c| TrackClip {
                    track: t.id.clone(),
                    clip: c.clone(),
                    automation: automation::of_clip(*t, c),
                }),
        );
    }
    if out.is_empty() {
        return Err(Error::invalid(format!("no clips in {a}..{b}")));
    }
    out.sort_by_key(|c| c.clip.start);
    Ok(out)
}

pub fn copy_ranges_on(
    p: &Project,
    ranges: &[crate::request::FrameRange],
    auto_select: bool,
) -> Result<Vec<TrackClip>> {
    let merged = crate::request::FrameRange::coalesce(ranges.to_vec());
    if merged.is_empty() {
        return Err(Error::usage("give at least one non-empty range"));
    }
    let mut q = p.clone();
    let mut out = Vec::new();
    for ti in 0..q.tracks.len() {
        if q.tracks.at(ti).locked || (auto_select && !q.tracks.at(ti).auto_select) {
            continue;
        }
        for r in &merged {
            split_at(&mut q, ti, r.start);
            split_at(&mut q, ti, r.end);
        }
        let t = &q.tracks.at(ti);
        out.extend(
            t.clips
                .iter()
                .filter(|c| {
                    merged
                        .iter()
                        .any(|r| r.start <= c.start && c.end() <= r.end)
                })
                .map(|c| TrackClip {
                    track: t.id.clone(),
                    clip: c.clone(),
                    automation: automation::of_clip(*t, c),
                }),
        );
    }
    if out.is_empty() {
        return Err(Error::invalid("no clips in those ranges"));
    }
    out.sort_by_key(|c| c.clip.start);
    Ok(out)
}

pub fn cut_to(clips: &[TrackClip], len: i64) -> Vec<TrackClip> {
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

fn paste_room(p: &Project, clips: &[TrackClip], at: i64) -> Result<i64> {
    compound::check_no_cycle(p, clips)?;
    let first = clips.iter().map(|c| c.clip.start).min();
    let end = clips.iter().map(|c| c.clip.end()).max();
    let (Some(first), Some(end)) = (first, end) else {
        return Err(Error::usage("nothing to paste"));
    };
    if at < 0 {
        return Err(Error::invalid("paste position before 0"));
    }
    unlocked(p, main_index(p))?;
    Ok(end - first)
}

pub fn paste_open_all(p: &mut Project, clips: &[TrackClip], at: i64) -> Result<Vec<String>> {
    let len = paste_room(p, clips, at)?;
    open_all(p, at, len, |_| true);
    paste(p, clips, at)
}

pub fn auto_select_tracks(p: &Project, clips: &mut [TrackClip]) {
    for kind in [TrackKind::Video, TrackKind::Audio] {
        let all = p.tracks_of(kind);
        if all.iter().all(|&ti| p.tracks.at(ti).auto_select) {
            continue;
        }
        let mark = tracks::prefix(kind);
        let number = |id: &str| id.strip_prefix(mark).and_then(|n| n.parse::<usize>().ok());
        let Some(low) = clips.iter().filter_map(|c| number(&c.track)).min() else {
            continue;
        };
        let base = (all.iter().map(|&ti| p.tracks.at(ti)))
            .filter(|t| t.auto_select)
            .map(|t| t.number())
            .min()
            .unwrap_or(all.len() + 1);
        for c in clips.iter_mut() {
            if let Some(n) = number(&c.track) {
                c.track = format!("{mark}{}", base + n - low);
            }
        }
    }
}

pub fn paste_across(p: &mut Project, clips: &[TrackClip], at: i64) -> Result<Vec<String>> {
    compound::check_no_cycle(p, clips)?;
    let first = clips.iter().map(|c| c.clip.start).min();
    let end = clips.iter().map(|c| c.clip.end()).max();
    let (Some(first), Some(end)) = (first, end) else {
        return Err(Error::usage("nothing to paste"));
    };
    if at < 0 {
        return Err(Error::invalid("paste position before 0"));
    }
    let takes: Vec<&str> = clips.iter().map(|c| c.track.as_str()).collect();
    open_all(p, at, end - first, |t| {
        takes.contains(&t.id.as_str()) || t.sync_lock || t.auto_select
    });
    paste(p, clips, at)
}

pub fn paste_insert(p: &mut Project, clips: &[TrackClip], at: i64) -> Result<Vec<String>> {
    paste_room(p, clips, at)?;
    let first = clips.iter().map(|c| c.clip.start).min().unwrap_or_default();
    let on_main = clips.iter().filter(|c| c.track == MAIN);
    let (Some(start), Some(end)) = (
        on_main.clone().map(|c| c.clip.start).min(),
        on_main.map(|c| c.clip.end()).max(),
    ) else {
        return paste(p, clips, at);
    };
    let main = main_index(p);
    let main_end = p.tracks.at(main).end();
    if at >= main_end {
        return paste(p, clips, (main_end - (start - first)).max(0));
    }
    let len = end - first;
    linked::split_main(p, at, &[]);
    let before = Before::of(p);
    split_at(p, main, at);
    shift_from(p, main, at, len);
    follow::follow(p, &before, &Edit::default());
    paste(p, clips, at)
}

pub fn paste(p: &mut Project, clips: &[TrackClip], at: i64) -> Result<Vec<String>> {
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
    let mut links = linked::Relink::new(p);
    for TrackClip { track, clip: c, .. } in clips {
        let has_video = if c.is_block() {
            let (lo, hi) = c.shown();
            let outside = c.compound.as_deref().is_some_and(|cid| {
                p.compound(cid)
                    .is_none_or(|k| lo < 0 || hi > p.compound_frames(k))
            });
            if c.duration <= 0 || !c.media.is_empty() || c.audio.is_some() || outside {
                return Err(Error::invalid(format!(
                    "pasted clip {} is a block with media, audio or frames it hasn't",
                    c.id
                )));
            }
            c.video
        } else {
            let media = p
                .media(&c.media)
                .ok_or_else(|| Error::not_found(format!("no media {} in this project", c.media)))?;
            let have = p.media_range(media, &c);
            let (lo, hi) = c.shown();
            if c.duration <= 0 || lo < have.start || hi > have.end {
                return Err(Error::invalid(format!(
                    "pasted clip {} is outside {} ({}..{} frames)",
                    c.id, c.media, have.start, have.end
                )));
            }
            if c.audio.as_ref().is_some_and(|a| {
                a.stream as usize >= media.info.audio.len()
                    || a.channels
                        .iter()
                        .any(|&ch| ch >= u32::from(media.info.stream_channels(a.stream)))
                    || !crate::validate::GAIN.contains(&a.gain_db)
                    || crate::keyframes::problem(&a.gain_keys).is_some()
                    || !crate::validate::PAN.contains(&a.pan)
                    || crate::keyframes::pan_problem(&a.pan_keys).is_some()
            }) {
                return Err(Error::invalid(format!(
                    "pasted clip {} has invalid audio settings",
                    c.id
                )));
            }
            media.info.video.is_some()
        };
        let ti = ensure_track(p, &track)?;
        unlocked(p, ti)?;
        let start = at + (c.start - first);
        let mut clip = c;
        clip.id = p.alloc_clip_id();
        for k in &mut clip.markers {
            k.id = p.alloc_marker_id();
        }
        clip.start = start;
        clip.rendered = false;
        links.clip(&mut clip);
        if (clip.color_group.as_deref()).is_some_and(|g| p.color_group(g).is_none()) {
            clip.color_group = None;
        }
        let on_video = p.tracks.at(ti).kind == TrackKind::Video;
        let sound_block = clip.is_sound_block();
        clip.video = clip.video && has_video && on_video;
        if !clip.video {
            clip.picture = None;
        }
        if on_video {
            clip.audio = None;
        }
        if let Some(why) = motion::violation(&clip) {
            return Err(Error::invalid(format!(
                "pasted clip has an invalid motion path: {why}"
            )));
        }
        if (!clip.video && clip.audio.is_none() && !sound_block) || (sound_block && on_video) {
            return Err(Error::invalid(format!(
                "pasted clip has nothing for track {}",
                p.tracks.at(ti).id
            )));
        }
        clear_range(p, ti, start, start + clip.duration);
        ids.push(clip.id.clone());
        place(p, ti, clip);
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

pub(crate) fn within(path: &str, bin: &str) -> bool {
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

pub fn remove_bin(p: &mut Project, path: &str) -> Result<()> {
    if !has_bin(p, path) || path.is_empty() {
        return Err(Error::not_found(format!("no bin {path:?}")));
    }
    if p.compound_path.first().is_some_and(|c| {
        matches!(&c.target, crate::model::CompoundTarget::Pooled { compound }
            if p.compounds.iter().any(|k| &k.id == compound && within(&k.bin, path)))
    }) {
        compound::close_all(p)?;
    }
    let timelines: Vec<String> = (p.timelines.iter())
        .filter(|t| within(&t.bin, path))
        .map(|t| t.id.clone())
        .collect();
    timelines::delete(p, &timelines)?;
    p.bins.retain(|b| !within(b, path));
    p.groups.retain(|g| !within(&g.bin, path));
    for k in &mut p.compounds {
        if !k.removed && within(&k.bin, path) {
            k.removed = true;
            k.bin.clear();
        }
    }
    for t in p.timelines.iter_mut() {
        if matches!(&t.clip_filter, crate::model::ClipFilter::Bin { bin } if within(bin, path)) {
            t.clip_filter = crate::model::ClipFilter::All;
            if t.render == crate::model::RenderRange::Filtered {
                t.render = crate::model::RenderRange::InOut;
            }
        }
    }
    Ok(())
}

pub fn rename_bin(p: &mut Project, path: &str, to: &str) -> Result<()> {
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
        if let crate::model::ClipFilter::Bin { bin } = &mut t.clip_filter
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

pub fn move_media(p: &mut Project, ids: &[String], bin: &str) -> Result<()> {
    if !has_bin(p, bin) {
        return Err(Error::not_found(format!(
            "no bin {bin:?}; add it with bins.add"
        )));
    }
    for id in ids {
        if let Some(m) = p.media.iter_mut().find(|m| &m.id == id && !m.removed) {
            match m.matte.as_ref().and_then(|x| x.of.as_ref()) {
                Some(of) if ids.contains(of) => {}
                Some(of) => {
                    return Err(Error::invalid(format!(
                        "{id} is a clip matte of {of}: it moves with {of}"
                    )));
                }
                None => m.bin = bin.to_string(),
            }
        } else if let Some(t) = p.timelines.iter_mut().find(|t| &t.id == id) {
            t.bin = bin.to_string();
        } else {
            return Err(Error::not_found(format!("no media or timeline {id}")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::test_support::Fixture;

    #[test]
    fn delete_ranges_tracks_coalesces_and_ripples_right_to_left() {
        let mut f = Fixture::new(&[(10.0, false)]);
        f.append("m1", 0, 200);
        f.ok(json!({
            "method": "edit.delete_ranges",
            "params": {"ranges": ["120f..150f", "20f..40f", "30f..50f"], "across": true}
        }));
        let clips: Vec<(i64, i64, i64)> =
            f.v1().into_iter().map(|(_, s, d, si)| (s, d, si)).collect();
        assert_eq!(clips, vec![(0, 20, 0), (20, 70, 50), (90, 50, 150)]);
        f.ok(json!({"method": "history.undo"}));
        let restored: Vec<(i64, i64, i64)> =
            f.v1().into_iter().map(|(_, s, d, si)| (s, d, si)).collect();
        assert_eq!(restored, vec![(0, 200, 0)]);
    }

    #[test]
    fn copy_ranges_on_slices_clips_across_disjoint_ranges() {
        let mut f = Fixture::new(&[(10.0, false)]);
        f.append("m1", 0, 200);
        let res = f.ok(json!({
            "method": "edit.copy_ranges",
            "params": {"ranges": ["20f..50f", "120f..150f"]}
        }));
        let got: Vec<(i64, i64, i64)> = res.result["clips"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["start"].as_i64().unwrap(),
                    c["duration"].as_i64().unwrap(),
                    c["source_in"].as_i64().unwrap(),
                )
            })
            .collect();
        assert_eq!(got, vec![(20, 30, 20), (120, 30, 120)]);
        f.err(json!({
            "method": "edit.copy_ranges",
            "params": {"ranges": ["220f..250f"]}
        }));
    }

    #[test]
    fn edit_cut_ranges_copies_deletes_and_undoes_in_one_step() {
        let mut f = Fixture::new(&[(10.0, false)]);
        f.append("m1", 0, 200);
        let res = f.ok(json!({
            "method": "edit.cut",
            "params": {"ranges": ["20f..50f", "120f..150f"], "across": true}
        }));
        assert_eq!(res.result["clips"].as_array().unwrap().len(), 2);
        let clips: Vec<(i64, i64, i64)> =
            f.v1().into_iter().map(|(_, s, d, si)| (s, d, si)).collect();
        assert_eq!(clips, vec![(0, 20, 0), (20, 70, 50), (90, 50, 150)]);
        f.ok(json!({"method": "history.undo"}));
        let restored: Vec<(i64, i64, i64)> =
            f.v1().into_iter().map(|(_, s, d, si)| (s, d, si)).collect();
        assert_eq!(restored, vec![(0, 200, 0)]);
    }
}
