use super::speed::{has_keys, paced};
use super::{
    Later, Refit, Tail, by_end, check_source, linked, locate, main_index, tails_across, trim_tails,
};
use crate::error::{Error, Result};
use crate::model::{Clip, ElasticWave, Project};

pub(super) fn repace(
    p: &mut Project,
    ids: &[String],
    fit: Refit,
    edit: impl Fn(&Project, &Clip) -> Result<(Clip, String)>,
    keys: impl Fn(&Clip, &mut Clip),
) -> Result<()> {
    let group = |p: &Project, id: &str| -> Result<Vec<Clip>> {
        let Some(old) = speed_lead(p, id) else {
            return Ok(Vec::new());
        };
        let (new, how) = edit(p, &old)?;
        let range = |new: &Clip, c: &Clip| match fit {
            Refit::Keep => kept(new, c),
            _ => edges(&old, new, c),
        };
        let mut forms = forms(p, (&old, new), range, &keys, &how)?;
        if id != old.id
            && let Some(at) = forms.iter().position(|c| c.id == id)
        {
            let (start, end) = range(&forms[0], &forms[at]);
            let by = forms[at].start - start;
            forms[at].duration = end - start;
            for c in forms.iter_mut().filter(|c| paced(p, c)) {
                c.start += by;
            }
        }
        Ok(forms)
    };
    let tail = |p: &mut Project, id: &str| -> Result<Option<Tail>> {
        let mut own = group(p, id)?;
        let Some(at) = own.iter().position(|c| c.id == id) else {
            return Ok(None);
        };
        let mut form = own.remove(at);
        let (ti, ci) = locate(p, id)?;
        let was = p.tracks.at(ti).clips.at(ci).duration;
        let by = std::mem::replace(&mut form.duration, was) - was;
        *p.tracks.clip_mut(ti, ci) = form;
        Ok(Some(Tail {
            id: id.to_string(),
            by,
            gap: 0,
            own,
        }))
    };
    let ripples = matches!(fit, Refit::Ripple | Refit::RippleAcross);
    let leads = speed_leads(p, ids);
    let anchors = leads.iter().filter_map(|id| p.clip(id));
    let anchors: Vec<_> = anchors.map(|c| anchor(p, c, ripples).id.clone()).collect();
    let groups = by_end(p, &anchors)?;
    match fit {
        Refit::Keep | Refit::Overwrite => {
            for id in groups.iter().flatten() {
                for form in group(p, id)? {
                    over(p, form)?;
                }
            }
            Ok(())
        }
        Refit::Ripple => {
            let ids = groups.into_iter().flatten().collect();
            trim_tails(p, ids, Some(true), tail)
        }
        Refit::RippleAcross => {
            let mut later = Later::default();
            for group in groups {
                let tails = group.iter().filter_map(|id| tail(p, id).transpose());
                let tails = tails.collect::<Result<_>>()?;
                tails_across(p, tails, &mut later)?;
            }
            later.settle(p);
            Ok(())
        }
    }
}

fn speed_lead(p: &Project, id: &str) -> Option<Clip> {
    let own = p.clip(id)?;
    let ties = linked::with_ties(p, &[id.to_string()]);
    let mut all = ties.iter().filter_map(|id| p.clip(id));
    Some(all.find(|c| paced(p, c)).unwrap_or(own).clone())
}

pub(super) fn anchor<'a>(p: &'a Project, lead: &'a Clip, ripples: bool) -> &'a Clip {
    let main = p.tracks.at(main_index(p));
    let ties = match ripples && !lead.video {
        true => p.tied(&lead.id),
        false => Vec::new(),
    };
    ties.iter().find_map(|id| main.clip(id)).unwrap_or(lead)
}

pub(super) fn speed_leads(p: &Project, ids: &[String]) -> Vec<String> {
    let leads = linked::leads(p, ids);
    let lead = |id: String| speed_lead(p, &id).map_or(id, |c| c.id);
    leads.into_iter().map(lead).collect()
}

pub(super) fn kept(_: &Clip, c: &Clip) -> (i64, i64) {
    (c.start, c.end())
}

pub(super) fn forms(
    p: &Project,
    (old, new): (&Clip, Clip),
    range: impl Fn(&Clip, &Clip) -> (i64, i64),
    keys: impl Fn(&Clip, &mut Clip),
    how: &str,
) -> Result<Vec<Clip>> {
    let new = in_media(p, new, how)?;
    let mut forms = Vec::new();
    for id in p.tied(&old.id) {
        let Some(c) = p.clip(&id) else {
            continue;
        };
        forms.push(match paced(p, c) {
            true => {
                let n = beside((old, &new), c, range(&new, c));
                around(p, keyed(c, n, &keys), new.start, how)?
            }
            false => c.clone(),
        });
    }
    forms.insert(0, keyed(old, new, &keys));
    Ok(forms)
}

pub(super) fn over(p: &mut Project, form: Clip) -> Result<()> {
    let (ti, ci) = locate(p, &form.id)?;
    let track = p.tracks.at(ti).id.clone();
    p.tracks.clips_mut(ti).remove(ci);
    linked::put(p, &track, form);
    Ok(())
}

fn beside((old, new): (&Clip, &Clip), c: &Clip, (start, end): (i64, i64)) -> Clip {
    let mut n = c.clone();
    n.speed.clone_from(&new.speed);
    voiced(c, &mut n);
    let rest = c.phase + new.phase - old.phase;
    n.phase = rest - rest.floor();
    n.source_in = new.source_in + c.source_at(old.start) - old.source_in + rest.floor() as i64;
    n.start = new.start;
    n.move_head(start - new.start);
    n.duration = end - start;
    if n.unretimed() {
        n.source_in = c.source_in;
    }
    n
}

pub(super) fn voiced(c: &Clip, n: &mut Clip) {
    if has_keys(n)
        && !has_keys(c)
        && let Some(a) = n.audio.as_mut()
        && a.elastic_wave.is_off()
    {
        a.elastic_wave = ElasticWave::Voice;
    }
}

pub(super) fn edges(old: &Clip, new: &Clip, c: &Clip) -> (i64, i64) {
    let (head, tail) = (c.start - old.start, c.end() - old.end());
    let played = (played(old, old.start, head), played(old, old.end(), tail));
    let (first, last) = match backward(old) == backward(new) {
        true => played,
        false => (-played.1, -played.0),
    };
    let start = new.start + reach(new, new.start, first).unwrap_or(head);
    let end = new.end() + reach(new, new.end(), last).unwrap_or(tail);
    (start, end.max(start + 1))
}

pub(super) fn backward(c: &Clip) -> bool {
    match c.constant_speed() {
        Some(v) => v < 0.0,
        None => c.source_at(c.end() - 1) < c.source_at(c.start),
    }
}

fn played(c: &Clip, from: i64, by: i64) -> f64 {
    if c.is_frozen() {
        return by as f64;
    }
    let pace = c.pace();
    let from = pace.skip + from - c.start;
    let (a, b) = (from.min(from + by), from.max(from + by));
    let turns = pace
        .map
        .iter()
        .map(|s| s.at)
        .filter(|at| a < *at && *at < b);
    let mut at = pace.position(a as f64);
    let mut sum = 0.0;
    for u in turns.chain([b]) {
        let next = pace.position(u as f64);
        sum += (next - at).abs();
        at = next;
    }
    sum * by.signum() as f64
}

fn reach(c: &Clip, from: i64, frames: f64) -> Option<i64> {
    let way = if frames < 0.0 { -1 } else { 1 };
    let left = |k: i64| frames.abs() - played(c, from, way * k).abs();
    let hi = (0..42).map(|n| 1 << n).find(|&k| left(k) <= 0.0)?;
    let k = most(hi, |k| left(k) > 0.0);
    let k = if left(k) > -left(k + 1) { k + 1 } else { k };
    Some(way * k)
}

fn most(hi: i64, fits: impl Fn(i64) -> bool) -> i64 {
    let (mut lo, mut hi) = (0, hi);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        match fits(mid) {
            true => lo = mid,
            false => hi = mid,
        }
    }
    lo
}

pub(super) fn in_media(p: &Project, n: Clip, how: &str) -> Result<Clip> {
    let at = n.start;
    around(p, n, at, how)
}

fn around(p: &Project, mut n: Clip, at: i64, how: &str) -> Result<Clip> {
    if check_source(p, &n).is_ok() {
        return Ok(n);
    }
    let (start, end) = (n.start, n.end().max(n.start + 1));
    let at = at.clamp(start, end - 1);
    let fits = |a: i64, b: i64| {
        let mut x = n.clone();
        x.move_head(a - start);
        x.duration = b - a;
        check_source(p, &x).is_ok()
    };
    if !fits(at, at + 1) {
        return Err(Error::invalid(format!(
            "{} has no media to play {how}",
            n.id
        )));
    }
    let first = at - most(at - start + 1, |k| fits(at - k, at + 1));
    let last = at + 1 + most(end - at, |k| fits(first, at + 1 + k));
    n.move_head(first - start);
    n.duration = last - first;
    Ok(n)
}

pub(super) fn keyed(c: &Clip, mut n: Clip, keys: impl Fn(&Clip, &mut Clip)) -> Clip {
    let start = std::mem::replace(&mut n.start, c.start);
    let lists = n.audio.as_ref().map(|a| {
        (
            crate::keyframes::retimed(&a.gain_keys, c, &n),
            crate::keyframes::retimed(&a.pan_keys, c, &n),
        )
    });
    if let (Some(a), Some((gain, pan))) = (n.audio.as_mut(), lists) {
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
    n.start = start;
    keys(c, &mut n);
    n
}
