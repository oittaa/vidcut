use std::collections::{HashMap, HashSet};

use super::{
    Source, clear_range, ensure_sound_track, locate, main_index, place, split_at, tracks, unlocked,
};
use crate::error::{Error, Result};
use crate::model::{
    Clip, ClipAudio, ClipCache, ClipRetime, Project, SoundTrack, Track, TrackFormat, TrackKind,
};

#[derive(Debug, Default)]
pub(super) struct Parts {
    pub leads: Vec<String>,
    pub rest: Vec<(String, String)>,
}

pub(super) struct Taken {
    pub track: String,
    pub clip: Clip,
    pub lead: String,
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
                .flat_map(|t| &t.clips)
                .filter_map(|c| c.link)
                .collect(),
        }
    }

    pub fn of(&mut self, old: i64) -> u32 {
        if let Some(&l) = self.given.get(&old) {
            return l;
        }
        let l = match u32::try_from(old) {
            Ok(o) if o > 0 && !self.used.contains(&o) => o,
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
                let c = &p.tracks[ti].clips[ci];
                c.link.is_none() && c.compound.is_some() && c.video == picture
            })
            .collect()
    };
    let sounds = loose(p, false);
    let mut taken = HashSet::new();
    for (ti, ci) in loose(p, true) {
        let c = &p.tracks[ti].clips[ci];
        let Some(&(si, sj)) = sounds.iter().find(|&&(si, sj)| {
            let s = &p.tracks[si].clips[sj];
            !taken.contains(&(si, sj))
                && (s.start, s.duration, s.source_in) == (c.start, c.duration, c.source_in)
                && s.pace() == c.pace()
                && s.compound == c.compound
        }) else {
            continue;
        };
        taken.insert((si, sj));
        let link = p.free_link();
        p.tracks[ti].clips[ci].link = Some(link);
        p.tracks[si].clips[sj].link = Some(link);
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

pub fn sounds(p: &Project, ids: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        let heard: Vec<String> = match p.clip(id) {
            Some(c) if c.audio.is_none() => p
                .tied(id)
                .into_iter()
                .filter(|x| p.clip(x).is_some_and(|c| c.audio.is_some()))
                .collect(),
            _ => Vec::new(),
        };
        let list = if heard.is_empty() {
            vec![id.clone()]
        } else {
            heard
        };
        for x in list {
            if !out.contains(&x) {
                out.push(x);
            }
        }
    }
    out
}

pub(super) fn tied_to(p: &Project, id: &str) -> Vec<(String, String)> {
    p.tied(id)
        .into_iter()
        .map(|x| (x, id.to_string()))
        .collect()
}

pub(super) fn take(p: &mut Project, rest: &[(String, String)]) -> Result<Vec<Taken>> {
    let mut taken = Vec::new();
    for (id, lead) in rest {
        let (ti, ci) = locate(p, id)?;
        taken.push(Taken {
            track: p.tracks[ti].id.clone(),
            clip: p.tracks[ti].clips.remove(ci),
            lead: lead.clone(),
        });
    }
    Ok(taken)
}

pub(super) fn split_main(p: &mut Project, t: i64, moving: &[String]) {
    let main = main_index(p);
    let Some(c) = p.tracks[main]
        .clips
        .iter()
        .find(|c| c.start < t && t < c.end() && !moving.contains(&c.id))
    else {
        return;
    };
    let others = p.tied(&c.id);
    if others.is_empty() {
        return;
    }
    for o in others {
        if let Some((ti, _)) = p.find_clip(&o)
            && !p.tracks[ti].locked
        {
            split_at(p, ti, t);
        }
    }
    split_at(p, main, t);
}

pub(super) fn put(p: &mut Project, track: &str, c: Clip) {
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

fn fit_around(t: &Track, s: &mut Clip) -> Result<()> {
    let (at, end) = (s.start, s.end());
    let from = t.clip_at(at).map_or(at, |i| t.clips[i].end());
    let next = t.clips.iter().map(|c| c.start).find(|&x| x >= from);
    let to = next.unwrap_or(end).min(end);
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
        let n = p.tracks[ti].number();
        if p.tracks[ti].kind == TrackKind::Video && !p.tracks[ti].clips[ci].video {
            let c = p.tracks[ti].clips.remove(ci);
            let format = super::sound_format(p, &c);
            ti = ensure_sound_track(p, &format!("A{n}"), format)?;
            unlocked(p, ti)?;
            clear_range(p, ti, c.start, c.end());
            place(p, ti, c);
        }
        let (ti, ci) = locate(p, id)?;
        let c = &p.tracks[ti].clips[ci];
        let (lead, parts) = sound_parts(p, c, src);
        let base = match c.video {
            true => n as i64,
            false => p.tracks[ti].number() as i64 - lead as i64,
        };
        let own = (!c.video).then(|| p.tracks[ti].id.clone());
        let parts = rows(p, src, base, own.as_deref(), parts)?;
        if parts.is_empty() {
            continue;
        }
        let link = c.link.unwrap_or_else(|| p.free_link());
        p.tracks[ti].clips[ci].link = Some(link);
        for (row, part) in parts {
            let (mut s, format) = (part.clip, part.format);
            let ai = ensure_sound_track(p, &row, format)?;
            unlocked(p, ai)?;
            s.id = p.alloc_clip_id();
            s.link = Some(link);
            s.markers.clear();
            if around {
                fit_around(&p.tracks[ai], &mut s)?;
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
    let mut held: HashMap<u32, usize> = HashMap::new();
    for l in p
        .tracks
        .iter()
        .flat_map(Track::every_clip)
        .filter_map(|c| c.link)
    {
        *held.entry(l).or_default() += 1;
    }
    let lone = |c: &Clip| c.link.is_some_and(|l| held[&l] == 1);
    for t in (p.tracks.iter_mut()).filter(|t| t.every_clip().any(lone)) {
        let rows = std::iter::once(&mut t.clips).chain(t.layers.iter_mut());
        for c in rows.flat_map(|r| r.iter_mut()).filter(|c| lone(c)) {
            c.link = None;
            c.linked_at = None;
        }
    }
}

pub fn link(p: &mut Project, ids: &[String]) -> Result<()> {
    let ids: Vec<String> = ids.iter().fold(Vec::new(), |mut all, id| {
        if !all.contains(id) {
            all.push(id.clone());
        }
        all
    });
    if ids.len() < 2 {
        return Err(Error::usage("Link needs two clips or more"));
    }
    let l = p.free_link();
    for id in &ids {
        let (ti, ci) = locate(p, id)?;
        let c = &mut p.tracks[ti].clips[ci];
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
        let c = &mut p.tracks[ti].clips[ci];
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
        if let Some(l) = p.tracks[ti].clips[ci].link.take() {
            kept.push((id.clone(), l));
        }
    }
    let links: HashSet<u32> = kept.iter().map(|&(_, l)| l).collect();
    let main = main_index(p);
    let mut aside = Vec::new();
    let partner = |c: &Clip| c.link.is_some_and(|l| links.contains(&l));
    for (ti, t) in p.tracks.iter_mut().enumerate() {
        if ti == main || !t.clips.iter().any(partner) {
            continue;
        }
        let (out, stay): (Vec<Clip>, Vec<Clip>) =
            std::mem::take(&mut t.clips).into_iter().partition(partner);
        t.clips = stay.into();
        aside.extend(out.into_iter().map(|c| (t.id.clone(), t.kind, c)));
    }
    let out = edit(p);
    let mut back = HashSet::new();
    for (track, kind, c) in aside {
        let ti = p
            .track_index(&track)
            .unwrap_or_else(|| tracks::nth(p, kind, 0));
        back.insert(c.id.clone());
        place(p, ti, c);
    }
    super::follow::settle(p, &back);
    for (id, l) in &kept {
        if let Some((ti, ci)) = p.find_clip(id) {
            p.tracks[ti].clips[ci].link = Some(*l);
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
        let c = &p.tracks[ti].clips[ci];
        let beside = |x: &&Clip| x.id != c.id && (x.end() == c.start || x.start == c.end());
        ids.extend(
            p.tracks[ti]
                .clips
                .iter()
                .filter(beside)
                .map(|x| x.id.clone()),
        );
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

fn in_order(p: &Project) -> impl Iterator<Item = &Clip> {
    p.tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video)
        .chain(p.tracks.iter().filter(|t| t.kind == TrackKind::Audio))
        .flat_map(|t| &t.clips)
}

fn partner<'a>(group: impl IntoIterator<Item = &'a Clip>, c: &Clip) -> Option<&'a Clip> {
    let mut kin = group
        .into_iter()
        .filter(|o| o.video != c.video && o.tied_with(c) && lag(c, o).is_some());
    if c.video {
        kin.find(|o| lag(c, o) != Some(0))
    } else {
        kin.next()
    }
}

pub fn offset(p: &Project, c: &Clip) -> Option<i64> {
    lag(c, partner(in_order(p), c)?).filter(|&d| d != 0)
}

pub fn offsets(p: &Project) -> HashMap<String, i64> {
    let mut linked: Vec<(u32, usize, &Clip)> = in_order(p)
        .enumerate()
        .filter_map(|(i, c)| Some((c.link?, i, c)))
        .collect();
    if linked.len() < 2 {
        return HashMap::new();
    }
    linked.sort_unstable_by_key(|&(l, i, _)| (l, i));
    let mut out = HashMap::new();
    for group in linked.chunk_by(|a, b| a.0 == b.0) {
        if group.len() < 2 {
            continue;
        }
        for &(_, _, c) in group {
            if let Some(d) = partner(group.iter().map(|&(_, _, o)| o), c)
                .and_then(|o| lag(c, o))
                .filter(|&d| d != 0)
            {
                out.insert(c.id.clone(), d);
            }
        }
    }
    out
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
            let to = p.tracks[ti].clips[ci].start - d;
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
                .filter_map(|t| t.clip_at(at).map(|i| &t.clips[i]))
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
    let c = &p.tracks[ti].clips[ci];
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
    let d = offset(p, &p.tracks[ti].clips[ci])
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
        let mut a = p.tracks[0].clips[0].clone();
        a.id = "c2".into();
        a.video = false;
        a.link = Some(1);
        p.tracks[0].clips[0].audio = None;
        p.tracks[0].clips[0].link = Some(1);
        p.tracks[1].clips.push(a);
        p
    }

    #[test]
    fn offsets_is_empty_when_linked_clips_are_in_sync() {
        let p = linked_project();
        assert!(offsets(&p).is_empty());
    }

    #[test]
    fn offsets_reports_opposite_lags_for_slipped_linked_pair() {
        let mut p = linked_project();
        p.tracks[1].clips[0].start += 12;
        assert_eq!(
            offsets(&p),
            HashMap::from([("c1".into(), -12), ("c2".into(), 12)])
        );
    }

    #[test]
    fn offsets_ignores_unlinked_clips() {
        let mut p = linked_project();
        p.tracks[1].clips[0].start += 12;
        p.tracks[0].clips[0].link = None;
        p.tracks[1].clips[0].link = None;
        assert!(offsets(&p).is_empty());
    }

    #[test]
    fn offsets_picks_first_out_of_sync_audio_partner_in_track_order() {
        let mut p = linked_project();
        let mut a2 = p.tracks[1].clips[0].clone();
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
