use std::collections::HashSet;

use crate::model::{
    ClipFilter, ClipRef, Grade, GradeNode, GradeTool, Picture, PictureTool, Project, Tool,
    TrackKind, TrackView,
};

pub const MODIFIED_HOURS: [u32; 5] = [1, 2, 3, 6, 24];

const HOUR_MS: u64 = 3_600_000;

pub fn source_of(c: Option<ClipRef<'_>>) -> Option<ClipFilter> {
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

pub fn strip<'a>(p: &'a Project, f: Option<&ClipFilter>) -> Vec<(TrackView<'a>, ClipRef<'a>)> {
    strip_at(p, f, crate::time::now_ms())
}

pub fn strip_at<'a>(
    p: &'a Project,
    f: Option<&ClipFilter>,
    now_ms: u64,
) -> Vec<(TrackView<'a>, ClipRef<'a>)> {
    let picked: Option<HashSet<&str>> = match f {
        Some(ClipFilter::Selected { clips }) => Some(clips.iter().map(String::as_str).collect()),
        _ => None,
    };
    let meets = |c: ClipRef<'_>| match (&picked, f) {
        (Some(ids), _) => ids.contains(c.id.as_str()),
        (None, f) => f.is_none_or(|f| admits_at(p, c, f, now_ms)),
    };
    let mut clips: Vec<_> = (p.tracks.iter())
        .filter(|t| t.kind == TrackKind::Video && t.video_enabled)
        .flat_map(|t| t.every_clip().map(move |c| (t, c)))
        .filter(|&(_, c)| !c.is_generator() && meets(c))
        .collect();
    clips.sort_by_key(|(t, c)| (c.start, c.end(), t.number()));
    clips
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

pub fn is_graded<'a>(c: impl Into<ClipRef<'a>>) -> bool {
    let c = c.into();
    clip_grades(c.picture.as_deref()).any(|g| g.is_active())
}

pub fn admits_at<'a>(p: &Project, c: impl Into<ClipRef<'a>>, f: &ClipFilter, now_ms: u64) -> bool {
    let c = c.into();
    let picture = c.picture.as_deref();
    let media = p.media(c.media);
    let graded = || is_graded(c);
    let flagged = |color: Option<&str>| {
        media.is_some_and(|m| match color {
            None => !m.flags.is_empty(),
            Some(want) => m.flags.iter().any(|x| x == want),
        })
    };
    let marked = |color: Option<&str>| {
        super::clip_markers::shown(p, c).any(|k| color.is_none_or(|want| k.color == want))
    };
    let sizing = |x: &crate::model::Picture| {
        [
            PictureTool::Transform,
            PictureTool::Crop,
            PictureTool::LensCorrection,
        ]
        .into_iter()
        .any(|tool| crate::model::cleared(x, tool) != *x)
    };
    match f {
        ClipFilter::All => true,
        ClipFilter::Selected { clips } => clips.iter().any(|id| id == c.id),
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
            !c.media.is_empty() && p.clip_mattes(c.media).next().is_some()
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

fn clip_bin<'a>(p: &'a Project, c: ClipRef<'_>) -> Option<&'a str> {
    if let Some(cid) = &c.compound {
        p.compound(cid).map(|k| k.bin.as_str()).or_else(|| {
            p.timelines
                .iter()
                .find(|t| t.id == *cid)
                .map(|t| t.bin.as_str())
        })
    } else {
        p.media(c.media).map(|m| m.bin.as_str())
    }
}

pub fn top_at(clips: &[(TrackView<'_>, ClipRef<'_>)], at: i64) -> Option<usize> {
    (clips.iter().enumerate())
        .filter(|(_, (_, c))| c.start <= at && at < c.end())
        .max_by_key(|(_, (t, _))| t.number())
        .map(|(i, _)| i)
}
