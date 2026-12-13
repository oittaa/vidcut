use std::collections::{HashMap, HashSet};

use super::{
    Source, clear_range, ensure_sound_track, locate, main_index, place, split_at, tracks, unlocked,
};
use crate::error::{Error, Result};
use crate::model::TrackView;
use crate::model::{
    Clip, ClipAudio, ClipCache, ClipRetime, Project, SoundTrack, TrackFormat, TrackKind,
};

const MOST_LINK: u32 = 1 << 20;

#[derive(Debug, Default)]
pub(super) struct Parts {
    pub leads: Vec<String>,
    pub rest: Vec<(String, String)>,
}

pub(super) struct Taken {
    pub track: String,
    pub clip: Clip,
    pub lead: String,
    pub beside: [Option<String>; 2],
}

pub(crate) struct Relink {
    next: u32,
    given: HashMap<i64, u32>,
    used: HashSet<u32>,
}

impl Relink {
    pub fn new(p: &Project) -> Self {
        Self {
            next: 1,
            given: HashMap::new(),
            used: p
                .tracks
                .iter()
                .flat_map(|t| t.clips)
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

    pub fn clip(&mut self, c: &mut Clip) {
        c.link = c.link.map(|l| self.of(i64::from(l)));
    }
}

pub(super) fn parts(p: &Project, ids: &[String]) -> Parts {
    let main = main_index(p);
    let on_main = |id: &&String| p.find_clip(id).is_some_and(|(ti, _)| ti == main);
    let mut seen = HashSet::new();
    let mut parts = Parts::default();
    for id in ids {
        if !seen.insert(id.clone()) {
            continue;
        }
        let others = p.tied(id);
        let lead = others.iter().find(on_main).unwrap_or(id).clone();
        for x in std::iter::once(id).chain(&others) {
            seen.insert(x.clone());
            if *x != lead {
                parts.rest.push((x.clone(), lead.clone()));
            }
        }
        parts.leads.push(lead);
    }
    parts
}

pub(crate) fn link_blocks(p: &mut Project, ids: &[String]) {
    let loose = |p: &Project, picture: bool| -> Vec<(usize, usize)> {
        ids.iter()
            .filter_map(|id| p.find_clip(id))
            .filter(|&(ti, ci)| {
                let c = &p.tracks.at(ti).clips[ci];
                c.link.is_none() && c.compound.is_some() && c.video == picture
            })
            .collect()
    };
    let place = |c: &Clip| (c.start, c.duration, c.source_in);
    let mut sounds: HashMap<_, Vec<(usize, usize)>> = HashMap::new();
    for (si, sj) in loose(p, false) {
        let s = p.tracks.at(si).clips.at(sj);
        sounds.entry(place(s)).or_default().push((si, sj));
    }
    for (ti, ci) in loose(p, true) {
        let c = p.tracks.at(ti).clips.at(ci);
        let Some(near) = sounds.get_mut(&place(c)) else {
            continue;
        };
        let found = near.iter().position(|&(si, sj)| {
            let s = p.tracks.at(si).clips.at(sj);
            s.pace() == c.pace() && s.compound == c.compound
        });
        let Some((si, sj)) = found.map(|k| near.remove(k)) else {
            continue;
        };
        let link = p.free_link();
        p.tracks.clip_mut(ti, ci).link = Some(link);
        p.tracks.clip_mut(si, sj).link = Some(link);
    }
}

pub fn leads(p: &Project, ids: &[String]) -> Vec<String> {
    parts(p, ids).leads
}

pub fn with_ties(p: &Project, ids: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut all = Vec::new();
    for id in ids {
        for x in std::iter::once(id.clone()).chain(p.tied(id)) {
            if seen.insert(x.clone()) {
                all.push(x);
            }
        }
    }
    all
}

pub fn sounds_of(p: &Project, id: &str) -> Vec<String> {
    let heard = |id: &String| p.clip(id).is_some_and(|c| c.audio.is_some());
    let silent = p.clip(id).is_some_and(|c| c.audio.is_none());
    let mut tied = if silent { p.tied(id) } else { Vec::new() };
    tied.retain(heard);
    if tied.is_empty() {
        tied.push(id.to_string());
    }
    tied
}

pub fn sounds(p: &Project, ids: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let heard = ids.iter().flat_map(|id| sounds_of(p, id));
    heard.filter(|id| seen.insert(id.clone())).collect()
}

pub(super) fn tied_to(p: &Project, id: &str) -> Vec<(String, String)> {
    p.tied(id)
        .into_iter()
        .map(|x| (x, id.to_string()))
        .collect()
}

fn linked_on(p: &Project, link: u32, ti: usize) -> Vec<&Clip> {
    let mut there: Vec<&Clip> = (p.tracks.linked(link))
        .filter(|(at, _)| at.layer == 0 && at.track == ti)
        .map(|(_, c)| c)
        .collect();
    there.sort_by_key(|c| c.start);
    there
}

fn home_of(p: &Project, link: u32, own: usize) -> usize {
    let pictures = || {
        (p.tracks.linked(link))
            .filter(|(at, _)| at.layer == 0 && p.tracks.at(at.track).kind == TrackKind::Video)
            .map(|(at, _)| at.track)
    };
    let main = main_index(p);
    if pictures().any(|ti| ti == main) {
        return main;
    }
    match p.tracks.at(own).kind {
        TrackKind::Video => own,
        _ => pictures().min().unwrap_or(own),
    }
}

fn beside<'a, 'b>(c: &Clip, there: &'b [&'a Clip]) -> &'b [&'a Clip] {
    let from = there.partition_point(|x| x.end() <= c.start);
    let to = there.partition_point(|x| x.start < c.end());
    &there[from..to.max(from)]
}

fn most_under<'a>(c: &Clip, near: &[&'a Clip]) -> Option<&'a Clip> {
    let shared = |x: &&Clip| c.end().min(x.end()) - c.start.max(x.start);
    near.iter().copied().max_by_key(shared)
}

pub(super) fn anchors(p: &Project, ids: &[String]) -> Vec<String> {
    let main = main_index(p);
    let mut homes: HashMap<u32, (usize, Vec<&Clip>)> = HashMap::new();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in ids {
        let mut anchor = id;
        if let (Some((ti, _)), Some(c)) = (p.find_clip(id), p.clip(id))
            && let Some(link) = c.link.filter(|_| ti != main)
        {
            let (home, there) = homes.entry(link).or_insert_with(|| {
                let home = home_of(p, link, ti);
                (home, linked_on(p, link, home))
            });
            if ti != *home {
                anchor = &most_under(c, beside(c, there)).unwrap_or(there[0]).id;
            }
        }
        if seen.insert(anchor) {
            out.push(anchor.clone());
        }
    }
    out
}

pub(super) fn tied_to_run(p: &Project, run: &[String]) -> Vec<(String, String)> {
    let link_of = |id: &String| p.clip(id).and_then(|c| c.link);
    let mut homes: HashMap<u32, Vec<usize>> = HashMap::new();
    for id in run {
        if let (Some((ti, _)), Some(link)) = (p.find_clip(id), link_of(id)) {
            let tracks = homes.entry(link).or_default();
            if !tracks.contains(&ti) {
                tracks.push(ti);
            }
        }
    }
    let inside: HashSet<&String> = run.iter().collect();
    let mut parts = Vec::new();
    for id in run {
        let Some((link, tracks)) = link_of(id).and_then(|l| homes.remove_entry(&l)) else {
            continue;
        };
        let leads: Vec<Vec<&Clip>> = tracks.iter().map(|&ti| linked_on(p, link, ti)).collect();
        for x in p.tied(id) {
            let (Some((ti, _)), Some(c)) = (p.find_clip(&x), p.clip(&x)) else {
                continue;
            };
            if tracks.contains(&ti) {
                continue;
            }
            if let Some(lead) = lead_of(c, &leads).filter(|l| inside.contains(&l.id)) {
                parts.push((x, lead.id.clone()));
            }
        }
    }
    parts
}

pub(super) fn lead_of<'a>(c: &Clip, leads: &[Vec<&'a Clip>]) -> Option<&'a Clip> {
    if let [one] = leads
        && let [one] = one.as_slice()
    {
        return Some(one);
    }
    let near: Vec<&Clip> = (leads.iter()).flat_map(|t| beside(c, t)).copied().collect();
    let covers = |x: &&&Clip| (c.start..c.end()).contains(&(x.start + x.duration / 2));
    match near.iter().filter(covers).count() {
        0 | 1 => most_under(c, &near),
        _ => None,
    }
}

pub(super) fn take(p: &mut Project, rest: &[(String, String)]) -> Result<Vec<Taken>> {
    let mut taken = Vec::new();
    for (id, lead) in rest.iter().rev() {
        let (ti, ci) = locate(p, id)?;
        let clips = p.tracks.at(ti).clips;
        let beside = [ci.checked_sub(1), Some(ci + 1)];
        let beside = beside.map(|ci| Some(clips.get(ci?)?.id.clone()));
        taken.push(Taken {
            track: p.tracks.at(ti).id.clone(),
            clip: p.tracks.clips_mut(ti).remove(ci),
            lead: lead.clone(),
            beside,
        });
    }
    taken.reverse();
    Ok(taken)
}

pub(super) fn split_main(p: &mut Project, t: i64, moving: &[String]) {
    let main = main_index(p);
    let Some(c) =
        (p.tracks.at(main).clips.under(t)).filter(|c| c.start < t && !moving.contains(&c.id))
    else {
        return;
    };
    let others = p.tied(&c.id);
    if others.is_empty() {
        return;
    }
    for o in others {
        if let Some((ti, _)) = p.find_clip(&o)
            && !p.tracks.at(ti).locked
        {
            split_at(p, ti, t);
        }
    }
    split_at(p, main, t);
}

pub(super) fn put(p: &mut Project, track: &str, c: Clip) {
    let Some(c) = c.from_zero() else {
        return;
    };
    let ti = p.track_index(track).expect("tracks stay");
    clear_range(p, ti, c.start, c.end());
    place(p, ti, c);
}

fn sound_of(c: &Clip, track: Option<&SoundTrack>) -> Clip {
    Clip {
        video: false,
        audio: track.map(ClipAudio::of_track),
        picture: None,
        effects: None,
        retime: ClipRetime::Project,
        render_cache: ClipCache::Auto,
        camera_raw: None,
        ..c.clone()
    }
}

struct Part {
    row: usize,
    clip: Clip,
    format: TrackFormat,
}

fn sound_parts(p: &Project, c: &Clip, src: &Source) -> (usize, Vec<Part>) {
    if src.video_only {
        return (0, Vec::new());
    }
    if c.compound.is_some() {
        let Some(k) = p.clip_compound(c) else {
            return (0, Vec::new());
        };
        if k.multicam {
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
                    let mut clip = sound_of(c, None);
                    clip.angle = mt.angle.or(c.angle);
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
            clip: sound_of(c, None),
            format: TrackFormat::Stereo,
        });
        return (0, parts.into_iter().collect());
    }
    let Some(m) = p.media(&c.media) else {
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
            clip: sound_of(c, Some(t)),
            format: t.format,
        })
        .collect();
    (lead, parts)
}

fn rows(
    p: &Project,
    src: &Source,
    base: i64,
    lead: Option<&str>,
    parts: Vec<Part>,
) -> Result<Vec<(String, Part)>> {
    let mut out: Vec<(String, Part)> = Vec::new();
    for part in parts {
        let row = match src.sound_rows.get(&part.row) {
            Some(None) => continue,
            Some(Some(row)) => row.clone(),
            None => match base + part.row as i64 {
                n if n >= 1 => format!("A{n}"),
                _ => {
                    return Err(Error::usage(format!(
                        "A{} of the source has no audio track: name one in source_tracks",
                        part.row + 1
                    )));
                }
            },
        };
        if lead == Some(row.as_str()) {
            return Err(Error::usage(format!(
                "A{} of the source goes on {row}, the track of the edit",
                part.row + 1
            )));
        }
        if let Some((_, twin)) = out.iter().find(|(r, _)| *r == row) {
            return Err(Error::usage(format!(
                "A{} and A{} of the source both go on {row}",
                twin.row + 1,
                part.row + 1
            )));
        }
        if src.fixed_tracks && p.track(&row).is_none() && row != "A1" {
            continue;
        }
        out.push((row, part));
    }
    Ok(out)
}

fn fit_around(t: TrackView<'_>, s: &mut Clip) -> Result<()> {
    let (at, end) = (s.start, s.end());
    let from = t.clip_at(at).map_or(at, |i| t.clips[i].end());
    let next = t.clips.partition_point(|c| c.start < from);
    let to = t.clips.placed_at(next).map_or(end, |c| c.start).min(end);
    if to <= from || (from == at && to < end) {
        return Err(Error::invalid(format!(
            "{} has no room for the sound from frame {at} to {end}",
            t.id
        )));
    }
    s.move_head(from - at);
    s.duration = to - s.start;
    Ok(())
}

pub(crate) fn with_sound(p: &mut Project, ids: Vec<String>, src: &Source) -> Result<Vec<String>> {
    place_sounds(p, ids, src, false)
}

pub(crate) fn with_sound_around(
    p: &mut Project,
    ids: Vec<String>,
    src: &Source,
) -> Result<Vec<String>> {
    place_sounds(p, ids, src, true)
}

fn place_sounds(
    p: &mut Project,
    ids: Vec<String>,
    src: &Source,
    around: bool,
) -> Result<Vec<String>> {
    let mut out = ids.clone();
    for id in &ids {
        let (mut ti, ci) = locate(p, id)?;
        let n = p.tracks.at(ti).number();
        if p.tracks.at(ti).kind == TrackKind::Video && !p.tracks.at(ti).clips[ci].video {
            let c = p.tracks.clips_mut(ti).remove(ci);
            let format = super::sound_format(p, &c);
            ti = ensure_sound_track(p, &format!("A{n}"), format)?;
            unlocked(p, ti)?;
            clear_range(p, ti, c.start, c.end());
            place(p, ti, c);
        }
        let (ti, ci) = locate(p, id)?;
        let c = &p.tracks.at(ti).clips[ci];
        let (lead, parts) = sound_parts(p, c, src);
        let base = match c.video {
            true => n as i64,
            false => p.tracks.at(ti).number() as i64 - lead as i64,
        };
        let own = (!c.video).then(|| p.tracks.at(ti).id.clone());
        let parts = rows(p, src, base, own.as_deref(), parts)?;
        if parts.is_empty() {
            continue;
        }
        let link = c.link.unwrap_or_else(|| p.free_link());
        p.tracks.clip_mut(ti, ci).link = Some(link);
        for (row, part) in parts {
            let (mut s, format) = (part.clip, part.format);
            let ai = ensure_sound_track(p, &row, format)?;
            unlocked(p, ai)?;
            s.id = p.alloc_clip_id();
            s.link = Some(link);
            s.markers.clear();
            if around {
                fit_around(p.tracks.at(ai), &mut s)?;
            } else {
                clear_range(p, ai, s.start, s.end());
            }
            out.push(s.id.clone());
            place(p, ai, s);
        }
    }
    Ok(out)
}

pub fn end_lone(p: &mut Project) {
    for at in p.tracks.lone() {
        let mut c = p.tracks.edit(at);
        (c.link, c.linked_at) = (None, None);
    }
}

pub fn link(p: &mut Project, ids: &[String]) -> Result<()> {
    let mut seen = HashSet::new();
    let ids: Vec<&String> = ids.iter().filter(|id| seen.insert(id.as_str())).collect();
    if ids.len() < 2 {
        return Err(Error::usage("Link needs two clips or more"));
    }
    let l = p.free_link();
    for id in ids {
        let (ti, ci) = locate(p, id)?;
        let mut c = p.tracks.clip_mut(ti, ci);
        c.link = Some(l);
        c.linked_at = Some(c.start - c.source_in);
    }
    end_lone(p);
    Ok(())
}

pub fn unlink(p: &mut Project, ids: &[String]) -> Result<()> {
    let mut any = false;
    for id in ids {
        let (ti, ci) = locate(p, id)?;
        let mut c = p.tracks.clip_mut(ti, ci);
        c.linked_at = None;
        any |= c.link.take().is_some();
    }
    if !any {
        return Err(Error::invalid("These clips have no link"));
    }
    end_lone(p);
    Ok(())
}

pub fn alone<T>(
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
    let links: HashSet<u32> = kept.iter().map(|&(_, l)| l).collect();
    let main = main_index(p);
    let mut partners = Vec::new();
    for l in links {
        let beside = p
            .tracks
            .linked(l)
            .filter(|(at, _)| at.track != main && at.layer == 0);
        partners.extend(beside.filter_map(|(_, c)| p.find_clip(&c.id)));
    }
    partners.sort_unstable();
    let mut aside = Vec::new();
    for (ti, ci) in partners.into_iter().rev() {
        let mut t = p.tracks.track_mut(ti);
        let c = t.clips().remove(ci);
        aside.push((t.id.clone(), t.kind, c));
    }
    let out = edit(p);
    let mut edited = Vec::new();
    for id in ids {
        if let Some((ti, ci)) = p.find_clip(id).filter(|&(ti, _)| ti != main_index(p)) {
            let track = p.tracks.at(ti).id.clone();
            edited.push((track, p.tracks.clips_mut(ti).remove(ci)));
        }
    }
    let mut back = HashSet::new();
    for (track, kind, c) in aside.into_iter().rev() {
        let ti = p
            .track_index(&track)
            .unwrap_or_else(|| tracks::nth(p, kind, 0));
        back.insert(c.id.clone());
        place(p, ti, c);
    }
    super::follow::settle(p, &back);
    for (track, c) in edited {
        put(p, &track, c);
    }
    for (id, l) in &kept {
        if let Some((ti, ci)) = p.find_clip(id) {
            p.tracks.clip_mut(ti, ci).link = Some(*l);
        }
    }
    end_lone(p);
    out
}

pub fn apart<T>(
    p: &mut Project,
    on: bool,
    ids: &[String],
    edit: impl FnOnce(&mut Project) -> Result<T>,
) -> Result<T> {
    if on { alone(p, ids, edit) } else { edit(p) }
}

pub fn touching(p: &Project, id: &str) -> Vec<String> {
    let mut ids = vec![id.to_string()];
    if let Some((ti, ci)) = p.find_clip(id) {
        let clips = p.tracks.at(ti).clips;
        let c = clips.at(ci);
        let before = ci.checked_sub(1).and_then(|i| clips.get(i));
        let beside = [
            before.filter(|x| x.end() == c.start),
            clips.get(ci + 1).filter(|x| x.start == c.end()),
        ];
        ids.extend(beside.into_iter().flatten().map(|x| x.id.clone()));
    }
    ids
}

fn same_source(a: &Clip, b: &Clip) -> bool {
    let heard = |c: &Clip| !c.media.is_empty() || c.compound.is_some();
    heard(a) && a.media == b.media && a.compound == b.compound
}

fn lag(c: &Clip, of: &Clip) -> Option<i64> {
    if c.speed.is_some() || of.speed.is_some() {
        return None;
    }
    let at = |x: &Clip| x.start - x.source_in;
    match (c.linked_at, of.linked_at) {
        (Some(a), Some(b)) => Some((at(c) - a) - (at(of) - b)),
        (None, None) if same_source(c, of) => Some(at(c) - at(of)),
        _ => None,
    }
}

pub fn offset(p: &Project, c: &Clip) -> Option<i64> {
    let kin = (p.tracks.linked(c.link?))
        .filter(|(at, o)| at.layer == 0 && o.video != c.video && o.id != c.id)
        .filter_map(|(at, o)| {
            let kind = p.tracks.at(at.track).kind;
            Some(((kind == TrackKind::Audio, at.track, o.start), lag(c, o)?))
        });
    let first = kin
        .filter(|&(_, lag)| !c.video || lag != 0)
        .min_by_key(|&(at, _)| at)?;
    Some(first.1).filter(|&d| d != 0)
}

pub fn others(p: &Project, id: &str) -> Vec<(String, i64)> {
    let Some(c) = p.clip(id).filter(|c| offset(p, c).is_some()) else {
        return Vec::new();
    };
    p.tied(id)
        .into_iter()
        .filter_map(|o| {
            let x = p.clip(&o)?;
            let d = lag(x, c).filter(|&d| d != 0)?;
            Some((o, d))
        })
        .collect()
}

pub fn fixes(p: &Project, id: &str) -> Option<[bool; 4]> {
    let c = p.clip(id)?;
    let d = offset(p, c)?;
    if !c.video {
        return Some([true; 4]);
    }
    let sounds = p
        .tied(id)
        .iter()
        .filter_map(|o| p.clip(o))
        .filter(|o| !o.video)
        .count();
    let others = !others(p, id).is_empty();
    Some(if sounds > 1 {
        [false, false, others, others]
    } else {
        [true, d > 0, others, others && d < 0]
    })
}

fn into_place(p: &mut Project, id: &str, d: i64, (slip, gap): (bool, bool)) -> Result<()> {
    let one = [id.to_string()];
    alone(p, &one, |p| {
        if slip {
            super::slip(p, id, d)
        } else {
            let (ti, ci) = locate(p, id)?;
            let to = p.tracks.at(ti).clips[ci].start - d;
            super::move_clips(p, &one, to, super::MoveMode::Overwrite, None, gap)
        }
    })
}

fn source_timecode(p: &Project, c: &Clip) -> Result<i64> {
    if c.speed.is_some() {
        return Err(Error::invalid(format!("{} has a speed change", c.id)));
    }
    let fps = p.fps();
    let first = match p.clip_compound(c) {
        Some(k) => Some(k.timecode_at(fps)),
        None => (p.media(&c.media))
            .filter(|m| m.info.timecode.is_some())
            .map(|m| m.timecode_at(fps)),
    };
    let first = first.ok_or_else(|| Error::invalid(format!("{} has no source timecode", c.id)))?;
    Ok(first.round() as i64 + c.source_in)
}

pub fn timecode_offset(p: &Project, c: &Clip) -> Option<i64> {
    let d = source_timecode(p, c).ok()? - (p.start_tc() + c.start);
    (d != 0).then_some(d)
}

pub fn timecode_target(p: &Project, selected: &[String], at: i64) -> Result<String> {
    let (clips, place): (Vec<&Clip>, String) = match selected.is_empty() {
        false => (
            selected.iter().filter_map(|id| p.clip(id)).collect(),
            "in the selection".into(),
        ),
        true => (
            (p.tracks.iter().filter(|t| !t.locked))
                .filter_map(|t| t.clips.get(t.clip_at(at)?))
                .collect(),
            format!("at frame {at} on unlocked tracks"),
        ),
    };
    let off: Vec<&Clip> = (clips.into_iter())
        .filter(|c| timecode_offset(p, c).is_some())
        .collect();
    let group = |c: &Clip| (c.link, c.link.is_none().then(|| c.id.clone()));
    let first = (off.first())
        .ok_or_else(|| Error::invalid(format!("no clip {place} is off its source timecode")))?;
    match off.iter().all(|c| group(c) == group(first)) {
        true => Ok(off.iter().find(|c| c.video).unwrap_or(first).id.clone()),
        false => Err(Error::invalid(format!(
            "clips of two or more link groups {place} are off their source timecode"
        ))),
    }
}

fn in_time(p: &mut Project, id: &str, gap: bool) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let c = &p.tracks.at(ti).clips[ci];
    let to = source_timecode(p, c)? - p.start_tc();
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
    super::move_clips(
        p,
        &[id.to_string()],
        to,
        super::MoveMode::Overwrite,
        None,
        gap,
    )
}

pub fn resync(p: &mut Project, id: &str, how: crate::request::Resync, gap: bool) -> Result<()> {
    use crate::request::Resync;
    let n = match how {
        Resync::Timecode => return in_time(p, id, gap),
        Resync::Slip => 0,
        Resync::Move => 1,
        Resync::SlipOthers => 2,
        Resync::MoveOthers => 3,
    };
    let (ti, ci) = locate(p, id)?;
    let d = offset(p, &p.tracks.at(ti).clips[ci])
        .ok_or_else(|| Error::invalid(format!("{id} is in sync")))?;
    if !fixes(p, id).is_some_and(|on| on[n]) {
        return Err(Error::invalid(format!("{id} does not take this fix")));
    }
    let slip = matches!(how, Resync::Slip | Resync::SlipOthers);
    if n < 2 {
        return into_place(p, id, d, (slip, gap));
    }
    for (o, d) in others(p, id) {
        into_place(p, &o, d, (slip, gap))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Fixture;

    fn linked_project() -> Project {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.ok(serde_json::json!({
            "method": "edit.append",
            "params": { "media": "m1" }
        }));
        let mut p = f.editor.project().clone();
        let mut a = p.tracks.at(0).clips[0].clone();
        a.id = "c2".into();
        a.video = false;
        a.link = Some(1);
        p.tracks.clip_mut(0, 0).audio = None;
        p.tracks.clip_mut(0, 0).link = Some(1);
        p.tracks.clips_mut(1).push(a);
        p
    }

    fn offsets(p: &Project) -> HashMap<String, i64> {
        let clips = p.tracks.iter().flat_map(|t| t.clips);
        clips
            .filter_map(|c| Some((c.id.clone(), offset(p, c)?)))
            .collect()
    }

    #[test]
    fn offsets_is_empty_when_linked_clips_are_in_sync() {
        let p = linked_project();
        assert!(offsets(&p).is_empty());
    }

    #[test]
    fn offsets_reports_opposite_lags_for_slipped_linked_pair() {
        let mut p = linked_project();
        p.tracks.clip_mut(1, 0).start += 12;
        assert_eq!(
            offsets(&p),
            HashMap::from([("c1".into(), -12), ("c2".into(), 12)])
        );
    }

    #[test]
    fn offsets_ignores_unlinked_clips() {
        let mut p = linked_project();
        p.tracks.clip_mut(1, 0).start += 12;
        p.tracks.clip_mut(0, 0).link = None;
        p.tracks.clip_mut(1, 0).link = None;
        assert!(offsets(&p).is_empty());
    }

    #[test]
    fn offsets_picks_first_out_of_sync_audio_partner_in_track_order() {
        let mut p = linked_project();
        let mut a2 = p.tracks.at(1).clips[0].clone();
        a2.id = "c3".into();
        a2.start += 7;
        p.tracks.push(crate::model::Track {
            clips: vec![a2].into(),
            ..crate::model::Track::new("A2", TrackKind::Audio)
        });
        assert_eq!(
            offsets(&p),
            HashMap::from([("c1".into(), -7), ("c3".into(), 7)])
        );
    }
}
