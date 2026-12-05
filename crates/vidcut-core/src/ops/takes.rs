use super::{Edge, Source, check_source, locate, trim_one};
use crate::error::{Error, Result};
use crate::model::{Clip, Project, Take, TakeSource, Takes};

fn selector(p: &Project, id: &str) -> Result<(usize, usize, Takes)> {
    let (ti, ci) = locate(p, id)?;
    let takes = p.tracks[ti].clips[ci]
        .takes
        .clone()
        .ok_or_else(|| Error::invalid(format!("{id} is not a take selector")))?;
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

pub fn able(c: &Clip) -> Result<()> {
    if c.is_generator() {
        return Err(Error::invalid(format!(
            "{} is a title, a generator or an adjustment clip: it takes no takes",
            c.id
        )));
    }
    if c.angle.is_some() {
        return Err(Error::invalid(format!(
            "{} shows an angle of a multicam clip: it takes no takes",
            c.id
        )));
    }
    Ok(())
}

pub fn create(p: &mut Project, id: &str) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let c = &mut p.tracks[ti].clips[ci];
    able(c)?;
    if c.takes.is_some() {
        return Err(Error::invalid(format!("{id} is a take selector already")));
    }
    c.takes = Some(Takes {
        list: vec![Take { source: None }],
        current: 1,
        ripple: false,
    });
    Ok(())
}

fn fits(p: &Project, c: &Clip, s: &TakeSource) -> Result<()> {
    let mut tried = c.clone();
    s.clone().put(&mut tried);
    if let Some(cid) = &s.compound {
        let k = p
            .compound(cid)
            .ok_or_else(|| Error::not_found(format!("no compound clip {cid}")))?;
        let has = match c.video {
            true => k.has_picture(),
            false => k.has_sound(),
        };
        if !has {
            return Err(Error::invalid(format!(
                "{} has no {}",
                k.name,
                if c.video { "picture" } else { "sound" }
            )));
        }
        return check_source(p, &tried);
    }
    let m = p
        .media(&s.media)
        .ok_or_else(|| Error::not_found(format!("no media {}", s.media)))?;
    let has = match (c.video, &c.audio) {
        (true, _) => m.info.video.is_some(),
        (false, Some(a)) => m.info.audio.len() > a.stream as usize,
        (false, None) => !m.info.audio.is_empty(),
    };
    if !has {
        return Err(Error::invalid(format!(
            "{} has no {}",
            m.name,
            if c.video {
                "picture"
            } else {
                "sound stream for this clip"
            }
        )));
    }
    check_source(p, &tried)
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
    let new = TakeSource {
        media: src.media.clone(),
        compound: src.compound.clone(),
        source_in: a,
        phase: src.phase,
        duration: b - a,
    };
    fits(p, &p.tracks[ti].clips[ci], &new)?;
    takes.list.push(Take { source: Some(new) });
    let n = takes.list.len();
    p.tracks[ti].clips[ci].takes = Some(takes);
    select(p, id, n)?;
    Ok(n)
}

pub fn select(p: &mut Project, id: &str, n: usize) -> Result<()> {
    let (ti, ci, mut takes) = selector(p, id)?;
    numbered(&takes, n)?;
    if n == takes.current {
        return Ok(());
    }
    let mut c = p.tracks[ti].clips[ci].clone();
    let new = takes.list[n - 1]
        .source
        .take()
        .ok_or_else(|| Error::invalid(format!("take {n} of {id} has no frames")))?;
    let old = TakeSource::of(&c);
    let by = new.duration - old.duration;
    takes.list[takes.current - 1].source = Some(old);
    takes.current = n;
    let ripple = takes.ripple;
    let was = c.duration;
    new.put(&mut c);
    c.duration = was;
    c.takes = Some(takes);
    p.tracks[ti].clips[ci] = c;
    trim_one(p, id, Edge::Tail, by, Some(ripple))
}

pub fn remove(p: &mut Project, id: &str, n: usize) -> Result<()> {
    let (ti, ci, mut takes) = selector(p, id)?;
    numbered(&takes, n)?;
    if n == takes.current {
        return Err(Error::invalid(format!(
            "take {n} is in use: use another take first"
        )));
    }
    takes.list.remove(n - 1);
    if takes.current > n {
        takes.current -= 1;
    }
    p.tracks[ti].clips[ci].takes = Some(takes);
    Ok(())
}

pub fn slip(p: &mut Project, id: &str, n: usize, by: i64) -> Result<()> {
    let (ti, ci, mut takes) = selector(p, id)?;
    numbered(&takes, n)?;
    let mut c = p.tracks[ti].clips[ci].clone();
    if n == takes.current {
        c.walk(by);
        check_source(p, &c)?;
        p.tracks[ti].clips[ci] = c;
        return Ok(());
    }
    let s = takes.list[n - 1]
        .source
        .clone()
        .expect("a take not in use has its frames");
    s.put(&mut c);
    c.walk(by);
    check_source(p, &c)?;
    takes.list[n - 1].source = Some(TakeSource::of(&c));
    p.tracks[ti].clips[ci].takes = Some(takes);
    Ok(())
}

pub fn set_ripple(p: &mut Project, id: &str, on: bool) -> Result<()> {
    let (ti, ci, mut takes) = selector(p, id)?;
    takes.ripple = on;
    p.tracks[ti].clips[ci].takes = Some(takes);
    Ok(())
}

pub fn finalize(p: &mut Project, id: &str) -> Result<()> {
    let (ti, ci, _) = selector(p, id)?;
    p.tracks[ti].clips[ci].takes = None;
    Ok(())
}

pub fn problem(p: &Project, c: &Clip) -> Option<String> {
    let takes = c.takes.as_ref()?;
    if !(1..=takes.list.len()).contains(&takes.current) {
        return Some(format!(
            "{}: take {} is not in its list",
            c.id, takes.current
        ));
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
