use super::{Source, check_source, lead_sound, locate, take_out, trim_across, trim_one};
use vidcut_commands::Edge;
use vidcut_project::error::{Error, Result};
use vidcut_project::model::{Clip, ClipAudio, Project, Take, TakeSource, Takes};
use vidcut_project::renumber::Moved;

fn selector(p: &Project, id: &str) -> Result<(usize, usize, Takes)> {
    let (ti, ci) = locate(p, id)?;
    let c = &p.tracks.at(ti).clips[ci];
    let takes =
        (c.takes.clone()).ok_or_else(|| Error::invalid(format!("{id} is not a take selector")))?;
    if c.speed.is_some() {
        return Err(Error::invalid(format!(
            "{id} has a speed change: its takes cannot change"
        )));
    }
    Ok((ti, ci, takes))
}

fn numbered(takes: &Takes, n: usize) -> Result<()> {
    match (1..=takes.list.len()).contains(&n) {
        true => Ok(()),
        false => Err(Error::not_found(format!(
            "no take {n}: the selector has {}",
            takes.list.len()
        ))),
    }
}

fn sounds(p: &Project, id: &str) -> Vec<String> {
    (p.tied(id).into_iter())
        .filter(|x| p.clip(x).is_some_and(|c| !c.video))
        .collect()
}

fn pictured(p: &Project, c: &Clip) -> bool {
    !c.video && (p.tied(&c.id).iter()).any(|x| p.clip(x).is_some_and(|y| y.video))
}

pub fn able(p: &Project, c: &Clip) -> Result<()> {
    if c.generator.is_some() || c.title.is_some() {
        return Err(Error::invalid(format!(
            "{} is a title or a generator: it takes no takes",
            c.id
        )));
    }
    if pictured(p, c) {
        return Err(Error::invalid(format!(
            "{} is the sound of a linked clip: give its picture the takes",
            c.id
        )));
    }
    if c.speed.is_some() {
        return Err(Error::invalid(format!(
            "{} has a speed change: it takes no takes",
            c.id
        )));
    }
    Ok(())
}

pub fn create(p: &mut Project, id: &str) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    able(p, &p.tracks.at(ti).clips[ci])?;
    let mut c = p.tracks.clip_mut(ti, ci);
    if c.takes.is_some() {
        return Err(Error::invalid(format!("{id} is a take selector already")));
    }
    c.takes = Some(Takes {
        list: vec![Take { source: None }],
        current: 1,
        ripple: false,
        length: c.duration,
        out: c.source_in + c.duration,
        shown: c.duration,
    });
    Ok(())
}

fn sound_of(p: &Project, x: &Clip, kept: Option<ClipAudio>) -> Option<ClipAudio> {
    match (&x.compound, kept) {
        (Some(_), kept) => Some(ClipAudio {
            stream: 0,
            channels: Vec::new(),
            ..kept.unwrap_or_else(|| ClipAudio::of(0))
        }),
        (None, Some(a)) => Some(a),
        (None, None) => p.media(&x.media).map(|m| lead_sound(m, 0)),
    }
}

pub(super) fn streamed(p: &Project, x: &Clip) -> Result<()> {
    let (Some(a), Some(m)) = (&x.audio, p.media(&x.media)) else {
        return Ok(());
    };
    if a.stream as usize >= m.info.audio.len() {
        return Err(Error::invalid(format!(
            "{} has no audio stream {} for {}",
            m.name, a.stream, x.id
        )));
    }
    let held = u32::from(m.info.stream_channels(a.stream));
    match a.channels.iter().find(|&&ch| ch >= held) {
        Some(ch) => Err(Error::invalid(format!(
            "{} has no channel {ch} in audio stream {} for {}",
            m.name, a.stream, x.id
        ))),
        None => Ok(()),
    }
}

fn tried(p: &Project, c: &Clip, s: &TakeSource) -> Clip {
    let mut t = c.clone();
    s.clone().put(&mut t);
    t.duration = s.duration;
    t.speed = None;
    if !t.video {
        t.audio = sound_of(p, &t, c.audio.clone());
    }
    t
}

fn heard(p: &Project, sound: &Clip, picture: &Clip) -> Clip {
    let mut x = sound.clone();
    x.media.clone_from(&picture.media);
    x.compound.clone_from(&picture.compound);
    x.angle = picture.angle;
    x.phase = picture.phase;
    x.source_in = picture.source_in;
    x.duration = picture.duration;
    x.audio = sound_of(p, &x, sound.audio.clone());
    x
}

fn fits(p: &Project, c: &Clip, s: &TakeSource) -> Result<bool> {
    let t = tried(p, c, s);
    let (picture, sound) = match (&s.compound, s.adjustment) {
        (_, true) => (true, false),
        (Some(cid), false) => {
            let k = p
                .compound(cid)
                .ok_or_else(|| Error::not_found(format!("no compound clip or timeline {cid}")))?;
            (
                k.has_picture(),
                k.has_sound() || vidcut_project::nesting::is_nested(p, cid),
            )
        }
        (None, false) => {
            let m = p
                .media(&s.media)
                .ok_or_else(|| Error::not_found(format!("no media {}", s.media)))?;
            let stream = c.audio.as_ref().map_or(0, |a| a.stream as usize);
            let sound = match c.video {
                true => !m.info.audio.is_empty(),
                false => m.info.audio.len() > stream,
            };
            (m.info.video.is_some(), sound)
        }
    };
    let name = || match &s.compound {
        Some(cid) => p.compound(cid).map_or(cid.clone(), |k| k.name.clone()),
        None => p
            .media(&s.media)
            .map_or(s.media.clone(), |m| m.name.clone()),
    };
    if c.video && !picture {
        return Err(Error::invalid(format!("{} has no picture", name())));
    }
    if !c.video && !sound {
        return Err(Error::invalid(format!(
            "{} has no sound for this clip",
            name()
        )));
    }
    check_source(p, &t)?;
    streamed(p, &t)?;
    Ok(sound)
}

fn fits_all(p: &Project, c: &Clip, s: &TakeSource) -> Result<()> {
    let sound = fits(p, c, s)?;
    let heard_by = sounds(p, &c.id);
    if c.video && !heard_by.is_empty() && !sound && s.compound.is_none() {
        return Err(Error::invalid(
            "the take has no sound for the linked sound clip",
        ));
    }
    let t = tried(p, c, s);
    for id in heard_by {
        if let Some(x) = p.clip(&id) {
            let x = heard(p, x, &t);
            check_source(p, &x)?;
            streamed(p, &x)?;
        }
    }
    Ok(())
}

pub fn add(p: &mut Project, id: &str, src: &Source) -> Result<usize> {
    if src.generator.is_some() || src.adjustment {
        return Err(Error::invalid(
            "a take is media, a compound clip or a timeline of the Media Pool",
        ));
    }
    if let Some(cid) = src.compound.as_deref() {
        let open = super::compound::open_ids(p);
        let seq = super::compound::open_sequence_ids(p);
        if p.open_id() == Some(cid) || super::compound::holds_compound(p, cid, &open, &seq) {
            return Err(Error::invalid(
                "a timeline or compound clip cannot hold itself",
            ));
        }
    }
    if p.clip(id).is_some_and(|c| c.takes.is_none()) {
        create(p, id)?;
    }
    let (ti, ci, mut takes) = selector(p, id)?;
    let (a, b) = src.range;
    let multicam = (src.compound.as_deref())
        .and_then(|cid| p.compound(cid))
        .is_some_and(|k| k.multicam);
    let new = TakeSource {
        media: src.media.clone(),
        compound: src.compound.clone(),
        source_in: a,
        phase: src.phase,
        duration: b - a,
        adjustment: false,
        angle: multicam.then_some(1),
    };
    fits_all(p, &p.tracks.at(ti).clips[ci], &new)?;
    takes.list.push(Take { source: Some(new) });
    let n = takes.list.len();
    p.tracks.clip_mut(ti, ci).takes = Some(takes);
    select(p, id, n)?;
    Ok(n)
}

fn settled(c: &Clip, mut t: Takes) -> Takes {
    t.out = t.frames(c) + c.source_in;
    if c.duration != t.shown {
        t.out = c.source_in + c.duration;
        t.shown = c.duration;
        if !t.ripple {
            t.length = c.duration;
        }
    }
    t
}

fn follow(p: &mut Project, id: &str, offsets: &[(String, i64)]) -> Result<()> {
    let c = p
        .clip(id)
        .cloned()
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    for (s, offset) in offsets {
        let (ti, ci) = locate(p, s)?;
        let mut x = heard(p, &p.tracks.at(ti).clips[ci], &c);
        x.source_in += offset;
        x.duration = p.tracks.at(ti).clips[ci].duration;
        *p.tracks.clip_mut(ti, ci) = x;
    }
    Ok(())
}

fn offsets(p: &Project, id: &str) -> Vec<(String, i64)> {
    let at = p.clip(id).map_or(0, |c| c.source_in);
    (sounds(p, id).into_iter())
        .filter_map(|s| p.clip(&s).map(|x| (s.clone(), x.source_in - at)))
        .collect()
}

fn resize(p: &mut Project, id: &str, len: i64, ripple: bool) -> Result<()> {
    let by = len - p.clip(id).map_or(len, |c| c.duration);
    if by != 0 && ripple {
        trim_across(p, &[(id.to_string(), Edge::Tail)], by)?;
    } else if by != 0 {
        for x in std::iter::once(id.to_string()).chain(sounds(p, id)) {
            trim_one(p, &x, Edge::Tail, by, Some(false), &[])?;
        }
    }
    for x in std::iter::once(id.to_string()).chain(sounds(p, id)) {
        if let Some(c) = p.clip(&x) {
            check_source(p, c)?;
        }
    }
    let (ti, ci) = locate(p, id)?;
    let mut c = p.tracks.clip_mut(ti, ci);
    let shown = c.duration;
    if let Some(t) = c.takes.as_mut() {
        t.shown = shown;
    }
    Ok(())
}

fn store(p: &mut Project, id: &str, takes: Takes) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    p.tracks.clip_mut(ti, ci).takes = Some(takes);
    Ok(())
}

pub fn select(p: &mut Project, id: &str, n: usize) -> Result<()> {
    let (ti, ci, takes) = selector(p, id)?;
    numbered(&takes, n)?;
    if n == takes.current {
        return Ok(());
    }
    let mut c = p.tracks.at(ti).clips[ci].clone();
    let mut takes = settled(&c, takes);
    let new = takes.list[n - 1]
        .source
        .take()
        .ok_or_else(|| Error::invalid(format!("take {n} of {id} has no frames")))?;
    let offsets = offsets(p, id);
    takes.list[takes.current - 1].source = Some(TakeSource::of(&c, takes.frames(&c)));
    takes.current = n;
    takes.out = new.source_in + new.duration;
    let len = match takes.ripple {
        true => new.duration,
        false => new.duration.min(takes.length),
    };
    let ripple = takes.ripple;
    let by = new.source_in - c.source_in;
    let opened = super::attributes::opening(p, &c);
    new.put(&mut c);
    super::grade_versions::kept(p, &mut c);
    if !c.video {
        c.audio = sound_of(p, &c, c.audio.clone());
    }
    c.renumber(&Moved(by));
    let moved = super::attributes::opening(p, &c) - opened;
    if let Some(k) = c.picture.as_mut().and_then(|x| x.composition.as_mut()) {
        k.start += moved;
    }
    c.takes = Some(takes);
    *p.tracks.clip_mut(ti, ci) = c;
    follow(p, id, &offsets)?;
    for (s, _) in &offsets {
        let (ti, ci) = locate(p, s)?;
        p.tracks.clip_mut(ti, ci).renumber(&Moved(by));
    }
    resize(p, id, len, ripple)
}

pub fn remove(p: &mut Project, id: &str, n: usize) -> Result<()> {
    let (_, _, takes) = selector(p, id)?;
    numbered(&takes, n)?;
    if takes.list.len() == 1 {
        return Err(Error::invalid("the last take cannot be deleted"));
    }
    if n == takes.current {
        select(p, id, if n == 1 { 2 } else { 1 })?;
    }
    let (_, _, mut takes) = selector(p, id)?;
    takes.list.remove(n - 1);
    if takes.current > n {
        takes.current -= 1;
    }
    store(p, id, takes)
}

pub fn slip(p: &mut Project, id: &str, n: usize, by: i64) -> Result<()> {
    let (ti, ci, takes) = selector(p, id)?;
    numbered(&takes, n)?;
    let mut c = p.tracks.at(ti).clips[ci].clone();
    let mut takes = settled(&c, takes);
    if n == takes.current {
        let offsets = offsets(p, id);
        let was = c.source_in;
        c.walk(by);
        takes.out += c.source_in - was;
        let mut whole = c.clone();
        whole.duration = takes.frames(&c);
        check_source(p, &whole)?;
        c.takes = Some(takes);
        check_source(p, &c)?;
        *p.tracks.clip_mut(ti, ci) = c;
        follow(p, id, &offsets)?;
        return resize(p, id, p.clip(id).map_or(0, |c| c.duration), false);
    }
    let s = takes.list[n - 1]
        .source
        .clone()
        .expect("a take not in use has its frames");
    let mut t = tried(p, &c, &s);
    t.walk(by);
    check_source(p, &t)?;
    takes.list[n - 1].source = Some(TakeSource::of(&t, s.duration));
    store(p, id, takes)
}

pub fn set_ripple(p: &mut Project, id: &str, on: bool) -> Result<()> {
    let (ti, ci, takes) = selector(p, id)?;
    let c = p.tracks.at(ti).clips[ci].clone();
    let mut takes = settled(&c, takes);
    if takes.ripple == on {
        return store(p, id, takes);
    }
    takes.ripple = on;
    let (len, gap) = match on {
        true => (takes.frames(&c), takes.length - c.duration),
        false => (takes.frames(&c).min(takes.length), 0),
    };
    store(p, id, takes)?;
    resize(p, id, len, true)?;
    let room = closed(p, id, gap)?;
    let (ti, ci) = locate(p, id)?;
    if let Some(t) = p.tracks.clip_mut(ti, ci).takes.as_mut() {
        t.length -= room;
    }
    Ok(())
}

fn closed(p: &mut Project, id: &str, gap: i64) -> Result<i64> {
    if gap < 1 {
        return Ok(0);
    }
    let end = p.clip(id).map_or(0, Clip::end);
    let homes: Vec<String> = (std::iter::once(id.to_string()).chain(sounds(p, id)))
        .filter_map(|x| p.find_clip(&x).map(|(ti, _)| p.tracks.at(ti).id.clone()))
        .collect();
    let room = (p.tracks.iter())
        .filter(|t| homes.contains(&t.id))
        .filter_map(|t| {
            let after = t.clips.partition_point(|c| c.end() <= end);
            t.clips.placed_at(after)
        })
        .map(|x| (x.start - end).max(0))
        .fold(gap, i64::min);
    if room > 0 {
        take_out(p, &[(end, end + room)], true, |t| {
            homes.contains(&t.id) || t.sync_lock
        })?;
    }
    Ok(room)
}

pub fn finalize(p: &mut Project, id: &str) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let mut c = p.tracks.clip_mut(ti, ci);
    match c.takes.as_ref().map(|t| t.list.len()) {
        None => Err(Error::invalid(format!("{id} is not a take selector"))),
        Some(1) => Err(Error::invalid(format!(
            "{id} has one take: nothing to finalize"
        ))),
        Some(_) => {
            c.takes = None;
            Ok(())
        }
    }
}

pub(crate) fn list_problem(c: &Clip) -> Option<String> {
    let takes = c.takes.as_ref()?;
    if !(1..=takes.list.len()).contains(&takes.current) {
        return Some(format!(
            "{}: take {} is not in its list",
            c.id, takes.current
        ));
    }
    if takes.length < 1 {
        return Some(format!("{}: the take selector has no length", c.id));
    }
    for (i, t) in takes.list.iter().enumerate() {
        let n = i + 1;
        match (&t.source, n == takes.current) {
            (Some(_), true) => {
                return Some(format!("{}: take {n} is in use and has frames", c.id));
            }
            (None, false) => return Some(format!("{}: take {n} has no frames", c.id)),
            (Some(_), false) | (None, true) => {}
        }
    }
    None
}

pub fn problem(p: &Project, c: &Clip) -> Option<String> {
    list_problem(c).or_else(|| {
        let list = c.takes.iter().flat_map(|t| &t.list).enumerate();
        let sources = list.filter_map(|(i, t)| Some((i + 1, t.source.as_ref()?)));
        (sources.map(|(n, s)| (n, fits(p, c, s))))
            .find_map(|(n, r)| Some(format!("{}: take {n}: {}", c.id, r.err()?)))
    })
}

pub fn kept(p: &mut Project, warnings: &mut Vec<String>) {
    let bad: Vec<(String, String)> = (p.tracks.every_clip())
        .filter_map(|c| problem(p, c).map(|e| (c.id.clone(), e)))
        .collect();
    for (id, e) in bad {
        if let Some(at) = p.tracks.find(&id) {
            p.tracks.edit(at).takes = None;
            warnings.push(format!("{id}: its other takes were dropped: {e}"));
        }
    }
}
