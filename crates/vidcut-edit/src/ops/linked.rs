use std::collections::{HashMap, HashSet};
use vidcut_project::model::SheetId;

use super::{Source, clear_range, ensure_sound_number, place, split_at, tracks};
use vidcut_base::error::{Error, Result};
use vidcut_commands::MoveMode;
use vidcut_project::lookup::linked::{beside, fixes, offset, others};
use vidcut_project::lookup::{locate, main_index, unlocked};
use vidcut_project::model::{
    Clip, ClipAudio, ClipCache, ClipId, ClipRetime, Project, Timed, TrackFormat, TrackId,
    TrackKind, TrackView,
};

const MOST_LINK: u32 = 1 << 20;

pub(super) struct Taken {
    pub track: TrackId,
    pub clip: Timed,
    pub lead: ClipId,
    pub beside: [Option<ClipId>; 2],
}

pub struct Relink {
    next: u32,
    given: HashMap<i64, u32>,
    used: HashSet<u32>,
}

impl Relink {
    pub fn new(p: &Project, sheet_id: &SheetId) -> Self {
        Self {
            next: 1,
            given: HashMap::new(),
            used: p
                .tracks(sheet_id)
                .every_clip()
                .filter_map(|c| c.link)
                .collect(),
        }
    }

    pub fn of(&mut self, old: i64) -> u32 {
        if let Some(&l) = self.given.get(&old) {
            return l;
        }
        let l = match u32::try_from(old) {
            Ok(o) if (1..=MOST_LINK).contains(&o) && !self.used.contains(&o) => o,
            _ => {
                while self.used.contains(&self.next) {
                    self.next += 1;
                }
                self.next
            }
        };
        self.used.insert(l);
        self.given.insert(old, l);
        l
    }

    pub(crate) fn clip(&mut self, c: &mut Clip) {
        c.link = c.link.map(|l| self.of(i64::from(l)));
    }
}

pub(crate) fn link_blocks(p: &mut Project, sheet_id: &SheetId, ids: &[ClipId]) {
    let loose = |p: &Project, picture: bool| -> Vec<(usize, usize)> {
        ids.iter()
            .filter_map(|&id| p.find_clip(sheet_id, id))
            .filter(|&(ti, ci)| {
                let c = p.tracks(sheet_id).at(ti).clips.at(ci);
                c.link.is_none() && c.compound().is_some() && c.video == picture
            })
            .collect()
    };
    let place = |c: Timed<&Clip>| (c.start, c.duration, c.source_in);
    let mut sounds: HashMap<_, Vec<(usize, usize)>> = HashMap::new();
    for (si, sj) in loose(p, false) {
        let s = p.tracks(sheet_id).at(si).clips.at(sj);
        sounds.entry(place(s)).or_default().push((si, sj));
    }
    for (ti, ci) in loose(p, true) {
        let c = p.tracks(sheet_id).at(ti).clips.at(ci);
        let Some(near) = sounds.get_mut(&place(c)) else {
            continue;
        };
        let found = near.iter().position(|&(si, sj)| {
            let s = p.tracks(sheet_id).at(si).clips.at(sj);
            s.pace() == c.pace() && s.compound() == c.compound()
        });
        let Some((si, sj)) = found.map(|k| near.remove(k)) else {
            continue;
        };
        let link = p.free_link(sheet_id);
        p.tracks_mut(sheet_id).clip_mut(ti, ci).link = Some(link);
        p.tracks_mut(sheet_id).clip_mut(si, sj).link = Some(link);
    }
}

pub(super) fn tied_to(p: &Project, sheet_id: &SheetId, id: ClipId) -> Vec<(ClipId, ClipId)> {
    p.tied(sheet_id, id).into_iter().map(|x| (x, id)).collect()
}

fn linked_on<'a>(p: &'a Project, sheet_id: &SheetId, link: u32, ti: usize) -> Vec<Timed<&'a Clip>> {
    let mut there: Vec<Timed<&Clip>> = (p.tracks(sheet_id).linked(link))
        .filter(|(at, _)| at.layer == 0 && at.track == ti)
        .map(|(_, c)| c)
        .collect();
    there.sort_by_key(|c| c.start);
    there
}

fn home_of(p: &Project, sheet_id: &SheetId, link: u32, own: usize) -> usize {
    let pictures = || {
        (p.tracks(sheet_id).linked(link))
            .filter(|(at, _)| {
                at.layer == 0 && p.tracks(sheet_id).at(at.track).kind == TrackKind::Video
            })
            .map(|(at, _)| at.track)
    };
    let main = main_index(p, sheet_id);
    if pictures().any(|ti| ti == main) {
        return main;
    }
    match p.tracks(sheet_id).at(own).kind {
        TrackKind::Video => own,
        _ => pictures().min().unwrap_or(own),
    }
}

fn most_under<'a>(c: Timed<&Clip>, near: &[Timed<&'a Clip>]) -> Option<Timed<&'a Clip>> {
    let shared = |x: &Timed<&Clip>| c.end().min(x.end()) - c.start.max(x.start);
    near.iter().copied().max_by_key(shared)
}

pub(super) fn anchors(p: &Project, sheet_id: &SheetId, ids: &[ClipId]) -> Vec<ClipId> {
    let main = main_index(p, sheet_id);
    let mut homes: HashMap<u32, (usize, Vec<Timed<&Clip>>)> = HashMap::new();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for &id in ids {
        let mut anchor = id;
        if let (Some((ti, _)), Some(c)) = (p.find_clip(sheet_id, id), p.clip(sheet_id, id))
            && let Some(link) = c.link.filter(|_| ti != main)
        {
            let (home, there) = homes.entry(link).or_insert_with(|| {
                let home = home_of(p, sheet_id, link, ti);
                (home, linked_on(p, sheet_id, link, home))
            });
            if ti != *home {
                anchor = most_under(c, beside(c, there)).unwrap_or(there[0]).id;
            }
        }
        if seen.insert(anchor) {
            out.push(anchor);
        }
    }
    out
}

pub(super) fn tied_to_run(
    p: &Project,
    sheet_id: &SheetId,
    run: &[ClipId],
) -> Vec<(ClipId, ClipId)> {
    let link_of = |id: ClipId| p.clip(sheet_id, id).and_then(|c| c.link);
    let mut homes: HashMap<u32, Vec<usize>> = HashMap::new();
    for &id in run {
        if let (Some((ti, _)), Some(link)) = (p.find_clip(sheet_id, id), link_of(id)) {
            let tracks = homes.entry(link).or_default();
            if !tracks.contains(&ti) {
                tracks.push(ti);
            }
        }
    }
    let inside: HashSet<ClipId> = run.iter().copied().collect();
    let mut parts = Vec::new();
    for &id in run {
        let Some((link, tracks)) = link_of(id).and_then(|l| homes.remove_entry(&l)) else {
            continue;
        };
        let leads: Vec<Vec<Timed<&Clip>>> = tracks
            .iter()
            .map(|&ti| linked_on(p, sheet_id, link, ti))
            .collect();
        for x in p.tied(sheet_id, id) {
            let (Some((ti, _)), Some(c)) = (p.find_clip(sheet_id, x), p.clip(sheet_id, x)) else {
                continue;
            };
            if tracks.contains(&ti) {
                continue;
            }
            if let Some(lead) = lead_of(c, &leads).filter(|l| inside.contains(&l.id)) {
                parts.push((x, lead.id));
            }
        }
    }
    parts
}

pub(super) fn lead_of<'a>(
    c: Timed<&Clip>,
    leads: &[Vec<Timed<&'a Clip>>],
) -> Option<Timed<&'a Clip>> {
    if let [one] = leads
        && let [one] = one.as_slice()
    {
        return Some(*one);
    }
    let near: Vec<Timed<&Clip>> = (leads.iter()).flat_map(|t| beside(c, t)).copied().collect();
    let covers = |x: &&Timed<&Clip>| (c.start..c.end()).contains(&(x.start + x.duration / 2));
    match near.iter().filter(covers).count() {
        0 | 1 => most_under(c, &near),
        _ => None,
    }
}

pub(super) fn take(
    p: &mut Project,
    sheet_id: &SheetId,
    rest: &[(ClipId, ClipId)],
) -> Result<Vec<Taken>> {
    let mut taken = Vec::new();
    for &(id, lead) in rest.iter().rev() {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let clips = p.tracks(sheet_id).at(ti).clips;
        let beside = [ci.checked_sub(1), Some(ci + 1)];
        let beside = beside.map(|ci| Some(clips.get(ci?)?.id));
        taken.push(Taken {
            track: p.tracks(sheet_id).at(ti).id,
            clip: p.tracks_mut(sheet_id).clips_mut(ti).remove(ci),
            lead,
            beside,
        });
    }
    taken.reverse();
    Ok(taken)
}

pub(super) fn split_main(p: &mut Project, sheet_id: &SheetId, t: i64, moving: &[ClipId]) {
    let main = main_index(p, sheet_id);
    let Some(c) = (p.tracks(sheet_id).at(main).clips.under(t))
        .filter(|c| c.start < t && !moving.contains(&c.id))
    else {
        return;
    };
    let others = p.tied(sheet_id, c.id);
    if others.is_empty() {
        return;
    }
    for o in others {
        if let Some((ti, _)) = p.find_clip(sheet_id, o)
            && !p.tracks(sheet_id).at(ti).locked
        {
            split_at(p, sheet_id, ti, t);
        }
    }
    split_at(p, sheet_id, main, t);
}

pub(super) fn put(p: &mut Project, sheet_id: &SheetId, track: TrackId, c: Timed) {
    let Some(c) = c.from_zero() else {
        return;
    };
    let ti = p.tracks(sheet_id).index_of(track).expect("tracks stay");
    clear_range(p, sheet_id, ti, c.start, c.end());
    place(p, sheet_id, ti, c);
}

fn sound_of(c: Timed<&Clip>, audio: ClipAudio) -> Timed {
    let clip = Clip {
        video: false,
        audio: Some(audio),
        picture: None,
        effects: None,
        retime: ClipRetime::Project,
        render_cache: ClipCache::Auto,
        camera_raw: None,
        ..c.clip.clone()
    };
    Timed {
        start: c.start,
        clip,
    }
}

struct Part {
    row: usize,
    clip: Timed,
    format: TrackFormat,
}

fn sound_parts(p: &Project, c: Timed<&Clip>, src: &Source) -> (usize, Vec<Part>) {
    if src.video_only {
        return (0, Vec::new());
    }
    if c.compound().is_some() {
        let Some(k) = p.clip_played(&c) else {
            return (0, Vec::new());
        };
        if let Some(k) = k.compound().filter(|k| k.multicam) {
            let layout = crate::multicam::audio_layout(p, k);
            let lead = if c.video {
                0
            } else {
                src.lead_sound.min(layout.len().saturating_sub(1))
            };
            let parts = layout
                .into_iter()
                .enumerate()
                .filter(|&(row, _)| c.video || row != lead)
                .map(|(row, mt)| {
                    let mut clip = sound_of(c, ClipAudio::of(0));
                    if let Some(a) = clip.angle_mut() {
                        *a = mt.angle.or(c.angle());
                    }
                    clip.sound_channels = mt.channels;
                    Part {
                        row,
                        clip,
                        format: mt.format,
                    }
                })
                .collect();
            return (lead, parts);
        }
        let heard = c.video && k.has_sound();
        let parts = heard.then(|| Part {
            row: 0,
            clip: sound_of(c, ClipAudio::of(0)),
            format: TrackFormat::Stereo,
        });
        return (0, parts.into_iter().collect());
    }
    let Some(m) = p.clip_media(&c) else {
        return (0, Vec::new());
    };
    let own = c.audio.as_ref().map(|a| (a.stream, &a.channels));
    let all = m.info.sound_tracks();
    let lead = all
        .iter()
        .position(|t| Some((t.stream, &t.channels)) == own)
        .unwrap_or(0);
    let parts = all
        .iter()
        .enumerate()
        .filter(|(_, t)| Some((t.stream, &t.channels)) != own)
        .map(|(row, t)| Part {
            row,
            clip: sound_of(c, ClipAudio::of_track(t)),
            format: t.format,
        })
        .collect();
    (lead, parts)
}

fn rows(
    p: &Project,
    sheet_id: &SheetId,
    src: &Source,
    base: i64,
    lead: Option<usize>,
    parts: Vec<Part>,
) -> Result<Vec<(usize, Part)>> {
    let audio_len = p.tracks_of(sheet_id, TrackKind::Audio).len();
    let mut out: Vec<(usize, Part)> = Vec::new();
    for part in parts {
        let row = match src.sound_rows.get(&part.row) {
            Some(None) => continue,
            Some(Some(row)) => *row,
            None => match base + part.row as i64 {
                n if n >= 1 => n as usize,
                _ => {
                    return Err(Error::usage(format!(
                        "A{} of the source has no audio track: name one in source_tracks",
                        part.row + 1
                    )));
                }
            },
        };
        if lead == Some(row) {
            return Err(Error::usage(format!(
                "A{} of the source goes on A{row}, the track of the edit",
                part.row + 1
            )));
        }
        if let Some((_, twin)) = out.iter().find(|(r, _)| *r == row) {
            return Err(Error::usage(format!(
                "A{} and A{} of the source both go on A{row}",
                twin.row + 1,
                part.row + 1
            )));
        }
        if src.fixed_tracks && row > audio_len && row != 1 {
            continue;
        }
        out.push((row, part));
    }
    Ok(out)
}

fn fit_around(t: TrackView<'_>, s: &mut Timed) -> Result<()> {
    let (at, end) = (s.start, s.end());
    let from = t.clip_at(at).map_or(at, |i| t.clips.at(i).end());
    let next = t.clips.partition_point(|c| c.start < from);
    let to = t.clips.placed_at(next).map_or(end, |c| c.start).min(end);
    if to <= from || (from == at && to < end) {
        return Err(Error::invalid(format!(
            "{} has no room for the sound from frame {at} to {end}",
            t.place()
        )));
    }
    s.move_head(from - at);
    s.duration = to - s.start;
    Ok(())
}

pub fn with_sound(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: Vec<ClipId>,
    src: &Source,
) -> Result<Vec<ClipId>> {
    place_sounds(p, sheet_id, ids, src, false)
}

pub(crate) fn with_sound_around(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: Vec<ClipId>,
    src: &Source,
) -> Result<Vec<ClipId>> {
    place_sounds(p, sheet_id, ids, src, true)
}

fn place_sounds(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: Vec<ClipId>,
    src: &Source,
    around: bool,
) -> Result<Vec<ClipId>> {
    let mut out = ids.clone();
    for &id in &ids {
        let (mut ti, ci) = locate(p, sheet_id, id)?;
        let n = p.tracks(sheet_id).at(ti).number();
        if p.tracks(sheet_id).at(ti).kind == TrackKind::Video
            && !p.tracks(sheet_id).at(ti).clips[ci].video
        {
            let c = p.tracks_mut(sheet_id).clips_mut(ti).remove(ci);
            let format = super::sound_format(p, &c);
            ti = ensure_sound_number(p, sheet_id, n, format)?;
            unlocked(p, sheet_id, ti)?;
            clear_range(p, sheet_id, ti, c.start, c.end());
            place(p, sheet_id, ti, c);
        }
        let (ti, ci) = locate(p, sheet_id, id)?;
        let c = p.tracks(sheet_id).at(ti).clips.at(ci);
        let (lead, parts) = sound_parts(p, c, src);
        let base = match c.video {
            true => n as i64,
            false => p.tracks(sheet_id).at(ti).number() as i64 - lead as i64,
        };
        let own = (!c.video).then(|| p.tracks(sheet_id).at(ti).number());
        let parts = rows(p, sheet_id, src, base, own, parts)?;
        if parts.is_empty() {
            continue;
        }
        let link = c.link.unwrap_or_else(|| p.free_link(sheet_id));
        p.tracks_mut(sheet_id).clip_mut(ti, ci).link = Some(link);
        for (row, part) in parts {
            let (mut s, format) = (part.clip, part.format);
            let ai = ensure_sound_number(p, sheet_id, row, format)?;
            unlocked(p, sheet_id, ai)?;
            s.id = p.alloc_clip_id();
            s.link = Some(link);
            s.markers.clear();
            if around {
                fit_around(p.tracks(sheet_id).at(ai), &mut s)?;
            } else {
                clear_range(p, sheet_id, ai, s.start, s.end());
            }
            out.push(s.id);
            place(p, sheet_id, ai, s);
        }
    }
    Ok(out)
}

pub(crate) fn end_lone(p: &mut Project, sheet_id: &SheetId) {
    for at in p.tracks(sheet_id).lone() {
        let mut c = p.tracks_mut(sheet_id).edit(at);
        (c.link, c.linked_at) = (None, None);
    }
}

pub fn link(p: &mut Project, sheet_id: &SheetId, ids: &[ClipId]) -> Result<()> {
    let mut seen = HashSet::new();
    let ids: Vec<ClipId> = ids.iter().copied().filter(|&id| seen.insert(id)).collect();
    if ids.len() < 2 {
        return Err(Error::usage("Link needs two clips or more"));
    }
    let l = p.free_link(sheet_id);
    for id in ids {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let mut c = p.tracks_mut(sheet_id).clip_mut(ti, ci);
        c.link = Some(l);
        c.linked_at = Some(c.start - c.source_in);
    }
    end_lone(p, sheet_id);
    Ok(())
}

pub fn unlink(p: &mut Project, sheet_id: &SheetId, ids: &[ClipId]) -> Result<()> {
    let mut any = false;
    for &id in ids {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let mut c = p.tracks_mut(sheet_id).clip_mut(ti, ci);
        c.linked_at = None;
        any |= c.link.take().is_some();
    }
    if !any {
        return Err(Error::invalid("These clips have no link"));
    }
    end_lone(p, sheet_id);
    Ok(())
}

pub(crate) fn alone<T>(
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
    let links: HashSet<u32> = kept.iter().map(|&(_, l)| l).collect();
    let main = main_index(p, sheet_id);
    let mut partners = Vec::new();
    for l in links {
        let beside = p
            .tracks(sheet_id)
            .linked(l)
            .filter(|(at, _)| at.track != main && at.layer == 0);
        partners.extend(beside.filter_map(|(_, c)| p.find_clip(sheet_id, c.id)));
    }
    partners.sort_unstable();
    let mut aside = Vec::new();
    for (ti, ci) in partners.into_iter().rev() {
        let mut t = p.tracks_mut(sheet_id).track_mut(ti);
        let c = t.clips().remove(ci);
        aside.push((t.id, t.kind, c));
    }
    let out = edit(p);
    let mut edited = Vec::new();
    for &id in ids {
        if let Some((ti, ci)) = p
            .find_clip(sheet_id, id)
            .filter(|&(ti, _)| ti != main_index(p, sheet_id))
        {
            let track = p.tracks(sheet_id).at(ti).id;
            edited.push((track, p.tracks_mut(sheet_id).clips_mut(ti).remove(ci)));
        }
    }
    let mut back = HashSet::new();
    for (track, kind, c) in aside.into_iter().rev() {
        let ti = (p.tracks(sheet_id).index_of(track))
            .unwrap_or_else(|| tracks::nth(p, sheet_id, kind, 0));
        back.insert(c.id);
        place(p, sheet_id, ti, c);
    }
    super::follow::settle(p, sheet_id, &back);
    for (track, c) in edited {
        put(p, sheet_id, track, c);
    }
    for &(id, l) in &kept {
        if let Some((ti, ci)) = p.find_clip(sheet_id, id) {
            p.tracks_mut(sheet_id).clip_mut(ti, ci).link = Some(l);
        }
    }
    end_lone(p, sheet_id);
    out
}

pub fn apart<T>(
    p: &mut Project,
    sheet_id: &SheetId,
    on: bool,
    ids: &[ClipId],
    edit: impl FnOnce(&mut Project) -> Result<T>,
) -> Result<T> {
    if on {
        alone(p, sheet_id, ids, edit)
    } else {
        edit(p)
    }
}

fn into_place(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    d: i64,
    (slip, gap): (bool, bool),
) -> Result<()> {
    let one = [id];
    alone(p, sheet_id, &one, |p| {
        if slip {
            super::slip(p, sheet_id, id, d)
        } else {
            let (ti, ci) = locate(p, sheet_id, id)?;
            let to = p.tracks(sheet_id).at(ti).clips.at(ci).start - d;
            super::move_clips(p, sheet_id, &one, to, MoveMode::Overwrite, None, gap)
        }
    })
}

fn source_timecode(p: &Project, c: &Clip) -> Result<i64> {
    if c.speed.is_some() {
        return Err(Error::invalid(format!("{} has a speed change", c.id)));
    }
    let fps = p.fps();
    let first = match p.clip_played(c) {
        Some(k) => Some(k.timecode_at(fps)),
        None => (p.clip_media(c))
            .filter(|m| m.info.timecode.is_some())
            .map(|m| m.timecode_at(fps)),
    };
    let first = first.ok_or_else(|| Error::invalid(format!("{} has no source timecode", c.id)))?;
    Ok((first + c.source_pos()).round() as i64)
}

fn timecode_offset(p: &Project, c: Timed<&Clip>) -> Option<i64> {
    let d = source_timecode(p, &c).ok()? - (p.start_tc() + c.start);
    (d != 0).then_some(d)
}

pub fn timecode_target(
    p: &Project,
    sheet_id: &SheetId,
    selected: &[ClipId],
    at: i64,
) -> Result<ClipId> {
    let (clips, place): (Vec<Timed<&Clip>>, String) = match selected.is_empty() {
        false => (
            selected
                .iter()
                .filter_map(|&id| p.clip(sheet_id, id))
                .collect(),
            "in the selection".into(),
        ),
        true => (
            (p.tracks(sheet_id).iter().filter(|t| !t.locked))
                .filter_map(|t| t.clips.get(t.clip_at(at)?))
                .collect(),
            format!("at frame {at} on unlocked tracks"),
        ),
    };
    let off: Vec<Timed<&Clip>> = (clips.into_iter())
        .filter(|c| timecode_offset(p, *c).is_some())
        .collect();
    let group = |c: &Timed<&Clip>| (c.link, c.link.is_none().then_some(c.id));
    let first = (off.first())
        .ok_or_else(|| Error::invalid(format!("no clip {place} is off its source timecode")))?;
    match off.iter().all(|c| group(c) == group(first)) {
        true => Ok(off.iter().find(|c| c.video).unwrap_or(first).id),
        false => Err(Error::invalid(format!(
            "clips of two or more link groups {place} are off their source timecode"
        ))),
    }
}

fn in_time(p: &mut Project, sheet_id: &SheetId, id: ClipId, gap: bool) -> Result<()> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let c = p.tracks(sheet_id).at(ti).clips.at(ci);
    let to = source_timecode(p, &c)? - p.start_tc();
    if to == c.start {
        return Err(Error::invalid(format!(
            "{id} is in sync with the timeline timecode"
        )));
    }
    if to < 0 {
        return Err(Error::invalid(format!(
            "the source timecode of {id} is before the start of the timeline"
        )));
    }
    super::move_clips(p, sheet_id, &[id], to, MoveMode::Overwrite, None, gap)
}

pub fn resync(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    how: vidcut_commands::Resync,
    gap: bool,
) -> Result<()> {
    use vidcut_commands::Resync;
    let n = match how {
        Resync::Timecode => return in_time(p, sheet_id, id, gap),
        Resync::Slip => 0,
        Resync::Move => 1,
        Resync::SlipOthers => 2,
        Resync::MoveOthers => 3,
    };
    let (ti, ci) = locate(p, sheet_id, id)?;
    let d = offset(p, sheet_id, p.tracks(sheet_id).at(ti).clips.at(ci))
        .ok_or_else(|| Error::invalid(format!("{id} is in sync")))?;
    if !fixes(p, sheet_id, id).is_some_and(|on| on[n]) {
        return Err(Error::invalid(format!("{id} does not take this fix")));
    }
    let slip = matches!(how, Resync::Slip | Resync::SlipOthers);
    if n < 2 {
        return into_place(p, sheet_id, id, d, (slip, gap));
    }
    for (o, d) in others(p, sheet_id, id) {
        into_place(p, sheet_id, o, d, (slip, gap))?;
    }
    Ok(())
}
