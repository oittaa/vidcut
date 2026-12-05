use crate::error::{Error, Result};
use crate::model::{Insert, InsertEffect, Project, Track, TrackKind};
use crate::request::{NoiseReductionSet, ReverbSet};

pub const INSERTS_MOST: usize = 6;
pub const FORGOTTEN_DB: f64 = 120.0;

pub fn memory_secs(i: &Insert) -> f64 {
    match i {
        Insert::NoiseReduction(n) => crate::noise_reduction::memory_secs(n, FORGOTTEN_DB),
        Insert::Reverb(r) => crate::reverb::memory_secs(r, FORGOTTEN_DB),
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct InsertChange {
    pub on: Option<bool>,
    pub effect: Option<InsertEffect>,
    pub noise_reduction: Option<NoiseReductionSet>,
    pub reverb: Option<ReverbSet>,
}

fn sound_track<'a>(p: &'a mut Project, track: &str) -> Result<&'a mut Track> {
    let t = p
        .track_mut(track)
        .ok_or_else(|| Error::not_found(format!("no track {track}")))?;
    if t.kind != TrackKind::Audio {
        return Err(Error::invalid(format!(
            "{track} is a video track: it has no sound"
        )));
    }
    Ok(t)
}

fn place(t: &Track, n: usize) -> Result<usize> {
    match (1..=t.inserts.len()).contains(&n) {
        true => Ok(n - 1),
        false => Err(Error::not_found(format!("{} has no insert {n}", t.id))),
    }
}

fn slot(t: &Track, at: Option<usize>) -> Result<usize> {
    let len = t.inserts.len();
    match at {
        None => Ok(len),
        Some(n) if (1..=len + 1).contains(&n) => Ok(n - 1),
        Some(n) => Err(Error::invalid(format!(
            "an insert of {} takes a number from 1 to {}, not {n}",
            t.id,
            len + 1
        ))),
    }
}

fn room(t: &Track) -> Result<()> {
    match t.inserts.len() < INSERTS_MOST {
        true => Ok(()),
        false => Err(Error::invalid(format!(
            "{} has {INSERTS_MOST} inserts, the most a track has",
            t.id
        ))),
    }
}

fn fits(t: &Track, format: crate::model::TrackFormat, i: &Insert) -> Result<()> {
    let channels = format.channels();
    if matches!(i, Insert::Reverb(r) if r.on) && channels > crate::reverb::MOST_CHANNELS {
        return Err(Error::invalid(format!(
            "{} has {channels} channels: a Reverb takes 2 at most",
            t.id
        )));
    }
    Ok(())
}

pub fn checked(t: &Track, format: crate::model::TrackFormat, inserts: &[Insert]) -> Result<()> {
    if inserts.len() > INSERTS_MOST {
        return Err(Error::invalid(format!(
            "{} inserts: a track has {INSERTS_MOST} at most",
            inserts.len()
        )));
    }
    for i in inserts {
        if let Some(why) = i.problem() {
            return Err(Error::invalid(why));
        }
        fits(t, format, i)?;
    }
    Ok(())
}

pub fn problem(t: &Track) -> Option<String> {
    if t.inserts.len() > INSERTS_MOST {
        return Some(format!(
            "{} inserts, more than {INSERTS_MOST}",
            t.inserts.len()
        ));
    }
    t.inserts.iter().find_map(Insert::problem)
}

pub fn add(p: &mut Project, track: &str, effect: InsertEffect, at: Option<usize>) -> Result<()> {
    let t = sound_track(p, track)?;
    room(t)?;
    let k = slot(t, at)?;
    let insert = Insert::first(effect);
    fits(t, t.format, &insert)?;
    t.inserts.insert(k, insert);
    Ok(())
}

pub fn set(p: &mut Project, track: &str, n: usize, change: &InsertChange) -> Result<()> {
    let t = sound_track(p, track)?;
    let k = place(t, n)?;
    let start = match change.effect {
        Some(e) => Insert::first(e),
        None => t.inserts[k],
    };
    let mut next = match (start, &change.noise_reduction, &change.reverb) {
        (_, Some(_), Some(_)) => {
            return Err(Error::usage("give noise_reduction or reverb, not both"));
        }
        (Insert::NoiseReduction(old), Some(set), None) => {
            Insert::NoiseReduction(crate::noise_reduction::patched(Some(old), set)?)
        }
        (Insert::Reverb(old), None, Some(set)) => {
            Insert::Reverb(crate::reverb::patched(Some(old), set)?)
        }
        (Insert::Reverb(_), Some(_), None) => {
            return Err(Error::invalid(format!(
                "insert {n} of {track} is a Reverb: it takes no noise_reduction"
            )));
        }
        (Insert::NoiseReduction(_), None, Some(_)) => {
            return Err(Error::invalid(format!(
                "insert {n} of {track} is Noise Reduction: it takes no reverb"
            )));
        }
        (i, None, None) => i,
    };
    if let Some(on) = change.on {
        next = next.switched(on);
    }
    fits(t, t.format, &next)?;
    t.inserts[k] = next;
    Ok(())
}

pub fn remove(p: &mut Project, track: &str, n: usize) -> Result<()> {
    let t = sound_track(p, track)?;
    let k = place(t, n)?;
    t.inserts.remove(k);
    Ok(())
}

pub fn moved(
    p: &mut Project,
    track: &str,
    n: usize,
    (to_track, to): (Option<&str>, Option<usize>),
    copy: bool,
) -> Result<()> {
    let from = sound_track(p, track)?;
    let k = place(from, n)?;
    let insert = from.inserts[k];
    let dest = to_track.unwrap_or(track);
    if dest == track {
        match copy {
            true => {
                room(from)?;
                fits(from, from.format, &insert)?;
            }
            false => {
                from.inserts.remove(k);
            }
        }
        let at = slot(from, to)?;
        from.inserts.insert(at, insert);
        return Ok(());
    }
    let t = sound_track(p, dest)?;
    room(t)?;
    let at = slot(t, to)?;
    fits(t, t.format, &insert)?;
    t.inserts.insert(at, insert);
    if !copy {
        sound_track(p, track)?.inserts.remove(k);
    }
    Ok(())
}
