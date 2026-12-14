use std::collections::HashSet;

use vidcut_project::edited::{self, Held};
use vidcut_project::error::{Error, Result};
use vidcut_project::lookup::clip_filter::{
    MODIFIED_HOURS, admits_at, source_of, strip, strip_at, top_at,
};
use vidcut_project::model::{ClipFilter, ClipRef, Grade, Project, Tracks};

pub(crate) fn check(p: &Project, f: &ClipFilter) -> Result<()> {
    match f {
        ClipFilter::ClipColor { color: Some(c) } => super::check_clip_color(c),
        ClipFilter::Flagged { color: Some(c) } => super::check_flag(c),
        ClipFilter::Marked { color: Some(c) } => super::check_color(c),
        ClipFilter::Modified { hours } if !MODIFIED_HOURS.contains(hours) => Err(Error::invalid(
            format!("modified hours {hours}: use 1, 2, 3, 6 or 24"),
        )),
        ClipFilter::Grouped { group } if p.color_group(group).is_none() => {
            Err(Error::not_found(format!("no color group {group}")))
        }
        ClipFilter::CommonSource {
            media: None,
            compound: None,
        } => Err(Error::invalid("no clip at the playhead for common source")),
        ClipFilter::CommonSource {
            media: Some(_),
            compound: Some(_),
        } => Err(Error::usage("give media or compound, not both")),
        ClipFilter::CommonSource {
            media: Some(id),
            compound: None,
        } if p.media(id).is_none() => Err(Error::not_found(format!("no media {id}"))),
        ClipFilter::CommonSource {
            media: None,
            compound: Some(id),
        } if p.compound(id).is_none() && p.whole_timeline(id).is_none() => {
            Err(Error::not_found(format!("no compound {id}")))
        }
        ClipFilter::Bin { bin } if !bin.is_empty() && !super::has_bin(p, bin) => {
            Err(Error::not_found(format!("no bin {bin:?}")))
        }
        _ => Ok(()),
    }
}

pub fn resolve(p: &Project, f: &ClipFilter, playhead: Option<i64>) -> ClipFilter {
    match (f, playhead) {
        (
            ClipFilter::CommonSource {
                media: None,
                compound: None,
            },
            Some(at),
        ) => {
            let clips = strip(p, None);
            let current = top_at(&clips, at).map(|i| clips[i].1);
            source_of(current).unwrap_or_else(|| f.clone())
        }
        _ => f.clone(),
    }
}

pub fn met(p: &Project, f: &ClipFilter, span: (i64, i64)) -> Result<Vec<String>> {
    met_at(p, f, span, vidcut_project::time::now_ms())
}

fn met_at(p: &Project, f: &ClipFilter, (a, b): (i64, i64), now_ms: u64) -> Result<Vec<String>> {
    check(p, f)?;
    let ids: Vec<String> = (strip_at(p, Some(f), now_ms).into_iter())
        .filter(|(_, c)| c.start < b && c.end() > a)
        .map(|(_, c)| c.id.clone())
        .collect();
    match ids.is_empty() {
        true => Err(Error::invalid("no clip in the range meets the clip filter")),
        false => Ok(ids),
    }
}

pub(crate) fn span(p: &Project, f: &ClipFilter) -> Result<(i64, i64)> {
    span_at(p, f, vidcut_project::time::now_ms())
}

fn span_at(p: &Project, f: &ClipFilter, now_ms: u64) -> Result<(i64, i64)> {
    if f.is_all() {
        return Err(Error::usage("render filtered needs a clip filter"));
    }
    check(p, f)?;
    let clips = strip_at(p, Some(f), now_ms);
    let a = clips.iter().map(|(_, c)| c.start).min();
    let b = clips.iter().map(|(_, c)| c.end()).max();
    a.zip(b)
        .ok_or_else(|| Error::invalid("no clip meets the clip filter"))
}

pub fn admits<'a>(p: &Project, c: impl Into<ClipRef<'a>>, f: &ClipFilter) -> bool {
    admits_at(p, c, f, vidcut_project::time::now_ms())
}

pub fn prior(p: &Project, at: i64, back: u32) -> Result<(String, String)> {
    let clips = strip(p, p.timeline().map(|t| &t.clip_filter));
    let i = top_at(&clips, at)
        .ok_or_else(|| Error::not_found("no clip of the Thumbnail timeline is at the playhead"))?;
    let current = clips[i].1.id.clone();
    let from = (i.checked_sub(back as usize)).ok_or_else(|| {
        Error::not_found(format!(
            "{current} has no clip {back} places before it in the Thumbnail timeline"
        ))
    })?;
    Ok((clips[from].1.id.clone(), current))
}

pub(crate) fn mark_rendered(p: &mut Project, timeline: &str, clips: &[String]) {
    if clips.is_empty() {
        return;
    }
    let set: HashSet<&str> = clips.iter().map(String::as_str).collect();
    if p.checked_out_timeline() == Some(timeline) {
        p.tracks.each_clip(
            |c| set.contains(c.id.as_str()),
            |c| {
                if set.contains(c.id.as_str()) {
                    c.rendered = true;
                }
            },
        );
        return;
    }
    if let Some(t) = p.timelines.iter_mut().find(|t| t.id == timeline) {
        t.tracks.each_clip(
            |c| set.contains(c.id.as_str()),
            |c| {
                if set.contains(c.id.as_str()) {
                    c.rendered = true;
                }
            },
        );
    }
}

pub fn copy_rendered(from: &Project, to: &mut Project) {
    let mut rendered: HashSet<String> = HashSet::new();
    let from_open_tl = from.checked_out_timeline();
    let from_open_k = from.checked_out_compound();
    let mut collect = |tracks: &Tracks| {
        for c in tracks.every_clip() {
            if c.rendered {
                rendered.insert(c.id.clone());
            }
        }
    };
    collect(&from.tracks);
    for t in &from.timelines {
        if Some(t.id.as_str()) != from_open_tl {
            collect(&t.tracks);
        }
    }
    for k in &from.compounds {
        if Some(k.id.as_str()) != from_open_k {
            collect(&k.tracks);
        }
    }
    let apply = |tracks: &mut Tracks| {
        tracks.each_clip(
            |c| c.rendered != rendered.contains(c.id.as_str()),
            |c| c.rendered = !c.rendered,
        );
    };
    let to_open_tl = to.checked_out_timeline().map(str::to_string);
    let to_open_k = to.checked_out_compound().map(str::to_string);
    apply(&mut to.tracks);
    for t in to.timelines.iter_mut() {
        if to_open_tl.as_deref() != Some(t.id.as_str()) {
            apply(&mut t.tracks);
        }
    }
    for k in to.compounds.iter_mut() {
        if to_open_k.as_deref() != Some(k.id.as_str()) {
            apply(&mut k.tracks);
        }
    }
}

fn own_grades(c: ClipRef<'_>) -> (Option<&Grade>, Option<&Grade>) {
    let picture = c.picture.as_ref();
    let grade = picture.and_then(|x| x.grade.as_ref());
    (grade, picture.and_then(|x| x.pre_clip_grade.as_ref()))
}

pub fn after_edit(before: &Project, after: &mut Project, now_ms: u64) {
    let mut changed_groups: HashSet<String> = HashSet::new();
    let mut after_graded_groups: HashSet<String> = HashSet::new();
    for g in &after.color_groups {
        if g.pre.is_some() || g.post.is_some() {
            after_graded_groups.insert(g.id.clone());
        }
        let same = before
            .color_group(&g.id)
            .map_or(g.pre.is_none() && g.post.is_none(), |old| {
                old.pre == g.pre && old.post == g.post
            });
        if !same {
            changed_groups.insert(g.id.clone());
        }
    }
    let before_graded = |id: Option<&str>| {
        id.and_then(|gid| before.color_group(gid))
            .is_some_and(|g| g.pre.is_some() || g.post.is_some())
    };
    let regraded = |was: ClipRef<'_>, now: ClipRef<'_>| {
        let (old_group, new_group) = (was.color_group.as_deref(), now.color_group.as_deref());
        let switched = new_group != old_group
            && (before_graded(old_group)
                || new_group.is_some_and(|gid| after_graded_groups.contains(gid)));
        switched || own_grades(was) != own_grades(now)
    };
    let mut stale: Vec<(Held, String)> = edited::clips_in(
        before,
        after,
        vidcut_project::model::ColMask::SLOTS
            | vidcut_project::model::ColMask::LABELS
            | vidcut_project::model::ColMask::PICTURE,
    )
    .into_iter()
    .filter(|e| e.was.is_some_and(|was| regraded(was, e.now)))
    .map(|e| (e.held, e.now.id.clone()))
    .collect();
    if !changed_groups.is_empty() {
        for (held, tracks) in edited::tracks(after) {
            let clips = tracks.every_clip();
            let grouped = clips.filter(|c| {
                let group = c.color_group.as_ref();
                group.is_some_and(|g| changed_groups.contains(g))
                    && edited::clip(before, c.id).is_some()
            });
            stale.extend(grouped.map(|c| (held, c.id.clone())));
        }
    }
    for (held, id) in stale {
        let tracks = edited::tracks_mut(after, held);
        if let Some(at) = tracks.find(&id)
            && let Some(no) = tracks
                .at(at.track)
                .row(at.layer)
                .and_then(|r| r.placed_at(at.clip))
                .map(|p| p.no())
        {
            tracks.edit_flags(no, |f| {
                f.rendered = false;
                f.grade_modified = Some(now_ms);
            });
        }
    }
}
