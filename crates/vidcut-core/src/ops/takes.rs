use super::{Edge, Source, check_source, lead_sound, locate, trim_across, trim_one};
use crate::error::{Error, Result};
use crate::model::{Clip, Project, Take, TakeSource, Takes};

fn selector(p: &Project, id: &str) -> Result<(usize, usize, Takes)> {
    let (ti, ci) = locate(p, id)?;
    let c = &p.tracks[ti].clips[ci];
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
    able(p, &p.tracks[ti].clips[ci])?;
    let c = &mut p.tracks[ti].clips[ci];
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

fn tried(c: &Clip, s: &TakeSource) -> Clip {
    let mut t = c.clone();
    s.clone().put(&mut t);
    t.duration = s.duration;
    t.speed = None;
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
    x.audio = match (&x.compound, sound.audio.clone()) {
        (Some(_), _) => None,
        (None, Some(a)) => Some(a),
        (None, None) => p.media(&x.media).map(|m| lead_sound(m, 0)),
    };
    x
}

fn fits(p: &Project, c: &Clip, s: &TakeSource) -> Result<bool> {
    let t = tried(c, s);
    let (picture, sound) = match (&s.compound, s.adjustment) {
        (_, true) => (true, false),
        (Some(cid), false) => {
            let k = p
                .compound(cid)
                .ok_or_else(|| Error::not_found(format!("no compound clip {cid}")))?;
            (k.has_picture(), k.has_sound())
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
    let t = tried(c, s);
    for id in heard_by {
        if let Some(x) = p.clip(&id) {
            check_source(p, &heard(p, x, &t))?;
        }
    }
    Ok(())
}

pub fn add(p: &mut Project, id: &str, src: &Source) -> Result<usize> {
    if src.generator.is_some() || src.adjustment {
        return Err(Error::invalid(
            "a take is media or a compound clip of the Media Pool",
        ));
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
    fits_all(p, &p.tracks[ti].clips[ci], &new)?;
    takes.list.push(Take { source: Some(new) });
    let n = takes.list.len();
    p.tracks[ti].clips[ci].takes = Some(takes);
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
        let mut x = heard(p, &p.tracks[ti].clips[ci], &c);
        x.source_in += offset;
        x.duration = p.tracks[ti].clips[ci].duration;
        p.tracks[ti].clips[ci] = x;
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
            trim_one(p, &x, Edge::Tail, by, Some(false))?;
        }
    }
    for x in std::iter::once(id.to_string()).chain(sounds(p, id)) {
        if let Some(c) = p.clip(&x) {
            check_source(p, c)?;
        }
    }
    let (ti, ci) = locate(p, id)?;
    let c = &mut p.tracks[ti].clips[ci];
    if let Some(t) = c.takes.as_mut() {
        t.shown = c.duration;
    }
    Ok(())
}

fn store(p: &mut Project, id: &str, takes: Takes) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    p.tracks[ti].clips[ci].takes = Some(takes);
    Ok(())
}

pub fn select(p: &mut Project, id: &str, n: usize) -> Result<()> {
    let (ti, ci, takes) = selector(p, id)?;
    numbered(&takes, n)?;
    if n == takes.current {
        return Ok(());
    }
    let mut c = p.tracks[ti].clips[ci].clone();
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
    new.put(&mut c);
    c.takes = Some(takes);
    p.tracks[ti].clips[ci] = c;
    follow(p, id, &offsets)?;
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
    let mut c = p.tracks[ti].clips[ci].clone();
    let mut takes = settled(&c, takes);
    if n == takes.current {
        let offsets = offsets(p, id);
        let was = c.source_in;
        c.walk(by);
        takes.out += c.source_in - was;
        c.takes = Some(takes);
        check_source(p, &c)?;
        p.tracks[ti].clips[ci] = c;
        follow(p, id, &offsets)?;
        return resize(p, id, p.clip(id).map_or(0, |c| c.duration), false);
    }
    let s = takes.list[n - 1]
        .source
        .clone()
        .expect("a take not in use has its frames");
    let mut t = tried(&c, &s);
    t.walk(by);
    check_source(p, &t)?;
    takes.list[n - 1].source = Some(TakeSource::of(&t, s.duration));
    store(p, id, takes)
}

pub fn set_ripple(p: &mut Project, id: &str, on: bool) -> Result<()> {
    let (ti, ci, takes) = selector(p, id)?;
    let c = p.tracks[ti].clips[ci].clone();
    let mut takes = settled(&c, takes);
    if takes.ripple == on {
        return store(p, id, takes);
    }
    takes.ripple = on;
    let len = match on {
        true => takes.frames(&c),
        false => takes.frames(&c).min(takes.length),
    };
    store(p, id, takes)?;
    resize(p, id, len, true)
}

pub fn finalize(p: &mut Project, id: &str) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let c = &mut p.tracks[ti].clips[ci];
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

pub fn problem(p: &Project, c: &Clip) -> Option<String> {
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
            (Some(s), false) => {
                if let Err(e) = fits(p, c, s) {
                    return Some(format!("{}: take {n}: {e}", c.id));
                }
            }
            (None, true) => {}
        }
    }
    None
}

pub fn kept(p: &mut Project, warnings: &mut Vec<String>) {
    let bad: Vec<(String, String)> = (p.tracks.iter().flat_map(|t| &t.clips))
        .filter_map(|c| problem(p, c).map(|e| (c.id.clone(), e)))
        .collect();
    for (id, e) in bad {
        if let Ok((ti, ci)) = locate(p, &id) {
            p.tracks[ti].clips[ci].takes = None;
            warnings.push(format!("{id}: its other takes were dropped: {e}"));
        }
    }
}
