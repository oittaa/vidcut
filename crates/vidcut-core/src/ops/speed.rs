use std::collections::{HashMap, HashSet};

use super::keyframes::{Pick, picked_as};
use super::{
    Edge, Later, Refit, change_speed, check_source, clear_range, fitting, group_with_links,
    grouped_by_end, linked, plain_speed_edit, repaced, retimed, split_clip, stretch_clip_keys,
    tails_across, trim_tails,
};
use crate::error::{Error, Result};
use crate::model::{Clip, Ease, ElasticWave, Media, Project, Section, Speed};
use crate::render::source_frame;
use crate::request::{KeyTiming, PasteKeyTiming};

fn clip_of(p: &Project, id: &str) -> Result<Clip> {
    let c = p
        .clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if !c.takes_speed() {
        return Err(Error::invalid(format!(
            "{id} has no source media: it has no speed keyframes"
        )));
    }
    if p.media(&c.media).is_some_and(Media::is_still) {
        return Err(Error::invalid(format!(
            "{id} is a still: it has no speed keyframes"
        )));
    }
    Ok(c.clone())
}

fn under(p: &Project, id: &str, t: i64) -> Result<Clip> {
    let c = clip_of(p, id)?;
    if !(c.start..c.end()).contains(&t) {
        return Err(Error::invalid(format!(
            "{id} isn't under {}",
            p.timecode(t)
        )));
    }
    Ok(c)
}

pub(super) fn latest(p: &Project, ids: &[String]) -> (Vec<String>, HashMap<String, Vec<String>>) {
    let parts = linked::parts(p, ids);
    let mut rest: HashMap<String, Vec<String>> = HashMap::new();
    for (id, lead) in parts.rest {
        rest.entry(lead).or_default().push(id);
    }
    let mut leads = parts.leads;
    leads.sort_by_key(|lead| std::cmp::Reverse(p.clip(lead).map_or(0, |c| c.start)));
    (leads, rest)
}

fn latest_first(p: &Project, ids: &[String]) -> Vec<(String, bool)> {
    let (leads, mut rest) = latest(p, ids);
    let mut list = Vec::new();
    for lead in leads {
        let rest = rest.remove(&lead).unwrap_or_default();
        list.extend(rest.into_iter().map(|id| (id, false)));
        list.push((lead, true));
    }
    list
}

fn sections(c: &Clip) -> (Vec<Section>, i64) {
    match &c.speed {
        Some(s) => {
            let mut map = s.sections.to_vec();
            if let [one] = map.as_mut_slice()
                && one.speed < 0.0
            {
                one.from += one.speed;
            }
            (map, s.skip)
        }
        None => (Speed::constant(1.0).sections.to_vec(), c.source_in),
    }
}

fn offset(c: &Clip) -> i64 {
    match &c.speed {
        Some(_) => c.source_in - c.pace().shown(),
        None => 0,
    }
}

fn index(map: &[Section], u: i64) -> usize {
    map.partition_point(|s| s.at <= u).saturating_sub(1)
}

fn pos(s: &Section, u: i64) -> f64 {
    s.from + (u - s.at) as f64 * s.speed
}

fn split(map: &mut Vec<Section>, u: i64) -> usize {
    let i = index(map, u);
    let s = map[i];
    let cut = Section {
        at: u,
        from: pos(&s, u),
        speed: s.speed,
        ease: None,
    };
    if i == 0 && u <= s.at {
        map[0] = Section {
            at: u - 1,
            from: pos(&s, u - 1),
            speed: s.speed,
            ease: None,
        };
        map.insert(1, cut);
        return 1;
    }
    if s.at == u {
        return i;
    }
    map.insert(i + 1, cut);
    i + 1
}

fn with(c: &Clip, mut map: Vec<Section>, skip: i64) -> Clip {
    if let [one] = map.as_mut_slice()
        && one.speed < 0.0
    {
        one.from -= one.speed;
    }
    let mut n = c.clone();
    let speed = Speed {
        sections: map.into(),
        skip,
        effect: None,
    };
    if !c.unretimed() {
        n.source_in = offset(c) + crate::render::Pace::mapped(speed.sections.clone(), skip).shown();
    }
    n.speed = (speed.scalar() != Some(1.0)).then_some(speed);
    if has_keys(&n)
        && !has_keys(c)
        && let Some(a) = n.audio.as_mut()
        && a.elastic_wave.is_off()
    {
        a.elastic_wave = ElasticWave::Voice;
    }
    n
}

fn has_keys(c: &Clip) -> bool {
    c.speed.as_ref().is_some_and(|s| s.sections.len() > 1)
}

fn takes_keyframe(p: &Project, id: &str, t: i64) -> Result<Clip> {
    let c = under(p, id, t)?;
    let tc = p.timecode(t);
    if t == c.start {
        return Err(Error::invalid(format!(
            "{id} starts at {tc}: a speed keyframe goes after its first frame"
        )));
    }
    let (map, skip) = sections(&c);
    let u = skip + t - c.start;
    if map.iter().skip(1).any(|s| s.at == u) {
        return Err(Error::invalid(format!(
            "{id} already has a speed keyframe at {tc}"
        )));
    }
    Ok(c)
}

pub fn add_keyframe(p: &mut Project, ids: &[String], t: i64) -> Result<Vec<(String, i64)>> {
    let ids = &linked::with_ties(p, ids);
    let mut why = None;
    let mut targets = Vec::new();
    for id in ids {
        match takes_keyframe(p, id, t) {
            Ok(c) => targets.push(c),
            Err(e) => {
                why.get_or_insert(e);
            }
        }
    }
    if targets.is_empty() {
        return Err(why.unwrap_or_else(|| Error::invalid("no clips")));
    }
    let mut out = Vec::new();
    for c in targets {
        let (mut map, skip) = sections(&c);
        let u = skip + t - c.start;
        split(&mut map, u);
        let n = with(&c, map, skip);
        retimed(
            p,
            &c,
            n,
            c.duration,
            Refit::Keep,
            "with this speed keyframe",
        )?;
        out.push((c.id, u));
    }
    Ok(out)
}

fn merge(map: &mut Vec<Section>, i: usize, end: i64) {
    let (a, b) = (map[i - 1], map[i]);
    let (to, at) = match map.get(i + 1) {
        Some(n) => (n.at, n.from),
        None => (end, pos(&b, end)),
    };
    if to > a.at {
        map[i - 1].speed = (at - a.from) / (to - a.at) as f64;
    }
    map.remove(i);
}

pub fn remove_keyframes(p: &mut Project, ids: &[String], pick: &Pick) -> Result<()> {
    for id in &linked::with_ties(p, ids) {
        let c = clip_of(p, id)?;
        let keys = c.speed.as_ref().map(Speed::keyframes).unwrap_or_default();
        if keys.is_empty() {
            return Err(Error::invalid(format!("{id} has no speed keyframes")));
        }
        let chosen = picked_as(&c, &keys, pick, "speed")?;
        let (mut map, skip) = sections(&c);
        let end = skip + c.duration;
        for i in (1..map.len()).rev() {
            if chosen.contains(&map[i].at) {
                merge(&mut map, i, end);
            }
        }
        let n = with(&c, map, skip);
        retimed(
            p,
            &c,
            n,
            c.duration,
            Refit::Keep,
            "without these speed keyframes",
        )?;
    }
    Ok(())
}

fn freeze_from(p: &mut Project, c: &Clip, t: i64) -> Result<()> {
    let part = split_clip(p, &c.id, &[t])?
        .pop()
        .unwrap_or_else(|| c.id.clone());
    change_speed(
        p,
        &[part],
        0.0,
        (Refit::Keep, Some(t.min(c.end() - 1))),
        KeyTiming::Maintain,
    )
}

fn section_speed_edit(
    p: &Project,
    c: &Clip,
    t: i64,
    speed: f64,
    fit: Refit,
) -> Result<(Clip, i64, String)> {
    if !speed.is_finite() || !Speed::RANGE.contains(&speed) {
        return Err(Error::invalid(format!(
            "speed {speed} isn't 0.01% to 100000% forward: a section between speed \
             keyframes plays forward, and speed.freeze makes a freeze frame"
        )));
    }
    let (mut map, skip) = sections(c);
    let end = skip + c.duration;
    let u = skip + t - c.start;
    let i = index(&map, u);
    let s = map[i];
    if s.speed <= 0.0 {
        let what = if s.speed == 0.0 {
            "a freeze frame"
        } else {
            "backward"
        };
        return Err(Error::invalid(format!(
            "the section of {} under {} is {what}: only a forward section takes a speed",
            c.id,
            p.timecode(t)
        )));
    }
    let last = &map[index(&map, end - 1)];
    let shown_end = (source_frame(pos(last, end - 1)) + 1) as f64;
    let inside = map.get(i + 1).is_none_or(|n| n.at >= end);
    let (span, old) = match map.get(i + 1) {
        Some(n) => (n.from - s.from, n.at - s.at),
        None => (shown_end - s.from, end - s.at),
    };
    let frames = ((span / speed) - 1e-9).ceil().max(1.0) as i64;
    let d = frames - old;
    map[i].speed = speed;
    for x in &mut map[i + 1..] {
        x.at += d;
    }
    let new_end = if inside {
        s.at + (((shown_end - s.from) / speed) - 1e-9).ceil() as i64
    } else {
        end + d
    };
    let want = if fit == Refit::Keep {
        c.duration
    } else {
        new_end - skip
    };
    let n = with(c, map, skip);
    Ok((n, want, format!("at {}%", Speed::percent(speed))))
}

pub fn set(p: &mut Project, ids: &[String], t: i64, speed: f64, fit: Refit) -> Result<()> {
    if fit == Refit::RippleAcross {
        let mut later = Later::default();
        for group in grouped_by_end(p, ids)? {
            let mut trims = Vec::new();
            let mut freezes = Vec::new();
            for (id, lead) in group_with_links(p, &group) {
                let c = clip_of(p, &id)?;
                let plain = c.speed.as_ref().is_none_or(|s| s.sections.len() < 2);
                if plain && Speed::freezes(speed) && t >= c.start {
                    if lead {
                        freezes.push(c);
                    }
                    continue;
                }
                let c = under(p, &id, t)?;
                let (n, want, how) = if plain {
                    if !speed.is_finite() || (speed != 0.0 && !Speed::RANGE.contains(&speed.abs()))
                    {
                        return Err(Error::invalid(format!(
                            "speed {speed} isn't 0 (a freeze frame) or 0.01% to 100000% either \
                             way: speed.set also makes a freeze frame from a forward speed under \
                             0.01%"
                        )));
                    }
                    plain_speed_edit(&c, speed, fit, Some(t))
                } else {
                    section_speed_edit(p, &c, t, speed, fit)?
                };
                let lo = repaced(p, &c, n, want, &how)?;
                if lead && lo != c.duration {
                    trims.push((id, lo - c.duration));
                }
            }
            tails_across(p, &trims, &mut later)?;
            if !freezes.is_empty() {
                later.settle(p);
            }
            for c in freezes {
                freeze_from(p, &c, t)?;
            }
        }
        later.settle(p);
        return Ok(());
    }
    for (id, lead) in latest_first(p, ids) {
        let c = clip_of(p, &id)?;
        let plain = c.speed.as_ref().is_none_or(|s| s.sections.len() < 2);
        if plain && !lead {
            continue;
        }
        if plain && Speed::freezes(speed) && t >= c.start {
            freeze_from(p, &c, t)?;
            continue;
        }
        let c = under(p, &id, t)?;
        if plain {
            change_speed(
                p,
                std::slice::from_ref(&id),
                speed,
                (fit, Some(t)),
                KeyTiming::Maintain,
            )?;
            continue;
        }
        let (n, want, how) = section_speed_edit(p, &c, t, speed, fit)?;
        if lead {
            retimed(p, &c, n, want, fit, &how)?;
        } else {
            repaced(p, &c, n, want, &how)?;
        }
    }
    Ok(())
}

fn freeze_edit(c: &Clip, t: i64, hold: i64, ripple_on: bool) -> (Clip, i64) {
    let (mut map, skip) = sections(c);
    let u = skip + t - c.start;
    let i = split(&mut map, u);
    let s = map[i];
    map[i] = Section {
        at: u,
        from: s.from,
        speed: 0.0,
        ease: s.ease,
    };
    map.insert(
        i + 1,
        Section {
            at: u + hold,
            ease: None,
            ..s
        },
    );
    for x in &mut map[i + 2..] {
        x.at += hold;
    }
    let want = if ripple_on {
        c.duration + hold
    } else {
        c.duration
    };
    (with(c, map, skip), want)
}

pub fn freeze(
    p: &mut Project,
    ids: &[String],
    t: i64,
    ripple: Option<bool>,
    across: bool,
) -> Result<()> {
    let fit = Refit::of(p, ripple, across);
    let ripple_on = fit != Refit::Keep;
    let hold = (2.0 * p.fps().as_f64()).round() as i64;
    if fit == Refit::RippleAcross {
        let mut later = Later::default();
        for group in grouped_by_end(p, ids)? {
            let mut trims = Vec::new();
            for (id, lead) in group_with_links(p, &group) {
                let c = under(p, &id, t)?;
                let (n, want) = freeze_edit(&c, t, hold, ripple_on);
                let lo = repaced(p, &c, n, want, "with a freeze frame")?;
                if lead && lo != c.duration {
                    trims.push((id, lo - c.duration));
                }
            }
            tails_across(p, &trims, &mut later)?;
        }
        later.settle(p);
        return Ok(());
    }
    for (id, lead) in latest_first(p, ids) {
        let c = under(p, &id, t)?;
        let (n, want) = freeze_edit(&c, t, hold, ripple_on);
        if lead {
            retimed(p, &c, n, want, fit, "with a freeze frame")?;
        } else {
            repaced(p, &c, n, want, "with a freeze frame")?;
        }
    }
    Ok(())
}

pub fn reverse(p: &mut Project, ids: &[String], t: i64, backward: bool) -> Result<()> {
    for id in &linked::with_ties(p, ids) {
        let c = under(p, id, t)?;
        let v = c.speed_at(t);
        if v == 0.0 {
            return Err(Error::invalid(format!(
                "the section of {id} under {} is a freeze frame: it has no direction",
                p.timecode(t)
            )));
        }
        if (v < 0.0) == backward {
            continue;
        }
        if c.speed.as_ref().is_none_or(|s| s.sections.len() < 2) {
            change_speed(
                p,
                std::slice::from_ref(id),
                -v,
                (Refit::Keep, Some(t)),
                KeyTiming::Maintain,
            )?;
            continue;
        }
        let (mut map, skip) = sections(&c);
        let i = index(&map, skip + t - c.start);
        let s = map[i];
        let w = -s.speed;
        match map.get(i + 1).copied() {
            Some(n) if i == 0 => map[0].from = n.from - (n.at - s.at) as f64 * w,
            Some(n) => {
                let shift = s.from + (n.at - s.at) as f64 * w - n.from;
                for x in &mut map[i + 1..] {
                    x.from += shift;
                }
            }
            None => {}
        }
        map[i].speed = w;
        let n = with(&c, map, skip);
        let how = if backward { "backward" } else { "forward" };
        if check_source(p, &n).is_err() {
            return Err(Error::invalid(format!(
                "{id} has no media to play this section {how}: the turn needs frames \
                 the media doesn't have"
            )));
        }
        retimed(p, &c, n, c.duration, Refit::Keep, how)?;
    }
    Ok(())
}

fn takes(map: &[Section], i: usize) -> bool {
    i > 0 && i < map.len()
}

fn sides(ease: Ease) -> (bool, bool) {
    match ease {
        Ease::Linear => (false, false),
        Ease::EaseIn => (true, false),
        Ease::EaseOut => (false, true),
        Ease::EaseInOut => (true, true),
    }
}

pub fn section_eases(c: &Clip, t: i64) -> Option<(Ease, Vec<Ease>)> {
    let speed = c.speed.as_ref().filter(|s| s.sections.len() > 1)?;
    let map = &speed.sections;
    let i = index(map, speed.skip + t - c.start);
    let on = |j: usize| takes(map, j) && map[j].ease.is_some();
    let now = Ease::ALL
        .into_iter()
        .find(|&e| sides(e) == (on(i), on(i + 1)))?;
    let options = Ease::ALL
        .into_iter()
        .filter(|&e| {
            let (start, end) = sides(e);
            (!start || takes(map, i)) && (!end || takes(map, i + 1))
        })
        .collect();
    Some((now, options))
}

pub fn key_ease(c: &Clip, frame: i64) -> Option<Ease> {
    let map = &c.speed.as_ref()?.sections;
    let i = map.iter().position(|s| s.at == frame).filter(|&i| i > 0)?;
    Some(if map[i].ease.is_some() {
        Ease::EaseInOut
    } else {
        Ease::Linear
    })
}

fn eased(p: &Project, map: &mut [Section], i: usize, on: bool, [start, end]: [i64; 2]) {
    let h = p.fps().as_f64() / 6.0;
    let at = map[i].at;
    let a = if at > start {
        (-h).max((start - at) as f64)
    } else {
        -h
    };
    let c = if end > at {
        h.min((end - at) as f64)
    } else {
        h
    };
    map[i].ease = if on {
        map[i].ease.or(Some([a, c]))
    } else {
        None
    };
}

fn keyed(c: &Clip) -> Result<()> {
    if !has_keys(c) {
        return Err(Error::invalid(format!("{} has no speed keyframes", c.id)));
    }
    Ok(())
}

pub fn ease(p: &mut Project, ids: &[String], t: i64, ease: Ease) -> Result<()> {
    let (first, last) = sides(ease);
    for id in &linked::with_ties(p, ids) {
        let c = under(p, id, t)?;
        keyed(&c)?;
        let (mut map, skip) = sections(&c);
        let i = index(&map, skip + t - c.start);
        let tc = p.timecode(t);
        if first && i == 0 {
            return Err(Error::invalid(format!(
                "the section of {id} under {tc} has no speed keyframe at its start"
            )));
        }
        if last && i + 1 == map.len() {
            return Err(Error::invalid(format!(
                "the section of {id} under {tc} has no speed keyframe at its end"
            )));
        }
        let edges = [skip, skip + c.duration];
        if i > 0 {
            eased(p, &mut map, i, first, edges);
        }
        if i + 1 < map.len() {
            eased(p, &mut map, i + 1, last, edges);
        }
        let n = with(&c, map, skip);
        retimed(p, &c, n, c.duration, Refit::Keep, "with this ease")?;
    }
    Ok(())
}

pub fn ease_keyframes(p: &mut Project, ids: &[String], pick: &Pick, ease: Ease) -> Result<()> {
    let on = match ease {
        Ease::Linear => false,
        Ease::EaseInOut => true,
        Ease::EaseIn | Ease::EaseOut => {
            return Err(Error::invalid(
                "a speed keyframe takes `linear` or `ease_in_out`: speed.ease eases one side \
                 of a section",
            ));
        }
    };
    for id in &linked::with_ties(p, ids) {
        let c = clip_of(p, id)?;
        keyed(&c)?;
        let keys = c.speed.as_ref().map(Speed::keyframes).unwrap_or_default();
        let chosen = picked_as(&c, &keys, pick, "speed")?;
        let (mut map, skip) = sections(&c);
        let edges = [skip, skip + c.duration];
        for i in 1..map.len() {
            if chosen.contains(&map[i].at) {
                eased(p, &mut map, i, on, edges);
            }
        }
        let n = with(&c, map, skip);
        retimed(p, &c, n, c.duration, Refit::Keep, "with this ease")?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grip {
    Head,
    Tail,
    Key(usize),
}

fn clipped(mut map: Vec<Section>, skip: i64, end: i64) -> Vec<Section> {
    let first = map.partition_point(|s| s.at < skip).saturating_sub(1);
    map.drain(..first);
    map[0].ease = None;
    let n = 1 + map[1..].iter().take_while(|s| s.at <= end).count();
    map.truncate(n);
    map
}

fn grip(p: &Project, id: &str, t: i64, to: i64) -> Result<(Clip, Grip)> {
    let c = clip_of(p, id)?;
    let (map, skip) = sections(&c);
    let map = clipped(map, skip, skip + c.duration);
    let on: Vec<usize> = (1..map.len())
        .filter(|&i| c.start + map[i].at - skip == t)
        .collect();
    let key = if to > t { on.last() } else { on.first() };
    let edge = match t {
        _ if t == c.start && to <= t => Some(Grip::Head),
        _ if t == c.end() && to >= t => Some(Grip::Tail),
        _ => None,
    };
    match (edge, key) {
        (Some(g), _) => Ok((c, g)),
        (None, Some(&i)) => Ok((c, Grip::Key(i))),
        (None, None) if t == c.start => Ok((c, Grip::Head)),
        (None, None) if t == c.end() => Ok((c, Grip::Tail)),
        (None, None) => Err(Error::invalid(format!(
            "{id} has no speed keyframe or edge at {}",
            p.timecode(t)
        ))),
    }
}

fn room(c: &Clip, grip: Grip) -> (i64, i64) {
    let (map, skip) = sections(c);
    let end = skip + c.duration;
    let map = clipped(map, skip, end);
    match grip {
        Grip::Key(i) => {
            let lo = if i >= 2 { map[i - 1].at } else { skip };
            let hi = map.get(i + 1).map_or(end, |n| n.at);
            (lo - map[i].at, hi - map[i].at)
        }
        Grip::Head => (-c.start, c.duration - 1),
        Grip::Tail => (1 - c.duration, i64::MAX / 4),
    }
}

fn line(
    c: &Clip,
    map: &mut [Section],
    i: usize,
    (a, x): (i64, f64),
    (b, y): (i64, f64),
) -> Result<()> {
    let v = if b == a {
        1.0
    } else {
        (y - x) / (b - a) as f64
    };
    if v != 0.0 && !(v.is_finite() && Speed::RANGE.contains(&v.abs())) {
        return Err(Error::invalid(format!(
            "{} would play at {}% there: a section plays from 0.01% to 100000%",
            c.id,
            Speed::percent(v)
        )));
    }
    map[i].speed = v;
    map[i].from = x + (map[i].at - a) as f64 * v;
    Ok(())
}

fn stretched(c: &Clip, map: &mut [Section], skip: i64, len: i64) -> Result<()> {
    let r = len as f64 / c.duration as f64;
    let first = pos(&map[0], skip);
    let last = pos(&map[map.len() - 1], skip + c.duration);
    let mut points = vec![(skip, first)];
    for s in map[1..].iter_mut() {
        s.at = skip + ((s.at - skip) as f64 * r).round() as i64;
        s.ease = s.ease.map(|[a, b]| [a * r, b * r]);
        points.push((s.at, s.from));
    }
    points.push((skip + len, last));
    for i in 0..map.len() {
        line(c, map, i, points[i], points[i + 1])?;
    }
    Ok(())
}

fn moved(p: &Project, c: &Clip, grip: Grip, d: i64, slide: bool) -> Result<Clip> {
    let (map, skip) = sections(c);
    let end = skip + c.duration;
    let mut map = clipped(map, skip, end);
    let first = pos(&map[0], skip);
    let (mut start, mut duration) = (c.start, c.duration);
    match grip {
        Grip::Key(i) => {
            let k = map[i].at + d;
            let s = if slide {
                pos(&map[index(&map, k)], k)
            } else {
                map[i].from
            };
            let left = if i >= 2 {
                (map[i - 1].at, map[i - 1].from)
            } else {
                (skip, first)
            };
            let right = match map.get(i + 1) {
                Some(r) => (r.at, r.from),
                None => (end, pos(&map[i], end)),
            };
            line(c, &mut map, i - 1, left, (k, s))?;
            map[i].at = k;
            line(c, &mut map, i, (k, s), right)?;
            if map[i].ease.is_some() {
                map[i].ease = None;
                eased(p, &mut map, i, true, [skip, end]);
            }
        }
        Grip::Head => {
            stretched(c, &mut map, skip, c.duration - d)?;
            start += d;
            duration -= d;
        }
        Grip::Tail => {
            stretched(c, &mut map, skip, c.duration + d)?;
            duration += d;
        }
    }
    let mut n = with(c, map, skip);
    (n.start, n.duration) = (start, duration);
    Ok(n)
}

pub fn move_keyframe(p: &mut Project, ids: &[String], t: i64, to: i64, slide: bool) -> Result<()> {
    let mut why = None;
    let mut targets = Vec::new();
    for id in &linked::with_ties(p, ids) {
        match grip(p, id, t, to) {
            Ok(x) => targets.push(x),
            Err(e) => {
                why.get_or_insert(e);
            }
        }
    }
    if targets.is_empty() {
        return Err(why.unwrap_or_else(|| Error::invalid("no clips")));
    }
    if slide && targets.iter().any(|(_, g)| !matches!(g, Grip::Key(_))) {
        return Err(Error::usage(
            "`slide` moves a speed keyframe, not the edge of a clip",
        ));
    }
    let (mut lo, mut hi) = (i64::MIN, i64::MAX);
    for (c, g) in &targets {
        let (a, b) = room(c, *g);
        (lo, hi) = (lo.max(a), hi.min(b));
    }
    if lo > hi {
        return Err(Error::invalid(format!(
            "the speed keyframe at {} has no room to move",
            p.timecode(t)
        )));
    }
    let d = (to - t).clamp(lo, hi);
    if d == 0 {
        return Ok(());
    }
    let named: HashSet<&String> = ids.iter().collect();
    let mut made = Vec::new();
    for (c, g) in targets {
        let mut n = moved(p, &c, g, d, slide)?;
        let keeps = matches!(g, Grip::Tail) && !named.contains(&c.id);
        if keeps {
            n.duration = c.duration;
        }
        made.push((c, n, keeps));
    }
    for (c, n, keeps) in made {
        let got = placed(p, &c, n, "with this move")?;
        if got < 0 && !keeps {
            return Err(Error::invalid(format!(
                "{} has no media to play with this move",
                c.id
            )));
        }
    }
    Ok(())
}

fn stretch_delta_for(c: &Clip, grip: Grip, lead_dur: i64, lead_d: i64) -> i64 {
    if c.duration == lead_dur {
        return lead_d;
    }
    let ratio = match grip {
        Grip::Tail => (lead_dur + lead_d) as f64 / lead_dur.max(1) as f64,
        Grip::Head => (lead_dur - lead_d) as f64 / lead_dur.max(1) as f64,
        Grip::Key(_) => 1.0,
    };
    let want = (c.duration as f64 * ratio).round().max(1.0) as i64;
    match grip {
        Grip::Tail => want - c.duration,
        Grip::Head => c.duration - want,
        Grip::Key(_) => 0,
    }
}

fn head_overflows(p: &Project, targets: &[String], lead_dur: i64, d: i64) -> bool {
    targets.iter().any(|cid| {
        clip_of(p, cid).is_ok_and(|c| c.start + stretch_delta_for(&c, Grip::Head, lead_dur, d) < 0)
    })
}

pub fn rate_stretch(
    p: &mut Project,
    id: &str,
    edge: Edge,
    to: i64,
    fit: Refit,
    timing: KeyTiming,
) -> Result<()> {
    let lead = clip_of(p, id)?;
    let rippling = matches!(fit, Refit::Ripple | Refit::RippleAcross);
    let (grip, raw_d) = match edge {
        Edge::Tail => (Grip::Tail, (to - lead.start).max(1) - lead.duration),
        Edge::Head if rippling => (Grip::Head, to.min(lead.end() - 1) - lead.start),
        Edge::Head => (Grip::Head, to.clamp(0, lead.end() - 1) - lead.start),
    };
    let linked_ids = linked::with_ties(p, std::slice::from_ref(&lead.id));
    let targets: Vec<String> = linked_ids
        .into_iter()
        .filter(|cid| clip_of(p, cid).is_ok())
        .collect();
    let target_set: HashSet<&str> = targets.iter().map(String::as_str).collect();
    let (mut lo, mut hi) = if rippling && grip == Grip::Head {
        (i64::MIN / 4, lead.duration - 1)
    } else {
        room(&lead, grip)
    };
    for cid in &targets {
        let (ti, _) = super::locate(p, cid)?;
        if p.tracks.at(ti).locked {
            return Err(Error::invalid(format!("{} is locked", p.tracks.at(ti).id)));
        }
        let c = clip_of(p, cid)?;
        if grip == Grip::Head {
            let max_d = (c.duration as f64 - 1.0) * lead.duration as f64 / c.duration.max(1) as f64;
            hi = hi.min(max_d.floor() as i64);
            if !rippling {
                if c.duration == lead.duration {
                    lo = lo.max(-c.start);
                } else {
                    let max_dur =
                        (c.end() as f64) * lead.duration as f64 / c.duration.max(1) as f64;
                    lo = lo.max(lead.duration - max_dur.floor() as i64);
                }
            }
        } else {
            let min_d = (1.0 - c.duration as f64) * lead.duration as f64 / c.duration.max(1) as f64;
            lo = lo.max(min_d.ceil() as i64);
        }
    }
    if lo > hi {
        return Err(Error::invalid(format!(
            "{} has no room to rate-stretch",
            lead.id
        )));
    }
    let mut d = raw_d.clamp(lo, hi);
    if !rippling && grip == Grip::Head {
        while d < hi && head_overflows(p, &targets, lead.duration, d) {
            d += 1;
        }
    }
    if d == 0 {
        return Ok(());
    }
    let olds: Vec<Clip> = targets.iter().filter_map(|cid| q_clip(p, cid)).collect();
    let mut q = p.clone();
    if fit == Refit::RippleAcross {
        let mut later = Later::default();
        for group in grouped_by_end(&q, &targets)? {
            let mut trims = Vec::new();
            for (cid, _) in group_with_links(&q, &group) {
                if !target_set.contains(cid.as_str()) {
                    trims.push((cid, 0));
                    continue;
                }
                let Some(c) = q.clip(&cid).cloned() else {
                    continue;
                };
                let cd = stretch_delta_for(&c, grip, lead.duration, d);
                let mut n = moved(&q, &c, grip, cd, false)?;
                let want = n.duration;
                (n.start, n.duration) = (c.start, c.duration);
                let lo = repaced(&mut q, &c, n, want, "while rate-stretching")?;
                trims.push((cid, lo - c.duration));
            }
            tails_across(&mut q, &trims, &mut later)?;
        }
        later.settle(&mut q);
    } else if fit == Refit::Ripple {
        let mut deltas = HashMap::new();
        for cid in &targets {
            let c = clip_of(&q, cid)?;
            let cd = stretch_delta_for(&c, grip, lead.duration, d);
            let mut n = moved(&q, &c, grip, cd, false)?;
            let want = n.duration;
            (n.start, n.duration) = (c.start, c.duration);
            let lo = repaced(&mut q, &c, n, want, "while rate-stretching")?;
            deltas.insert(cid.clone(), lo - c.duration);
        }
        let parts = linked::parts(&q, std::slice::from_ref(&lead.id));
        let main_lead = parts.leads.first().unwrap_or(&lead.id).clone();
        let (ti, ci) = super::locate(&q, &main_lead)?;
        let was = q.tracks.at(ti).clips[ci].start;
        let main = ti == super::main_index(&q);
        let taken = linked::take(&mut q, &parts.rest)?;
        let after_by_track: Vec<HashSet<String>> = taken
            .iter()
            .map(|part| {
                if !main {
                    return HashSet::new();
                }
                q.track(&part.track)
                    .map(|t| {
                        t.clips
                            .iter()
                            .filter(|x| x.start >= part.clip.end())
                            .map(|x| x.id.clone())
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect();
        let lead_delta = deltas.get(&main_lead).copied().unwrap_or(0);
        if lead_delta != 0 {
            super::trim_one(&mut q, &main_lead, Edge::Tail, lead_delta, Some(true))?;
        }
        let moved_start = q.clip(&main_lead).map_or(0, |c| c.start - was);
        for (part, after_ids) in taken.into_iter().zip(after_by_track) {
            let mut c = part.clip;
            let (from, old_end) = (c.start, c.end());
            let delta = deltas.get(&c.id).copied().unwrap_or(0);
            c.duration += delta;
            c.start = from + moved_start;
            super::check_source(&q, &c)?;
            let own = q.track_index(&part.track).expect("tracks stay");
            if main {
                let first_after = q
                    .tracks
                    .at(own)
                    .clips
                    .iter()
                    .filter(|x| after_ids.contains(&x.id))
                    .map(|x| x.start)
                    .min();
                if let Some(at) = first_after
                    && c.end() > at
                    && !q.tracks.at(own).locked
                {
                    let extra = c.end() - at;
                    super::layers::spanning(&mut q, own, at, at, extra)?;
                    super::shift_from(&mut q, own, at, extra);
                }
            } else if delta != 0 && super::ripples(&q, own, from, Some(true)) {
                super::layers::spanning(&mut q, own, old_end, old_end, c.end() - old_end)?;
                super::shift_from(&mut q, own, old_end, c.end() - old_end);
            }
            linked::put(&mut q, &part.track, c)?;
        }
    } else {
        for (cid, is_lead) in latest_first(&q, &targets) {
            if !target_set.contains(cid.as_str()) {
                continue;
            }
            let c = clip_of(&q, &cid)?;
            let cd = stretch_delta_for(&c, grip, lead.duration, d);
            let n = moved(&q, &c, grip, cd, false)?;
            if n.start < 0 {
                return Err(Error::invalid(format!("{} would start before 0", c.id)));
            }
            let got = placed(&mut q, &c, n, "while rate-stretching")?;
            if got < 0 && is_lead {
                return Err(Error::invalid(format!(
                    "{} has no media to play while rate-stretching",
                    c.id
                )));
            }
        }
    }
    if timing == KeyTiming::Stretch {
        for old in &olds {
            stretch_clip_keys(&mut q, old, &old.id)?;
        }
    }
    *p = q;
    Ok(())
}

fn q_clip(p: &Project, id: &str) -> Option<Clip> {
    clip_of(p, id).ok()
}

fn placed(p: &mut Project, c: &Clip, mut n: Clip, how: &str) -> Result<i64> {
    let want = n.duration;
    n.duration = fitting(p, c, &n, want, how)?;
    let (ti, _) = super::locate(p, &c.id)?;
    if n.start < c.start {
        clear_range(p, ti, n.start, c.start);
    }
    if n.end() > c.end() {
        clear_range(p, ti, c.end(), n.end());
    }
    let got = n.duration;
    repaced(p, c, n, got, how)?;
    Ok(got - want)
}

fn curve_len(c: &Clip, want: f64) -> Option<i64> {
    let first = c.sound_at(c.start as f64);
    let gone = |k: i64| (c.sound_at((c.start + k) as f64) - first).abs();
    let reach = |lo: i64, hi: i64| {
        let (mut lo, mut hi) = (lo, hi);
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            match gone(mid) >= want {
                true => hi = mid,
                false => lo = mid,
            }
        }
        match hi > 1 && want - gone(hi - 1) < gone(hi) - want {
            true => hi - 1,
            false => hi,
        }
    };
    let pace = c.pace();
    let (map, skip) = sections(c);
    let mut marks = vec![0];
    for (i, s) in map.iter().enumerate().skip(1) {
        let k = s.at - skip;
        marks.push(k);
        if let Some([a, b]) = pace.bend(i).filter(|e| e.iter().all(|x| x.is_finite())) {
            marks.extend([(k as f64 + a).floor() as i64, (k as f64 + b).ceil() as i64]);
        }
    }
    marks.retain(|&k| k >= 0);
    marks.sort_unstable();
    marks.dedup();
    let mut lo = 0;
    for &k in &marks[1..] {
        if gone(k) >= want {
            return Some(reach(lo, k));
        }
        lo = k;
    }
    let v = pace.speed_at(lo);
    if v == 0.0 {
        return None;
    }
    let d = c.sound_at((c.start + lo) as f64) - first;
    let x = ((want - d) / v).max((-want - d) / v);
    Some(reach(lo, lo + x.ceil() as i64 + 1))
}

pub fn relength(p: &mut Project, id: &str, off: bool) -> Result<()> {
    let c = clip_of(p, id)?;
    if !has_keys(&c) || c.video {
        return Ok(());
    }
    let mut n = c.clone();
    let len = if off {
        let first = c.sound_at(c.start as f64);
        let at = first.max(0.0);
        n.source_in = at.floor() as i64;
        n.phase = at - at.floor();
        (c.sound_at(c.end() as f64) - first).abs().round() as i64
    } else {
        let base = (c.source_in as f64 + c.phase - c.pace().sound(0.0)).max(0.0);
        n.source_in = base.floor() as i64;
        n.phase = base - base.floor();
        curve_len(&n, c.duration as f64).unwrap_or(c.duration)
    };
    n.duration = len.max(1);
    placed(p, &c, n, "with this mode")?;
    Ok(())
}

pub fn clear(p: &mut Project, ids: &[String]) -> Result<()> {
    let ties = linked::with_ties(p, ids);
    let keyed: Vec<Clip> = ties
        .iter()
        .filter_map(|id| p.clip(id))
        .filter(|c| has_keys(c))
        .cloned()
        .collect();
    if keyed.is_empty() {
        let id = ties.first().map_or("", String::as_str);
        return Err(Error::invalid(format!("{id} has no speed keyframes")));
    }
    for c in keyed {
        let h = c.heard();
        let (a, b) = (h.sound_at(h.start as f64), h.sound_at(h.end() as f64));
        let lo = a.min(b).max(0.0);
        let mut n = c.clone();
        n.speed = None;
        n.source_in = lo.floor() as i64;
        n.phase = lo - lo.floor();
        n.duration = ((a - b).abs().round() as i64).max(1);
        placed(p, &c, n, "at 100%")?;
    }
    for id in &ties {
        if let Some((ti, ci)) = p.find_clip(id)
            && let Some(a) = p.tracks.clip_mut(ti, ci).audio.as_mut()
        {
            a.elastic_wave = ElasticWave::Off;
        }
    }
    Ok(())
}

fn source_span(c: &Clip) -> f64 {
    let h = c.heard();
    let pace = h.pace();
    h.runs(h.start, h.end())
        .into_iter()
        .map(|(a, b)| (b - a) as f64 * pace.rate(a - h.start).abs())
        .sum()
}

pub(super) fn paste(
    p: &mut Project,
    from: &Clip,
    ids: &[String],
    timing: PasteKeyTiming,
    ripple: bool,
) -> Result<()> {
    let takers: Vec<String> = ids
        .iter()
        .filter(|id| p.clip(id).is_some_and(Clip::takes_speed))
        .cloned()
        .collect();
    if takers.is_empty() {
        return Ok(());
    }
    let fit = match ripple {
        true => Refit::Ripple,
        false => Refit::Keep,
    };
    if from.speed.as_ref().is_none_or(|s| s.scalar().is_some()) {
        let speed = from.constant_speed().unwrap_or(1.0);
        return change_speed(p, &takers, speed, (fit, None), KeyTiming::Maintain);
    }
    let (src_map, src_skip) = sections(from);
    let src_end = src_skip + from.duration;
    let i0 = index(&src_map, src_skip);
    let mut template: Vec<(i64, f64, Option<[f64; 2]>)> = vec![(0, src_map[i0].speed, None)];
    for sec in &src_map[i0 + 1..] {
        if sec.at >= src_end {
            break;
        }
        if sec.at > src_skip {
            template.push((sec.at - src_skip, sec.speed, sec.ease));
        }
    }
    if template.len() == 1 || timing == PasteKeyTiming::None {
        return change_speed(p, &takers, template[0].1, (fit, None), KeyTiming::Maintain);
    }
    let src_pace = from.pace();
    let src_span: f64 = from
        .runs(from.start, from.end())
        .into_iter()
        .map(|(a, b)| (b - a) as f64 * src_pace.rate(a - from.start).abs())
        .sum();
    let pace = |p: &mut Project, id: &str| -> Result<Option<i64>> {
        let Some(c) = p.clip(id).cloned() else {
            return Ok(None);
        };
        let raw_span = source_span(&c);
        let frozen = raw_span == 0.0;
        let dst_span = if frozen { c.duration as f64 } else { raw_span };
        let scale = match timing {
            PasteKeyTiming::Maintain | PasteKeyTiming::None => 1.0,
            PasteKeyTiming::Stretch if ripple && !frozen && src_span > 0.0 => {
                let target_len = (from.duration as f64 * (dst_span / src_span))
                    .round()
                    .max(1.0);
                target_len / from.duration.max(1) as f64
            }
            PasteKeyTiming::Stretch => c.duration as f64 / from.duration.max(1) as f64,
        };
        let mut map = vec![Section {
            at: 0,
            from: 0.0,
            speed: template[0].1,
            ease: None,
        }];
        for &(rel, spd, ease) in &template[1..] {
            let at = (rel as f64 * scale).round() as i64;
            if at <= map.last().expect("first").at {
                let multi = map.len() > 1;
                let last = map.last_mut().expect("first");
                let last_at = last.at;
                last.speed = spd;
                if multi {
                    last.ease = ease.map(|[a, b]| [(a * scale).max(-(last_at as f64)), b * scale]);
                }
                continue;
            }
            let prev = *map.last().expect("first");
            map.push(Section {
                at,
                from: prev.from + (at - prev.at) as f64 * prev.speed,
                speed: spd,
                ease: ease.map(|[a, b]| [(a * scale).max(-(at as f64)), b * scale]),
            });
        }
        let heard = c.heard();
        let (first, last) = (
            heard.source_at(heard.start),
            heard.source_at(heard.end() - 1),
        );
        let back = match heard.constant_speed() {
            Some(v) => v < 0.0,
            None => last < first,
        };
        let mut n = c.clone();
        n.source_in = if (map[0].speed < 0.0) != back {
            last
        } else {
            first
        };
        let speed = Speed {
            sections: map.into(),
            skip: 0,
            effect: None,
        };
        n.speed = (speed.scalar() != Some(1.0)).then_some(speed);
        if has_keys(&n)
            && let Some(a) = n.audio.as_mut()
            && a.elastic_wave.is_off()
        {
            a.elastic_wave = ElasticWave::Voice;
        }
        let want = if ripple && !frozen {
            curve_len(&n, dst_span).unwrap_or(c.duration).max(1)
        } else {
            c.duration
        };
        let len = repaced(p, &c, n, want, "with this speed")?;
        Ok(Some(len - c.duration))
    };
    let (leads, mut rest) = latest(p, &takers);
    trim_tails(p, leads, Some(ripple), |p, id| {
        for id in rest.remove(id).unwrap_or_default() {
            pace(p, &id)?;
        }
        Ok(pace(p, id)?.map(|by| (by, 0)))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::test_support::Fixture;

    fn req(f: &mut Fixture, method: &str, params: Value) {
        f.ok(json!({"method": method, "params": params}));
    }

    fn audio_id(f: &Fixture, index: usize) -> String {
        f.editor.project().track("A1").unwrap().clips[index]
            .id
            .clone()
    }

    #[test]
    fn split_at_elastic_wave_off_keeps_sound_and_restores_mode() {
        let mut f = Fixture::new(&[(6.0, true)]);
        let v = f.append("m1", 0, 150);
        req(
            &mut f,
            "keyframes.add",
            json!({"clips": [v], "param": "speed", "at": "120f"}),
        );
        req(
            &mut f,
            "speed.set",
            json!({"clips": [v], "at": "0f", "speed": 2.0}),
        );
        req(
            &mut f,
            "speed.set",
            json!({"clips": [v], "at": "60f", "speed": 0.5}),
        );
        let a = audio_id(&f, 0);
        req(
            &mut f,
            "clip.set",
            json!({"clips": [a], "elastic_wave": "off"}),
        );
        req(
            &mut f,
            "edit.split",
            json!({"clips": [a], "at": "130f", "alone": true}),
        );
        let r_id = audio_id(&f, 1);
        let r = f.editor.project().clip(&r_id).unwrap();
        assert_eq!((r.start, r.duration, r.source_in), (130, 20, 130));
        assert_eq!(r.heard().sound_at(130.0), 130.0);
        req(
            &mut f,
            "clip.set",
            json!({"clips": [r_id], "elastic_wave": "voice"}),
        );
        let r = f.editor.project().clip(&r_id).unwrap();
        assert_eq!((r.source_in, r.duration), (130, 40));
        assert!((r.sound_at(130.0) - 130.0).abs() < 1e-6);
        assert!((r.sound_at(170.0) - 150.0).abs() < 1e-6);
    }

    #[test]
    fn head_trim_left_at_elastic_wave_off_keeps_bounds_and_restores_mode() {
        let mut f = Fixture::new(&[(24.0, true)]);
        req(
            &mut f,
            "edit.overwrite",
            json!({"media": "m1", "at": "100f", "range": "100f..250f"}),
        );
        let v = f.editor.project().track("V1").unwrap().clips[0].id.clone();
        req(
            &mut f,
            "keyframes.add",
            json!({"clips": [v], "param": "speed", "at": "160f"}),
        );
        req(
            &mut f,
            "speed.move",
            json!({"clips": [v], "at": "160f", "to": "130f"}),
        );
        let a = audio_id(&f, 0);
        req(
            &mut f,
            "clip.set",
            json!({"clips": [a], "elastic_wave": "off"}),
        );
        req(
            &mut f,
            "edit.trim",
            json!({"clip": a, "edge": "head", "by": "-60f", "alone": true}),
        );
        let c = f.editor.project().clip(&a).unwrap();
        assert_eq!((c.start, c.duration, c.source_in), (40, 210, 40));
        assert_eq!(c.heard().sound_at(40.0), 40.0);
        req(
            &mut f,
            "clip.set",
            json!({"clips": [a], "elastic_wave": "voice"}),
        );
        let c = f.editor.project().clip(&a).unwrap();
        assert_eq!((c.source_in, c.duration), (40, 130));
        assert!((c.sound_at(40.0) - 40.0).abs() < 1e-6);
        assert!((c.sound_at(170.0) - 250.0).abs() < 1e-6);
    }

    #[test]
    fn speed_move_on_linked_split_clip_at_off_keeps_audio_source() {
        let mut f = Fixture::new(&[(10.0, true)]);
        let v = f.append("m1", 0, 120);
        req(
            &mut f,
            "keyframes.add",
            json!({"clips": [v], "param": "speed", "at": "60f"}),
        );
        req(
            &mut f,
            "keyframes.add",
            json!({"clips": [v], "param": "speed", "at": "110f"}),
        );
        req(
            &mut f,
            "speed.move",
            json!({"clips": [v], "at": "60f", "to": "80f"}),
        );
        let a = audio_id(&f, 0);
        req(
            &mut f,
            "clip.set",
            json!({"clips": [a], "elastic_wave": "off"}),
        );
        req(&mut f, "edit.split", json!({"clips": [v, a], "at": "100f"}));
        let v_right = f.editor.project().track("V1").unwrap().clips[1].id.clone();
        let a_right = audio_id(&f, 1);
        let r = f.editor.project().clip(&a_right).unwrap();
        assert_eq!(r.source_in, 100);
        assert_eq!(r.heard().sound_at(100.0), 100.0);
        req(
            &mut f,
            "speed.move",
            json!({"clips": [v_right], "at": "110f", "to": "105f"}),
        );
        let r = f.editor.project().clip(&a_right).unwrap();
        assert_eq!(r.source_in, 100);
        assert_eq!(r.heard().sound_at(100.0), 100.0);
    }

    #[test]
    fn rate_stretch_tail_doubles_duration_and_halves_speed() {
        let mut f = Fixture::new(&[(10.0, false)]);
        let v = f.append("m1", 0, 100);
        req(
            &mut f,
            "edit.rate_stretch",
            json!({"clip": v, "edge": "tail", "to": "200f", "ripple": false}),
        );
        let c = f.editor.project().clip(&v).unwrap();
        assert_eq!((c.start, c.duration), (0, 200));
        assert!((c.constant_speed().unwrap() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn rate_stretch_head_overwrite_shifts_start_and_keeps_end() {
        let mut f = Fixture::new(&[(10.0, false)]);
        req(
            &mut f,
            "edit.overwrite",
            json!({"media": "m1", "at": "100f", "range": "0f..100f"}),
        );
        let v = f.editor.project().track("V1").unwrap().clips[0].id.clone();
        req(
            &mut f,
            "edit.rate_stretch",
            json!({"clip": v, "edge": "head", "to": "50f", "ripple": false}),
        );
        let c = f.editor.project().clip(&v).unwrap();
        assert_eq!((c.start, c.end(), c.duration), (50, 200, 150));
        assert!((c.constant_speed().unwrap() - (100.0 / 150.0)).abs() < 1e-6);
    }

    #[test]
    fn rate_stretch_ripple_pushes_following_clip() {
        let mut f = Fixture::new(&[(10.0, false)]);
        let c1 = f.append("m1", 0, 100);
        let c2 = f.append("m1", 100, 150);
        req(
            &mut f,
            "edit.rate_stretch",
            json!({"clip": c1, "edge": "tail", "to": "150f", "ripple": true}),
        );
        let p = f.editor.project();
        assert_eq!(p.clip(&c1).unwrap().duration, 150);
        let second = p.clip(&c2).unwrap();
        assert_eq!((second.start, second.end()), (150, 200));
    }

    #[test]
    fn rate_stretch_rejects_still_and_locked_track() {
        let mut f = Fixture::new(&[(10.0, false)]);
        let v = f.append("m1", 0, 100);
        f.ok(json!({"method": "track.set", "params": {"track": "V1", "locked": true}}));
        f.err(json!({
            "method": "edit.rate_stretch",
            "params": {"clip": v, "edge": "tail", "to": "150f", "ripple": false}
        }));

        let mut still = Fixture::new(&[]);
        still.env = still.env.with(
            "/media/still.png",
            crate::test_support::still_info(640, 360),
        );
        still.ok(json!({"method": "media.add", "params": {"paths": ["/media/still.png"]}}));
        still.ok(json!({"method": "edit.overwrite", "params": {"media": "m1", "at": "0f"}}));
        let sid = still.editor.project().track("V1").unwrap().clips[0]
            .id
            .clone();
        still.err(json!({
            "method": "edit.rate_stretch",
            "params": {"clip": sid, "edge": "tail", "to": "200f"}
        }));
    }

    #[test]
    fn rate_stretch_maintain_and_stretch_keyframes_on_retimed_clip() {
        let mut f = Fixture::new(&[(10.0, true)]);
        let v = f.append("m1", 50, 150);
        let a = audio_id(&f, 0);
        req(
            &mut f,
            "edit.change_speed",
            json!({"clips": [v], "speed": 2.0, "ripple": true}),
        );
        req(
            &mut f,
            "keyframes.add",
            json!({"clips": [v], "param": "zoom", "at": "25f", "value": 1.5}),
        );
        req(
            &mut f,
            "keyframes.add",
            json!({"clips": [a], "param": "volume", "at": "25f", "value": -6.0}),
        );
        req(
            &mut f,
            "edit.rate_stretch",
            json!({"clip": v, "edge": "tail", "to": "100f", "ripple": false, "keyframes": "maintain"}),
        );
        let p = f.editor.project();
        let scale = &p.clip(&v).unwrap().picture.as_ref().unwrap().zoom_keys;
        let vol = &p.clip(&a).unwrap().audio.as_ref().unwrap().gain_keys;
        assert!((p.clip(&v).unwrap().key_time(scale[0].frame) - 25.0).abs() < 1e-6);
        assert!((p.clip(&a).unwrap().key_time(vol[0].frame) - 25.0).abs() < 1e-6);
        f.ok(json!({"method": "history.undo"}));
        req(
            &mut f,
            "edit.rate_stretch",
            json!({"clip": v, "edge": "tail", "to": "100f", "ripple": false, "keyframes": "stretch"}),
        );
        let p = f.editor.project();
        let vc = p.clip(&v).unwrap();
        let ac = p.clip(&a).unwrap();
        assert!((vc.key_time(vc.picture.as_ref().unwrap().zoom_keys[0].frame) - 50.0).abs() < 1e-6);
        assert!((ac.key_time(ac.audio.as_ref().unwrap().gain_keys[0].frame) - 50.0).abs() < 1e-6);
    }

    #[test]
    fn rate_stretch_across_ripples_even_when_ripple_setting_is_off() {
        let mut f = Fixture::new(&[(10.0, false)]);
        f.ok(json!({"method": "project.set", "params": {"ripple_on": false}}));
        let c1 = f.append("m1", 0, 100);
        let c2 = f.append("m1", 100, 150);
        req(
            &mut f,
            "edit.rate_stretch",
            json!({"clip": c1, "edge": "tail", "to": "150f", "across": true}),
        );
        assert_eq!(f.editor.project().clip(&c2).unwrap().start, 150);
    }

    #[test]
    fn rate_stretch_head_ripple_at_zero_alone_and_linked_lj_cut() {
        let mut f = Fixture::new(&[(10.0, true)]);
        let v = f.append("m1", 0, 100);
        let a = audio_id(&f, 0);
        f.append("m1", 100, 150);
        req(
            &mut f,
            "edit.rate_stretch",
            json!({"clip": v, "edge": "head", "to": "-50f", "ripple": true, "alone": true}),
        );
        let p = f.editor.project();
        assert_eq!(
            (p.clip(&v).unwrap().start, p.clip(&v).unwrap().duration),
            (0, 150)
        );
        assert_eq!(p.clip(&a).unwrap().duration, 100);
        f.ok(json!({"method": "history.undo"}));
        req(
            &mut f,
            "edit.move",
            json!({"clips": [v], "to": "20f", "mode": "overwrite", "alone": false}),
        );
        req(
            &mut f,
            "edit.move",
            json!({"clips": [a], "to": "5f", "mode": "overwrite", "alone": true}),
        );
        req(
            &mut f,
            "edit.trim",
            json!({"clip": a, "edge": "tail", "by": "-20f", "ripple": false, "alone": true}),
        );
        req(
            &mut f,
            "edit.rate_stretch",
            json!({"clip": v, "edge": "head", "to": "0f", "ripple": false}),
        );
        let p = f.editor.project();
        assert!(p.clip(&a).unwrap().start >= 0);
        let vs = p.clip(&v).unwrap().constant_speed().unwrap();
        let aus = p.clip(&a).unwrap().constant_speed().unwrap();
        assert!((vs - aus).abs() < 0.02);
    }

    #[test]
    fn rate_stretch_ripple_j_cut_preserves_linked_audio() {
        let mut f = Fixture::new(&[(10.0, true)]);
        let v = f.append("m1", 0, 100);
        let a = audio_id(&f, 0);
        f.append("m1", 100, 200);
        let a2 = audio_id(&f, 1);
        req(
            &mut f,
            "edit.trim",
            json!({"clip": a, "edge": "head", "by": "60f", "ripple": false, "alone": true}),
        );
        req(
            &mut f,
            "edit.rate_stretch",
            json!({"clip": v, "edge": "tail", "to": "50f", "ripple": true}),
        );
        let p = f.editor.project();
        let vc = p.clip(&v).unwrap();
        let ac = p.clip(&a).unwrap();
        let a2c = p.clip(&a2).unwrap();
        assert_eq!((vc.start, vc.duration), (0, 50));
        assert_eq!((ac.start, ac.duration), (60, 20));
        assert_eq!((a2c.start, a2c.duration), (80, 100));
    }

    #[test]
    fn rate_stretch_ripple_l_cut_extend_shifts_downstream_audio() {
        let mut f = Fixture::new(&[(10.0, true)]);
        let v = f.append("m1", 0, 100);
        let a = audio_id(&f, 0);
        let f2 = f.append("m1", 100, 180);
        let a2 = audio_id(&f, 1);
        req(
            &mut f,
            "edit.move",
            json!({"clips": [a2], "to": "120f", "mode": "overwrite", "alone": true}),
        );
        req(
            &mut f,
            "edit.trim",
            json!({"clip": a, "edge": "tail", "by": "20f", "ripple": false, "alone": true}),
        );
        assert_eq!(f.editor.project().clip(&f2).unwrap().start, 100);
        req(
            &mut f,
            "edit.rate_stretch",
            json!({"clip": v, "edge": "tail", "to": "150f", "ripple": true}),
        );
        let p = f.editor.project();
        let vc = p.clip(&v).unwrap();
        let ac = p.clip(&a).unwrap();
        let f2c = p.clip(&f2).unwrap();
        let a2c = p.clip(&a2).unwrap();
        assert_eq!((vc.start, vc.duration), (0, 150));
        assert_eq!((f2c.start, f2c.duration), (150, 80));
        assert_eq!((ac.start, ac.duration), (0, 180));
        assert_eq!((a2c.start, a2c.duration), (180, 80));
    }

    #[test]
    fn rate_stretch_ripple_across_zero_delta_partner_keeps_duration() {
        let mut f = Fixture::new(&[(10.0, true)]);
        let v = f.append("m1", 0, 100);
        let a = audio_id(&f, 0);
        req(
            &mut f,
            "edit.trim",
            json!({"clip": a, "edge": "tail", "by": "-60f", "ripple": false, "alone": true}),
        );
        req(
            &mut f,
            "edit.rate_stretch",
            json!({"clip": v, "edge": "tail", "to": "101f", "across": true}),
        );
        let p = f.editor.project();
        let vc = p.clip(&v).unwrap();
        let ac = p.clip(&a).unwrap();
        assert_eq!((vc.start, vc.duration), (0, 101));
        assert_eq!((ac.start, ac.duration), (0, 40));
        assert!(ac.speed.is_none());
        assert_eq!(ac.constant_speed(), Some(1.0));
    }

    #[test]
    fn rate_stretch_linked_title_and_audio_keeps_title_and_stretches_audio() {
        let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
        let v1 = f.append("m1", 0, 100);
        let a1 = audio_id(&f, 0);
        let a2 = f.append("m2", 0, 100);
        let a2_aud = audio_id(&f, 1);
        req(&mut f, "clip.unlink", json!({"clips": [v1]}));
        req(
            &mut f,
            "titles.add",
            json!({"text": "Title", "at": "0f", "duration": "100f", "track": "V2"}),
        );
        let t = f.editor.project().track("V2").unwrap().clips[0].id.clone();
        req(&mut f, "clip.link", json!({"clips": [a1, t]}));
        req(
            &mut f,
            "edit.rate_stretch",
            json!({"clip": a1, "edge": "tail", "to": "150f", "across": true}),
        );
        let p = f.editor.project();
        assert_eq!(
            (p.clip(&a1).unwrap().start, p.clip(&a1).unwrap().duration),
            (0, 150)
        );
        assert_eq!(
            (p.clip(&t).unwrap().start, p.clip(&t).unwrap().duration),
            (0, 100)
        );
        assert_eq!(p.clip(&a2_aud).unwrap().start, 150);

        req(&mut f, "history.undo", json!({}));
        req(&mut f, "clip.link", json!({"clips": [v1, a1, t]}));
        req(
            &mut f,
            "edit.trim",
            json!({"clip": t, "edge": "tail", "by": "-70f", "ripple": false, "alone": true}),
        );
        req(
            &mut f,
            "edit.rate_stretch",
            json!({"clip": v1, "edge": "tail", "to": "150f", "ripple": true}),
        );
        let p = f.editor.project();
        assert_eq!(
            (p.clip(&v1).unwrap().start, p.clip(&v1).unwrap().duration),
            (0, 150)
        );
        assert_eq!(
            (p.clip(&a1).unwrap().start, p.clip(&a1).unwrap().duration),
            (0, 150)
        );
        assert_eq!(
            (p.clip(&t).unwrap().start, p.clip(&t).unwrap().duration),
            (0, 30)
        );
        assert_eq!(p.clip(&a2).unwrap().start, 150);
        assert_eq!(p.clip(&a2_aud).unwrap().start, 150);
    }
}
