use super::speed::has_keys;
use super::{Later, Refit, Tail, by_end, linked, tails_across, trim_tails};
use vidcut_project::error::{Error, Result};
use vidcut_project::lookup::speed::{anchor, paced, speed_lead, speed_leads};
use vidcut_project::lookup::{check_trimmed, locate};
use vidcut_project::model::SheetId;
use vidcut_project::model::{Clip, ClipId, ElasticWave, Project, Timed};
use vidcut_project::renumber::Moved;

pub(super) fn repace(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    fit: Refit,
    edit: impl Fn(&Project, Timed<&Clip>) -> Result<(Timed, String)>,
    keys: impl Fn(Timed<&Clip>, &mut Timed),
) -> Result<()> {
    let group = |p: &Project, id: ClipId| -> Result<Vec<Timed>> {
        let Some(old) = speed_lead(p, sheet_id, id) else {
            return Ok(Vec::new());
        };
        let (new, how) = edit(p, old.view())?;
        let range = |new: Timed<&Clip>, c: Timed<&Clip>| match fit {
            Refit::Keep => kept(new, c),
            _ => edges(old.view(), new, c),
        };
        let mut forms = forms(p, sheet_id, (old.view(), new), range, &keys, &how)?;
        if id != old.id
            && let Some(at) = forms.iter().position(|c| c.id == id)
        {
            let (start, end) = range(forms[0].view(), forms[at].view());
            let by = forms[at].start - start;
            forms[at].duration = end - start;
            for c in forms.iter_mut().filter(|c| paced(p, c)) {
                c.start += by;
            }
        }
        Ok(forms)
    };
    let tail = |p: &mut Project, id: ClipId| -> Result<Option<Tail>> {
        let mut own = group(p, id)?;
        let Some(at) = own.iter().position(|c| c.id == id) else {
            return Ok(None);
        };
        let mut form = own.remove(at);
        let (ti, ci) = locate(p, sheet_id, id)?;
        let orig = p.tracks(sheet_id).at(ti).clips.at(ci).clip.clone();
        let was = orig.duration;
        let by = std::mem::replace(&mut form.duration, was) - was;
        p.tracks_mut(sheet_id).clip_mut(ti, ci).set(form);
        Ok(Some(Tail {
            id,
            by,
            gap: 0,
            own,
            was: Some(orig),
        }))
    };
    let ripples = matches!(fit, Refit::Ripple | Refit::RippleAcross);
    let leads = speed_leads(p, sheet_id, ids);
    let anchors = leads.iter().filter_map(|&id| p.clip(sheet_id, id));
    let anchors: Vec<_> = anchors
        .map(|c| anchor(p, sheet_id, c, ripples).id)
        .collect();
    let groups = by_end(p, sheet_id, &anchors)?;
    match fit {
        Refit::Keep | Refit::Overwrite => {
            for &id in groups.iter().flatten() {
                for form in group(p, id)? {
                    over(p, sheet_id, form)?;
                }
            }
            Ok(())
        }
        Refit::Ripple => {
            let ids = groups.into_iter().flatten().collect();
            trim_tails(p, sheet_id, ids, Some(true), tail)
        }
        Refit::RippleAcross => {
            let mut later = Later::default();
            for group in groups {
                let tails = group.iter().filter_map(|&id| tail(p, id).transpose());
                let tails = tails.collect::<Result<_>>()?;
                tails_across(p, sheet_id, tails, &mut later)?;
            }
            later.settle(p, sheet_id);
            Ok(())
        }
    }
}

pub(super) fn kept(_: Timed<&Clip>, c: Timed<&Clip>) -> (i64, i64) {
    (c.start, c.end())
}

pub(super) fn forms(
    p: &Project,
    sheet_id: &SheetId,
    (old, new): (Timed<&Clip>, Timed),
    range: impl Fn(Timed<&Clip>, Timed<&Clip>) -> (i64, i64),
    keys: impl Fn(Timed<&Clip>, &mut Timed),
    how: &str,
) -> Result<Vec<Timed>> {
    let new = in_media(p, &old, new, how)?;
    let mut forms = Vec::new();
    for id in p.tied(sheet_id, old.id) {
        let Some(c) = p.clip(sheet_id, id) else {
            continue;
        };
        forms.push(match paced(p, &c) {
            true => {
                let n = beside((old, new.view()), c, range(new.view(), c));
                around(p, &c, keyed(c, n, &keys), new.start, how)?
            }
            false => c.cloned(),
        });
    }
    forms.insert(0, keyed(old, new, &keys));
    Ok(forms)
}

pub(super) fn over(p: &mut Project, sheet_id: &SheetId, form: Timed) -> Result<()> {
    let (ti, ci) = locate(p, sheet_id, form.id)?;
    let track = p.tracks(sheet_id).at(ti).id;
    p.tracks_mut(sheet_id).clips_mut(ti).remove(ci);
    linked::put(p, sheet_id, track, form);
    Ok(())
}

fn beside(
    (old, new): (Timed<&Clip>, Timed<&Clip>),
    c: Timed<&Clip>,
    (start, end): (i64, i64),
) -> Timed {
    let mut n = c.cloned();
    n.speed.clone_from(&new.speed);
    voiced(&c, &mut n);
    n.set_source_pos(c.sound_at(old.start as f64) + new.source_pos() - old.source_pos());
    n.start = new.start;
    n.move_head(start - new.start);
    n.duration = end - start;
    if n.unretimed() {
        n.source_in = c.source_in;
        n.phase = c.phase;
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

pub(super) fn edges(old: Timed<&Clip>, new: Timed<&Clip>, c: Timed<&Clip>) -> (i64, i64) {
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

pub(super) fn backward(c: Timed<&Clip>) -> bool {
    match c.constant_speed() {
        Some(v) => v < 0.0,
        None => c.source_at(c.end() - 1) < c.source_at(c.start),
    }
}

fn played(c: Timed<&Clip>, from: i64, by: i64) -> f64 {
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

fn reach(c: Timed<&Clip>, from: i64, frames: f64) -> Option<i64> {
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

pub(super) fn in_media(p: &Project, old: &Clip, n: Timed, how: &str) -> Result<Timed> {
    let at = n.start;
    around(p, old, n, at, how)
}

fn around(p: &Project, old: &Clip, mut n: Timed, at: i64, how: &str) -> Result<Timed> {
    p.hold_inside(&mut n);
    if check_trimmed(p, old, &n).is_ok() {
        return Ok(n);
    }
    let (start, end) = (n.start, n.end().max(n.start + 1));
    let at = at.clamp(start, end - 1);
    let fits = |a: i64, b: i64| {
        let mut x = n.clone();
        x.move_head(a - start);
        x.duration = b - a;
        check_trimmed(p, old, &x).is_ok()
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

pub(super) fn keyed(
    c: Timed<&Clip>,
    mut n: Timed,
    keys: impl Fn(Timed<&Clip>, &mut Timed),
) -> Timed {
    let start = std::mem::replace(&mut n.start, c.start);
    let moved = Moved::between(c, n.view());
    n.renumber(&moved);
    n.start = start;
    keys(c, &mut n);
    n
}
