use super::keyframes::{Pick, picked_as};
use super::repace::{
    backward, edges, forms, in_media, kept, keyed as rekeyed, over, repace, voiced,
};
use super::{Refit, change_speed, plain_speed_edit, split_clip, stretch_clip_keys};
use vidcut_commands::{KeyTiming, PasteKeyTiming};
use vidcut_project::error::{Error, Result};
use vidcut_project::lookup::speed::{Stretch, changeable, paced, speed_leads};
use vidcut_project::lookup::{check_trimmed, linked, locate};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    Clip, ClipId, Ease, Edge, ElasticWave, Project, Section, Speed, Timed,
};
use vidcut_project::pace::TIME_EPS;

fn under(p: &Project, sheet_id: &SheetId, id: ClipId, t: i64) -> Result<Timed> {
    let c = changeable(p, sheet_id, id)?;
    if !(c.start..c.end()).contains(&t) {
        return Err(Error::invalid(format!(
            "{id} isn't under {}",
            p.timecode(t)
        )));
    }
    Ok(c)
}

fn sections(c: &Clip) -> (Vec<Section>, i64) {
    match &c.speed {
        Some(s) => (s.sections.to_vec(), s.skip),
        None => (Speed::constant(1.0).sections.to_vec(), c.source_in),
    }
}

fn anchor(c: &Clip) -> f64 {
    match &c.speed {
        Some(s) => c.source_pos() - c.pace().position(s.skip as f64),
        None => c.phase,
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

fn with(c: Timed<&Clip>, map: Vec<Section>, skip: i64) -> Timed {
    let mut n = c.cloned();
    let speed = Speed {
        sections: map.into(),
        skip,
        effect: None,
    };
    if !c.unretimed() {
        let pace = vidcut_project::pace::Pace::mapped(speed.sections.clone(), skip);
        n.set_source_pos(anchor(&c) + pace.position(skip as f64));
    }
    n.speed = (speed.scalar() != Some(1.0)).then_some(speed);
    voiced(&c, &mut n);
    n
}

pub(super) fn has_keys(c: &Clip) -> bool {
    c.speed.as_ref().is_some_and(|s| s.sections.len() > 1)
}

fn takes_keyframe(p: &Project, sheet_id: &SheetId, id: ClipId, t: i64) -> Result<Timed> {
    let c = under(p, sheet_id, id, t)?;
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

pub(crate) fn add_keyframe(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    t: i64,
) -> Result<Vec<(ClipId, i64)>> {
    let mut why = None;
    let mut out = Vec::new();
    for lead in speed_leads(p, sheet_id, ids) {
        let mut under = Vec::new();
        for id in linked::with_ties(p, sheet_id, &[lead]) {
            match takes_keyframe(p, sheet_id, id, t) {
                Ok(c) => under.push(c),
                Err(e) => {
                    why.get_or_insert(e);
                }
            }
        }
        let Some(c) = under.first() else {
            continue;
        };
        let (mut map, skip) = sections(c);
        let u = skip + t - c.start;
        split(&mut map, u);
        let n = with(c.view(), map, skip);
        for form in forms(
            p,
            sheet_id,
            (c.view(), n),
            kept,
            |_, _| {},
            "with this speed keyframe",
        )? {
            over(p, sheet_id, form)?;
        }
        out.extend(under.into_iter().map(|c| (c.id, u)));
    }
    match (out.is_empty(), why) {
        (true, why) => Err(why.unwrap_or_else(|| Error::invalid("no clips"))),
        _ => Ok(out),
    }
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

pub(crate) fn remove_keyframes(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    pick: &Pick,
) -> Result<()> {
    let edit = |p: &Project, c: Timed<&Clip>| {
        let c = &changeable(p, sheet_id, c.id)?;
        let keys = c.speed.as_ref().map(Speed::keyframes).unwrap_or_default();
        if keys.is_empty() {
            return Err(Error::invalid(format!("{} has no speed keyframes", c.id)));
        }
        let chosen = picked_as(c.id, c.view().into(), &keys, pick, "speed")?;
        let (mut map, skip) = sections(c);
        let end = skip + c.duration;
        for i in (1..map.len()).rev() {
            if chosen.contains(&map[i].at) {
                merge(&mut map, i, end);
            }
        }
        Ok((
            with(c.view(), map, skip),
            "without these speed keyframes".into(),
        ))
    };
    repace(p, sheet_id, ids, Refit::Keep, edit, |_, _| {})
}

fn freeze_from(p: &mut Project, sheet_id: &SheetId, c: Timed<&Clip>, t: i64) -> Result<()> {
    let part = split_clip(p, sheet_id, c.id, &[t])?.pop().unwrap_or(c.id);
    change_speed(
        p,
        sheet_id,
        &[part],
        0.0,
        (Refit::Keep, Some(t.min(c.end() - 1))),
        KeyTiming::Maintain,
    )
}

fn forward(speed: f64) -> Result<()> {
    if !speed.is_finite() || !Speed::RANGE.contains(&speed) {
        return Err(Error::invalid(format!(
            "speed {speed} isn't 0.01% to 100000% forward: a section between speed \
             keyframes plays forward, and speed.freeze makes a freeze frame"
        )));
    }
    Ok(())
}

fn from_head(map: &mut [Section], head: i64, speed: f64) -> Section {
    let s = *map.last().expect("a section");
    let head = head.max(s.at);
    let at = head - ((head - s.at) as f64 * s.speed / speed).round() as i64;
    let from = pos(&s, head) - (head - at) as f64 * speed;
    for x in map {
        x.at += at - s.at;
        x.from += from - s.from;
    }
    Section { at, from, ..s }
}

fn section_speed_edit(
    p: &Project,
    c: Timed<&Clip>,
    t: i64,
    speed: f64,
    fit: Refit,
) -> Result<(Timed, String)> {
    forward(speed)?;
    let (mut map, skip) = sections(&c);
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
    let shown_end = (pos(last, end - 1) + TIME_EPS).floor() + 1.0;
    let s = from_head(&mut map[..=i], skip, speed);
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
    let mut n = with(c, map, skip);
    if fit != Refit::Keep {
        n.duration = new_end - skip;
    }
    Ok((n, format!("at {}%", Speed::percent(speed))))
}

pub fn set(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    t: i64,
    speed: f64,
    fit: Refit,
) -> Result<()> {
    if Speed::freezes(speed) {
        for id in speed_leads(p, sheet_id, ids) {
            let c = changeable(p, sheet_id, id)?;
            if t < c.start || has_keys(&c) {
                under(p, sheet_id, id, t)?;
                forward(speed)?;
            }
            freeze_from(p, sheet_id, c.view(), t)?;
        }
        return Ok(());
    }
    let edit = |p: &Project, c: Timed<&Clip>| {
        let c = &under(p, sheet_id, c.id, t)?;
        match has_keys(c) {
            true => section_speed_edit(p, c.view(), t, speed, fit),
            false => plain_speed_edit(p, c.view(), speed, fit, Some(t)),
        }
    };
    repace(p, sheet_id, ids, fit, edit, |_, _| {})
}

fn freeze_edit(c: Timed<&Clip>, t: i64, hold: i64, fit: Refit) -> Timed {
    let (mut map, skip) = sections(&c);
    let mut u = skip + t - c.start;
    if map[index(&map, u)].speed < 0.0 {
        if t == c.start {
            let next = split(&mut map, skip + 1);
            let from = map[next].from;
            for x in &mut map[..next] {
                x.at -= 1;
            }
            for x in &mut map[next..] {
                x.at += hold;
            }
            map[next].ease = None;
            map.insert(
                next,
                Section {
                    at: skip,
                    from,
                    speed: 0.0,
                    ease: None,
                },
            );
            let mut n = with(c, map, skip);
            if fit != Refit::Keep {
                n.duration += hold;
            }
            return n;
        }
        u += 1;
    }
    let i = split(&mut map, u);
    let s = map[i];
    map[i] = Section {
        at: u,
        from: s.from,
        speed: 0.0,
        ease: None,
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
    let mut n = with(c, map, skip);
    if fit != Refit::Keep {
        n.duration += hold;
    }
    n
}

pub fn freeze(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    t: i64,
    ripple: Option<bool>,
    across: bool,
) -> Result<()> {
    let fit = Refit::of(p, ripple, across);
    let hold = (2.0 * p.fps().as_f64()).round() as i64;
    let mut rest = Vec::new();
    let mut tail_back = Vec::new();
    for id in speed_leads(p, sheet_id, ids) {
        let is_tail_back = fit == Refit::Keep
            && p.clip(sheet_id, id)
                .is_some_and(|c| t > c.start && t == c.end() - 1 && c.speed_at(t) < 0.0);
        if is_tail_back {
            tail_back.push(id);
        } else {
            rest.push(id);
        }
    }
    if !rest.is_empty() || tail_back.is_empty() {
        let edit = |p: &Project, c: Timed<&Clip>| {
            let n = freeze_edit(under(p, sheet_id, c.id, t)?.view(), t, hold, fit);
            Ok((n, "with a freeze frame".into()))
        };
        repace(p, sheet_id, &rest, fit, edit, |_, _| {})?;
    }
    for id in tail_back {
        let c = under(p, sheet_id, id, t)?;
        freeze_from(p, sheet_id, c.view(), t)?;
    }
    Ok(())
}

fn turned(p: &Project, c: Timed<&Clip>, t: i64) -> Result<(Timed, String)> {
    let speed = -c.speed_at(t);
    if !has_keys(&c) {
        return plain_speed_edit(p, c, speed, Refit::Keep, Some(t));
    }
    let (mut map, skip) = sections(&c);
    let i = index(&map, skip + t - c.start);
    let s = map[i];
    match map.get(i + 1).copied() {
        Some(n) if i == 0 => map[0].from = n.from - (n.at - s.at) as f64 * speed,
        Some(n) => {
            let shift = s.from + (n.at - s.at) as f64 * speed - n.from;
            for x in &mut map[i + 1..] {
                x.from += shift;
            }
        }
        None => {}
    }
    map[i].speed = speed;
    let n = with(c, map, skip);
    let how = if speed < 0.0 { "backward" } else { "forward" };
    if check_trimmed(p, &c, &n).is_err() {
        return Err(Error::invalid(format!(
            "{} has no media to play this section {how}: the turn needs frames \
             the media doesn't have",
            c.id
        )));
    }
    Ok((n, how.into()))
}

pub fn reverse(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    t: i64,
    backward: bool,
) -> Result<()> {
    let mut leads = Vec::new();
    for id in speed_leads(p, sheet_id, ids) {
        let v = under(p, sheet_id, id, t)?.speed_at(t);
        if v == 0.0 {
            return Err(Error::invalid(format!(
                "the section of {id} under {} is a freeze frame: it has no direction",
                p.timecode(t)
            )));
        }
        if (v < 0.0) != backward {
            leads.push(id);
        }
    }
    repace(
        p,
        sheet_id,
        &leads,
        Refit::Keep,
        |p, c| turned(p, c, t),
        |_, _| {},
    )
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

pub fn section_eases(c: Timed<&Clip>, t: i64) -> Option<(Ease, Vec<Ease>)> {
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

pub fn ease(p: &mut Project, sheet_id: &SheetId, ids: &[ClipId], t: i64, ease: Ease) -> Result<()> {
    let (first, last) = sides(ease);
    let edit = |p: &Project, c: Timed<&Clip>| {
        let c = &under(p, sheet_id, c.id, t)?;
        keyed(c)?;
        let (mut map, skip) = sections(c);
        let i = index(&map, skip + t - c.start);
        let no_key = |side: &str| {
            Error::invalid(format!(
                "the section of {} under {} has no speed keyframe at its {side}",
                c.id,
                p.timecode(t)
            ))
        };
        if first && i == 0 {
            return Err(no_key("start"));
        }
        if last && i + 1 == map.len() {
            return Err(no_key("end"));
        }
        let edges = [skip, skip + c.duration];
        if i > 0 {
            eased(p, &mut map, i, first, edges);
        }
        if i + 1 < map.len() {
            eased(p, &mut map, i + 1, last, edges);
        }
        Ok((with(c.view(), map, skip), "with this ease".into()))
    };
    repace(p, sheet_id, ids, Refit::Keep, edit, |_, _| {})
}

pub(crate) fn ease_keyframes(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    pick: &Pick,
    ease: Ease,
) -> Result<()> {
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
    let edit = |p: &Project, c: Timed<&Clip>| {
        let c = &changeable(p, sheet_id, c.id)?;
        keyed(c)?;
        let keys = c.speed.as_ref().map(Speed::keyframes).unwrap_or_default();
        let chosen = picked_as(c.id, c.view().into(), &keys, pick, "speed")?;
        let (mut map, skip) = sections(c);
        let edges = [skip, skip + c.duration];
        for i in 1..map.len() {
            if chosen.contains(&map[i].at) {
                eased(p, &mut map, i, on, edges);
            }
        }
        Ok((with(c.view(), map, skip), "with this ease".into()))
    };
    repace(p, sheet_id, ids, Refit::Keep, edit, |_, _| {})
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

fn grip(p: &Project, sheet_id: &SheetId, id: ClipId, t: i64, to: i64) -> Result<(Timed, Grip)> {
    let c = changeable(p, sheet_id, id)?;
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

fn room(c: &Timed, grip: Grip) -> (i64, i64) {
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

fn moved(p: &Project, c: Timed<&Clip>, grip: Grip, d: i64, slide: bool) -> Result<Timed> {
    let (map, skip) = sections(&c);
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
            line(&c, &mut map, i - 1, left, (k, s))?;
            map[i].at = k;
            line(&c, &mut map, i, (k, s), right)?;
            if map[i].ease.is_some() {
                map[i].ease = None;
                eased(p, &mut map, i, true, [skip, end]);
            }
        }
        Grip::Head => {
            stretched(&c, &mut map, skip, c.duration - d)?;
            start += d;
            duration -= d;
        }
        Grip::Tail => {
            stretched(&c, &mut map, skip, c.duration + d)?;
            duration += d;
        }
    }
    let mut n = with(c, map, skip);
    (n.start, n.duration) = (start, duration);
    Ok(n)
}

pub fn move_keyframe(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    t: i64,
    to: i64,
    slide: bool,
) -> Result<()> {
    let mut why = None;
    let mut targets = Vec::new();
    for lead in speed_leads(p, sheet_id, ids) {
        let mut all = linked::with_ties(p, sheet_id, &[lead]);
        all.sort_by_key(|id| !ids.contains(id));
        let mut held = None;
        for &id in &all {
            match grip(p, sheet_id, id, t, to) {
                Ok(x) => held = held.or(Some(x)),
                Err(e) => {
                    why.get_or_insert(e);
                }
            }
        }
        targets.extend(held);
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
    for (c, g) in targets {
        if p.clip(sheet_id, c.id).is_none() {
            continue;
        }
        let new = moved(p, c.view(), g, d, slide)?;
        let want = new.duration;
        let range = |new: Timed<&Clip>, x: Timed<&Clip>| match g {
            Grip::Key(_) => kept(new, x),
            Grip::Tail if !ids.contains(&x.id) => kept(new, x),
            _ => edges(c.view(), new, x),
        };
        let forms = forms(
            p,
            sheet_id,
            (c.view(), new),
            range,
            |_, _| {},
            "with this move",
        )?;
        if forms[0].duration < want {
            return Err(Error::invalid(format!(
                "{} has no media to play with this move",
                c.id
            )));
        }
        for form in forms {
            over(p, sheet_id, form)?;
        }
    }
    Ok(())
}

pub fn rate_stretch(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    edge: Edge,
    to: i64,
    fit: Refit,
    timing: KeyTiming,
) -> Result<()> {
    let ripples = matches!(fit, Refit::Ripple | Refit::RippleAcross);
    let stretch = Stretch::of(p, sheet_id, id, edge, (false, ripples))?;
    for id in linked::with_ties(p, sheet_id, &[id]) {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let t = p.tracks(sheet_id).at(ti);
        if t.locked && (id == stretch.anchor || paced(p, &t.clips.at(ci))) {
            return Err(Error::invalid(format!("{} is locked", t.place())));
        }
    }
    let length = stretch.length(to);
    let c = stretch.lead;
    let (grip, d) = match edge {
        Edge::Head if ripples => (Grip::Head, c.duration - length),
        Edge::Head => (Grip::Head, (c.duration - length).max(-c.start)),
        Edge::Tail => (Grip::Tail, length - c.duration),
    };
    if to == stretch.at || d == 0 {
        return Ok(());
    }
    let edit = |p: &Project, c: Timed<&Clip>| {
        let mut n = moved(p, c, grip, d, false)?;
        if ripples {
            n.start = c.start;
        }
        Ok((n, "while rate-stretching".into()))
    };
    let fit = if ripples { fit } else { Refit::Overwrite };
    repace(p, sheet_id, &[c.id], fit, edit, |old, new| {
        if timing == KeyTiming::Stretch {
            stretch_clip_keys(&old, new);
        }
    })
}

fn curve_len(c: Timed<&Clip>, want: f64) -> Option<i64> {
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
    let (map, skip) = sections(&c);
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

pub(crate) fn relength(p: &mut Project, sheet_id: &SheetId, id: ClipId, off: bool) -> Result<()> {
    let c = changeable(p, sheet_id, id)?;
    if !has_keys(&c) || c.video {
        return Ok(());
    }
    let mut n = c.clone();
    let len = if off {
        let first = c.sound_at(c.start as f64);
        n.set_source_pos(first);
        (c.sound_at(c.end() as f64) - first).abs().round() as i64
    } else {
        curve_len(n.view(), c.duration as f64).unwrap_or(c.duration)
    };
    n.duration = len.max(1);
    let n = in_media(p, &c, n, "with this mode")?;
    over(p, sheet_id, rekeyed(c.view(), n, |_, _| {}))
}

fn flattened(c: Timed<&Clip>) -> Timed {
    let h = c.heard();
    let (a, b) = (h.sound_at(h.start as f64), h.sound_at(h.end() as f64));
    let lo = a.min(b);
    let mut n = c.cloned();
    n.speed = None;
    n.set_source_pos(lo);
    n.duration = ((a - b).abs().round() as i64).max(1);
    n
}

pub fn clear(p: &mut Project, sheet_id: &SheetId, ids: &[ClipId]) -> Result<()> {
    let ties = linked::with_ties(p, sheet_id, ids);
    let keyed = |p: &Project, id: ClipId| p.clip(sheet_id, id).is_some_and(|c| has_keys(&c));
    if !ties.iter().any(|&id| keyed(p, id)) {
        let id = ties.first().map_or(String::new(), |id| format!("{id}"));
        return Err(Error::invalid(format!("{id} has no speed keyframes")));
    }
    for lead in speed_leads(p, sheet_id, ids) {
        let all = linked::with_ties(p, sheet_id, &[lead]);
        let Some(c) = all
            .into_iter()
            .find(|&id| keyed(p, id))
            .and_then(|id| p.clip(sheet_id, id))
        else {
            continue;
        };
        let c = c.cloned();
        let new = flattened(c.view());
        let range = |new: Timed<&Clip>, x: Timed<&Clip>| edges(c.view(), new, x);
        for form in forms(p, sheet_id, (c.view(), new), range, |_, _| {}, "at 100%")? {
            over(p, sheet_id, form)?;
        }
    }
    for &id in &ties {
        if let Some((ti, ci)) = p.find_clip(sheet_id, id)
            && let Some(a) = p.tracks_mut(sheet_id).clip_mut(ti, ci).audio.as_mut()
        {
            a.elastic_wave = ElasticWave::Off;
        }
    }
    Ok(())
}

fn source_span(c: Timed<&Clip>) -> f64 {
    let pace = c.pace();
    c.runs(c.start, c.end())
        .into_iter()
        .map(|(a, b)| (b - a) as f64 * pace.rate(a - c.start).abs())
        .sum()
}

pub(super) fn paste(
    p: &mut Project,
    sheet_id: &SheetId,
    from: Timed<&Clip>,
    ids: &[ClipId],
    timing: PasteKeyTiming,
    ripple: bool,
) -> Result<()> {
    let takers: Vec<ClipId> = ids
        .iter()
        .copied()
        .filter(|&id| p.clip(sheet_id, id).is_some_and(|c| c.takes_speed()))
        .collect();
    let fit = match ripple {
        true => Refit::Ripple,
        false => Refit::Keep,
    };
    if from.speed.as_ref().is_none_or(|s| s.scalar().is_some()) {
        let speed = from.constant_speed().unwrap_or(1.0);
        return change_speed(
            p,
            sheet_id,
            &takers,
            speed,
            (fit, None),
            KeyTiming::Maintain,
        );
    }
    let (src_map, src_skip) = sections(&from);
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
        return change_speed(
            p,
            sheet_id,
            &takers,
            template[0].1,
            (fit, None),
            KeyTiming::Maintain,
        );
    }
    let src_span = source_span(from);
    for id in linked::with_ties(p, sheet_id, &takers) {
        let (ti, ci) = locate(p, sheet_id, id)?;
        if p.tracks(sheet_id).at(ti).clips.at(ci).unretimed() {
            p.tracks_mut(sheet_id).clip_mut(ti, ci).speed = None;
        }
    }
    let edit = |_: &Project, c: Timed<&Clip>| {
        let raw_span = source_span(c);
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
            speed: template[0].1,
            ..Section::default()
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
        let mut n = c.cloned();
        if (map[0].speed < 0.0) != backward(c) {
            n.set_source_pos(c.sound_at(c.end() as f64));
        }
        let speed = Speed {
            sections: map.into(),
            skip: 0,
            effect: None,
        };
        n.speed = (speed.scalar() != Some(1.0)).then_some(speed);
        voiced(&c, &mut n);
        if ripple && !frozen {
            n.duration = curve_len(n.view(), dst_span).unwrap_or(c.duration).max(1);
        }
        Ok((n, "with this speed".into()))
    };
    repace(p, sheet_id, &takers, fit, edit, |_, _| {})
}
