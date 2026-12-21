use crate::model::SheetId;
use std::collections::HashSet;

use crate::model::{
    Clip, ClipFilter, ClipId, Grade, GradeNode, GradeTool, Picture, PictureTool, Project, Timed,
    Tool, TrackKind, TrackView,
};

pub const MODIFIED_HOURS: [u32; 5] = [1, 2, 3, 6, 24];

const HOUR_MS: u64 = 3_600_000;

pub fn source_of(c: Option<&Clip>) -> Option<ClipFilter> {
    let c = c?;
    let (media, compound) = match (c.compound(), c.media()) {
        (Some(cid), _) => (None, Some(cid)),
        (None, Some(m)) => (Some(m), None),
        (None, None) => return None,
    };
    Some(ClipFilter::CommonSource { media, compound })
}

pub fn strip<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    f: Option<&ClipFilter>,
    now_ms: u64,
) -> Vec<(TrackView<'a>, Timed<&'a Clip>)> {
    strip_at(p, sheet_id, f, now_ms)
}

pub fn selected_strip_clips(
    p: &Project,
    sheet_id: &SheetId,
    position: i64,
    selected: &[ClipId],
    now_ms: u64,
) -> Vec<ClipId> {
    let filter = (p.timeline().map(|t| &t.clip_filter)).filter(|f| !f.is_all());
    let clips = strip(p, sheet_id, filter, now_ms);
    let current = top_at(&clips, position);
    (clips.iter().enumerate())
        .filter(|(i, (_, c))| current == Some(*i) || selected.contains(&c.id))
        .map(|(_, (_, c))| c.id)
        .collect()
}

pub fn strip_at<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    f: Option<&ClipFilter>,
    now_ms: u64,
) -> Vec<(TrackView<'a>, Timed<&'a Clip>)> {
    let picked: Option<HashSet<ClipId>> = match f {
        Some(ClipFilter::Selected { clips }) => Some(clips.iter().copied().collect()),
        _ => None,
    };
    let meets = |c: Timed<&Clip>| match (&picked, f) {
        (Some(ids), _) => ids.contains(&c.id),
        (None, f) => f.is_none_or(|f| admits_at(p, c, f, now_ms)),
    };
    let mut clips: Vec<_> = (p.tracks(sheet_id).iter())
        .filter(|t| t.kind == TrackKind::Video && t.video_enabled)
        .flat_map(|t| t.every_clip().map(move |c| (t, c)))
        .filter(|(_, c)| !c.is_generator() && meets(*c))
        .collect();
    clips.sort_by_key(|(t, c)| (c.start, c.end(), t.number()));
    clips
}

pub fn next_expiry(p: &Project, sheet_id: &SheetId, f: &ClipFilter, now_ms: u64) -> Option<u64> {
    let ClipFilter::Modified { hours } = f else {
        return None;
    };
    let window = u64::from(*hours).saturating_mul(HOUR_MS);
    strip_at(p, sheet_id, Some(f), now_ms)
        .into_iter()
        .filter_map(|(_, c)| {
            c.grade_modified
                .map(|t| t.saturating_add(window).saturating_add(1))
        })
        .min()
}

pub fn is_graded(c: &Clip) -> bool {
    clip_grades(c.picture.as_deref()).any(|g| g.is_active())
}

pub fn admits_at(p: &Project, c: Timed<&Clip>, f: &ClipFilter, now_ms: u64) -> bool {
    let picture = c.picture.as_deref();
    let media = p.clip_media(&c);
    let graded = || is_graded(&c);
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
        ClipFilter::Selected { clips } => clips.contains(&c.id),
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
        ClipFilter::Grouped { group } => c.color_group == Some(*group),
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
        } => match (*want_m, *want_k) {
            (Some(m), None) => c.media() == Some(m),
            (None, Some(k)) => c.compound() == Some(k),
            _ => false,
        },
        ClipFilter::Bin { bin } => clip_bin(p, &c) == Some(bin.as_str()),
        ClipFilter::MatteNodes => clip_grades(picture)
            .any(|g| active_nodes(g).any(|d| matches!(d.tool, GradeTool::Matte(_)))),
        ClipFilter::MattesAvailable => c.media().is_some_and(|m| p.clip_mattes(m).next().is_some()),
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
    if let Some(cid) = c.compound() {
        p.played(cid).map(|k| k.bin())
    } else {
        p.clip_media(c).map(|m| m.bin.as_str())
    }
}

pub fn top_at(clips: &[(TrackView<'_>, Timed<&Clip>)], at: i64) -> Option<usize> {
    (clips.iter().enumerate())
        .filter(|(_, (_, c))| c.start <= at && at < c.end())
        .max_by_key(|(_, (t, _))| t.number())
        .map(|(i, _)| i)
}
