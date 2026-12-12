use std::collections::{HashMap, HashSet};

use crate::error::{Error, Result};
use crate::model::TrackView;
use crate::model::Tracks;
use crate::model::{
    Clip, ClipFilter, Grade, GradeNode, GradeTool, Picture, PictureTool, Project, Tool, TrackKind,
};

pub const MODIFIED_HOURS: [u32; 5] = [1, 2, 3, 6, 24];

const HOUR_MS: u64 = 3_600_000;

pub fn check(p: &Project, f: &ClipFilter) -> Result<()> {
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

pub fn source_of(c: Option<&Clip>) -> Option<ClipFilter> {
    let c = c?;
    if let Some(cid) = &c.compound {
        Some(ClipFilter::CommonSource {
            media: None,
            compound: Some(cid.clone()),
        })
    } else if !c.media.is_empty() {
        Some(ClipFilter::CommonSource {
            media: Some(c.media.clone()),
            compound: None,
        })
    } else {
        None
    }
}

pub fn strip<'a>(p: &'a Project, f: Option<&ClipFilter>) -> Vec<(TrackView<'a>, &'a Clip)> {
    strip_at(p, f, crate::editor::now_ms())
}

pub fn strip_at<'a>(
    p: &'a Project,
    f: Option<&ClipFilter>,
    now_ms: u64,
) -> Vec<(TrackView<'a>, &'a Clip)> {
    let picked: Option<HashSet<&str>> = match f {
        Some(ClipFilter::Selected { clips }) => Some(clips.iter().map(String::as_str).collect()),
        _ => None,
    };
    let meets = |c: &Clip| match (&picked, f) {
        (Some(ids), _) => ids.contains(c.id.as_str()),
        (None, f) => f.is_none_or(|f| admits_at(p, c, f, now_ms)),
    };
    let mut clips: Vec<_> = (p.tracks.iter())
        .filter(|t| t.kind == TrackKind::Video && t.video_enabled)
        .flat_map(|t| t.clips.iter().map(move |c| (t, c)))
        .filter(|(_, c)| !c.is_generator() && meets(c))
        .collect();
    clips.sort_by_key(|(t, c)| (c.start, c.end(), t.number()));
    clips
}

pub fn met(p: &Project, f: &ClipFilter, span: (i64, i64)) -> Result<Vec<String>> {
    met_at(p, f, span, crate::editor::now_ms())
}

pub fn met_at(p: &Project, f: &ClipFilter, (a, b): (i64, i64), now_ms: u64) -> Result<Vec<String>> {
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

pub fn span(p: &Project, f: &ClipFilter) -> Result<(i64, i64)> {
    span_at(p, f, crate::editor::now_ms())
}

pub fn span_at(p: &Project, f: &ClipFilter, now_ms: u64) -> Result<(i64, i64)> {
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

pub fn next_expiry(p: &Project, f: &ClipFilter, now_ms: u64) -> Option<u64> {
    let ClipFilter::Modified { hours } = f else {
        return None;
    };
    let window = u64::from(*hours).saturating_mul(HOUR_MS);
    strip_at(p, Some(f), now_ms)
        .into_iter()
        .filter_map(|(_, c)| {
            c.grade_modified
                .map(|t| t.saturating_add(window).saturating_add(1))
        })
        .min()
}

pub fn admits(p: &Project, c: &Clip, f: &ClipFilter) -> bool {
    admits_at(p, c, f, crate::editor::now_ms())
}

pub fn is_graded(c: &Clip) -> bool {
    clip_grades(c.picture.as_deref()).any(|g| g.is_active())
}

pub fn admits_at(p: &Project, c: &Clip, f: &ClipFilter, now_ms: u64) -> bool {
    let picture = c.picture.as_deref();
    let media = p.media(&c.media);
    let graded = || is_graded(c);
    let flagged = |color: Option<&str>| {
        media.is_some_and(|m| match color {
            None => !m.flags.is_empty(),
            Some(want) => m.flags.iter().any(|x| x == want),
        })
    };
    let marked = |color: Option<&str>| {
        let (lo, hi) = c.shown();
        let on_clip = (c.markers.iter())
            .filter(|k| k.at < hi && k.at + k.duration.max(1) > lo)
            .any(|k| color.is_none_or(|x| k.color == x));
        if on_clip {
            return true;
        }
        let Some(m) = media else {
            return false;
        };
        (m.markers.iter())
            .filter(|k| k.at < hi && k.at + k.duration.max(1) > lo)
            .any(|k| color.is_none_or(|x| k.color == x))
    };
    let sizing = |x: &crate::model::Picture| {
        [
            PictureTool::Transform,
            PictureTool::Crop,
            PictureTool::LensCorrection,
        ]
        .into_iter()
        .any(|tool| super::picture::cleared(x, tool) != *x)
    };
    match f {
        ClipFilter::All => true,
        ClipFilter::Selected { clips } => clips.iter().any(|id| id == &c.id),
        ClipFilter::Graded => graded(),
        ClipFilter::Ungraded => !graded(),
        ClipFilter::Composition => {
            (picture.and_then(|x| x.composition.as_ref())).is_some_and(|k| {
                (k.nodes.iter()).any(|n| !matches!(n.tool, Tool::MediaIn | Tool::MediaOut))
            })
        }
        ClipFilter::Modified { hours } => {
            let window = u64::from(*hours).saturating_mul(HOUR_MS);
            c.grade_modified
                .is_some_and(|t| now_ms.saturating_sub(t) <= window)
        }
        ClipFilter::Unrendered => !c.rendered,
        ClipFilter::NoClipColor => c.shown_color(media).is_none(),
        ClipFilter::ClipColor { color } => {
            (c.shown_color(media)).is_some_and(|x| color.as_deref().is_none_or(|want| x == want))
        }
        ClipFilter::NoFlag => !flagged(None),
        ClipFilter::Flagged { color } => flagged(color.as_deref()),
        ClipFilter::NoMarker => !marked(None),
        ClipFilter::Marked { color } => marked(color.as_deref()),
        ClipFilter::Grouped { group } => c.color_group.as_deref() == Some(group.as_str()),
        ClipFilter::Tracked => {
            let stabilized = picture
                .and_then(|x| x.stabilization.as_ref())
                .is_some_and(|s| s.made.is_some());
            let windowed = clip_grades(picture).any(|g| {
                active_nodes(g).any(|d| {
                    d.windows
                        .iter()
                        .any(|w| w.track.as_ref().is_some_and(|t| !t.matrices.is_empty()))
                })
            });
            stabilized || windowed
        }
        ClipFilter::MagicMask => clip_grades(picture).any(|g| {
            active_nodes(g).any(|d| {
                d.magic_mask.as_ref().is_some_and(|m| {
                    !m.clicks.is_empty() || !m.strokes.is_empty() || !m.maps.is_empty()
                })
            })
        }),
        ClipFilter::Effects => picture.is_some_and(|x| !x.effects.is_empty()),
        ClipFilter::OtherRate => media.is_some_and(|m| m.rate(p.fps()) != p.fps()),
        ClipFilter::Sizing => picture.is_some_and(sizing),
        ClipFilter::InputSizing => {
            (picture.and_then(|x| x.input_sizing.as_ref())).is_some_and(|s| s.changes())
        }
        ClipFilter::CommonSource {
            media: want_m,
            compound: want_k,
        } => match (want_m.as_deref(), want_k.as_deref()) {
            (Some(m), None) => !c.media.is_empty() && c.media == m,
            (None, Some(k)) => c.compound.as_deref() == Some(k),
            _ => false,
        },
        ClipFilter::Bin { bin } => clip_bin(p, c) == Some(bin.as_str()),
        ClipFilter::MatteNodes => clip_grades(picture)
            .any(|g| active_nodes(g).any(|d| matches!(d.tool, GradeTool::Matte(_)))),
        ClipFilter::MattesAvailable => {
            !c.media.is_empty() && p.clip_mattes(&c.media).next().is_some()
        }
    }
}

fn clip_grades(picture: Option<&Picture>) -> impl Iterator<Item = &Grade> {
    picture
        .into_iter()
        .flat_map(|x| x.grade.iter().chain(x.pre_clip_grade.iter()))
}

fn active_nodes(g: &Grade) -> impl Iterator<Item = &GradeNode> {
    let mut out = Vec::new();
    let mut stack = vec![g];
    while let Some(cur) = stack.pop() {
        for layer in cur.layers.iter().rev() {
            stack.push(layer);
        }
        for d in &cur.nodes {
            out.push(d);
            if let Some(inner) = d.tool.compound() {
                stack.push(inner);
            }
        }
    }
    out.into_iter()
}

fn clip_bin<'a>(p: &'a Project, c: &'a Clip) -> Option<&'a str> {
    if let Some(cid) = &c.compound {
        p.compound(cid).map(|k| k.bin.as_str()).or_else(|| {
            p.timelines
                .iter()
                .find(|t| t.id == *cid)
                .map(|t| t.bin.as_str())
        })
    } else {
        p.media(&c.media).map(|m| m.bin.as_str())
    }
}

pub fn top_at(clips: &[(TrackView<'_>, &Clip)], at: i64) -> Option<usize> {
    (clips.iter().enumerate())
        .filter(|(_, (_, c))| c.start <= at && at < c.end())
        .max_by_key(|(_, (t, _))| t.number())
        .map(|(i, _)| i)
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

pub fn mark_rendered(p: &mut Project, timeline: &str, clips: &[String]) {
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
        for c in tracks.iter().flat_map(|t| t.clips.iter()) {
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
            |c| c.rendered != rendered.contains(&c.id),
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

type ClipGrade<'a> = (Option<&'a Grade>, Option<&'a Grade>, Option<&'a str>);

fn record_grades<'a>(tracks: &'a Tracks, out: &mut HashMap<&'a str, ClipGrade<'a>>) {
    for c in tracks.iter().flat_map(|t| t.clips.iter()) {
        let g = c.picture.as_ref().and_then(|x| x.grade.as_ref());
        let pre = c.picture.as_ref().and_then(|x| x.pre_clip_grade.as_ref());
        out.insert(c.id.as_str(), (g, pre, c.color_group.as_deref()));
    }
}

pub fn after_edit(before: &Project, after: &mut Project, now_ms: u64) {
    let before_open_tl = before.checked_out_timeline();
    let before_open_k = before.checked_out_compound();
    let mut old_clips: HashMap<&str, ClipGrade<'_>> = HashMap::new();
    record_grades(&before.tracks, &mut old_clips);
    for t in &before.timelines {
        if Some(t.id.as_str()) != before_open_tl {
            record_grades(&t.tracks, &mut old_clips);
        }
    }
    for k in &before.compounds {
        if Some(k.id.as_str()) != before_open_k {
            record_grades(&k.tracks, &mut old_clips);
        }
    }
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
    let apply = |tracks: &mut Tracks| {
        tracks.each_clip(
            |c| old_clips.contains_key(c.id.as_str()),
            |c| {
                let Some(&(old_g, old_pre, old_group)) = old_clips.get(c.id.as_str()) else {
                    return;
                };
                let new_g = c.picture.as_ref().and_then(|x| x.grade.as_ref());
                let new_pre = c.picture.as_ref().and_then(|x| x.pre_clip_grade.as_ref());
                let new_group = c.color_group.as_deref();
                let switched = new_group != old_group
                    && (before_graded(old_group)
                        || new_group.is_some_and(|gid| after_graded_groups.contains(gid)));
                let group_changed =
                    switched || new_group.is_some_and(|gid| changed_groups.contains(gid));
                if new_g != old_g || new_pre != old_pre || group_changed {
                    c.rendered = false;
                    c.grade_modified = Some(now_ms);
                }
            },
        );
    };
    let after_open_tl = after.checked_out_timeline().map(str::to_string);
    let after_open_k = after.checked_out_compound().map(str::to_string);
    apply(&mut after.tracks);
    for t in after.timelines.iter_mut() {
        if after_open_tl.as_deref() != Some(t.id.as_str()) {
            apply(&mut t.tracks);
        }
    }
    for k in after.compounds.iter_mut() {
        if after_open_k.as_deref() != Some(k.id.as_str()) {
            apply(&mut k.tracks);
        }
    }
}
