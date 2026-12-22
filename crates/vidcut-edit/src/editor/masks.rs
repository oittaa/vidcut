use std::collections::HashMap;
use vidcut_project::model::SheetId;

use crate::ops::{self};
use vidcut_base::error::{Error, Result};
use vidcut_commands::{ColorAnswer, ColorCommand, PictureCommand, Request};
use vidcut_project::measure::PlanSpec;
use vidcut_project::model::{ClipId, Played, Project, TimelineId};

use super::looks::{solo_plan, track_start};
use super::resolve::{resolve, resolve_clip, target_of, time_or_playhead};
use super::*;
use vidcut_project::lookup;

pub(super) fn mask_plan(
    p: &Project,
    sheet_id: &SheetId,
    of: &lookup::grade::GradeOf,
    n: u32,
    t: i64,
) -> Result<PlanSpec> {
    let lookup::grade::GradeOf::Clip(id, _) = of else {
        return Err(Error::invalid(
            "the Magic Mask works on the grade of a clip",
        ));
    };
    let c = p
        .clip(sheet_id, *id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if t < c.start || t >= c.end() {
        return Err(Error::invalid(format!(
            "{id} is not at frame {t}: the Magic Mask reads a frame of the clip"
        )));
    }
    let frame = ops::grade::frame_of(p, sheet_id, of, t)?;
    let mut g = lookup::grade::stored(p, sheet_id, of)?
        .at(frame as f64)
        .into_owned();
    let d = g.node_mut(n).ok_or_else(|| lookup::grade::no_node(n))?;
    d.magic_mask = None;
    let input = (d.inputs.first().copied().flatten())
        .ok_or_else(|| Error::invalid(format!("nothing comes into node {n}")))?;
    g.output = Some(input);
    g.alpha = None;
    solo_plan(p, sheet_id, of, (Some(frame), (t, t + 1)), g)
}

pub(super) fn upstream(
    g: &vidcut_project::model::Grade,
    from: Option<vidcut_project::model::GradeLink>,
) -> (
    Option<vidcut_project::model::GradeLink>,
    Vec<vidcut_project::model::GradeNode>,
) {
    let mut order: Vec<u32> = Vec::new();
    let mut queue: std::collections::VecDeque<u32> = from
        .map(|l| l.node)
        .filter(|v| *v > 0)
        .into_iter()
        .collect();
    while let Some(k) = queue.pop_front() {
        if order.contains(&k) {
            continue;
        }
        order.push(k);
        if let Some(d) = g.node(k) {
            let links = d.inputs.iter().flatten().chain(&d.key_from);
            queue.extend(links.map(|l| l.node).filter(|v| *v > 0));
        }
    }
    let renamed = |l: vidcut_project::model::GradeLink| vidcut_project::model::GradeLink {
        node: (order.iter().position(|v| *v == l.node)).map_or(0, |i| i as u32 + 1),
        made: 0,
        ..l
    };
    let nodes = (order.iter().filter_map(|k| g.node(*k)))
        .map(|d| {
            let vidcut_project::model::GradeNode {
                tool,
                mut inputs,
                on,
                place: _,
                label: _,
                keys,
                animated: _,
                key,
                mut key_from,
                key_input,
                qualifier,
                locked: _,
                auto_key: _,
                windows,
                magic_mask,
                effect,
                shared: _,
            } = d.clone();
            for v in inputs.iter_mut().chain([&mut key_from]) {
                *v = v.map(renamed);
            }
            vidcut_project::model::GradeNode {
                tool,
                inputs,
                on,
                place: [0.0, 0.0],
                label: String::new(),
                keys,
                animated: false,
                key,
                key_from,
                key_input,
                qualifier,
                locked: false,
                auto_key: false,
                windows,
                magic_mask,
                effect,
                shared: None,
            }
        })
        .collect();
    (from.map(renamed), nodes)
}

pub(super) fn mask_input(
    p: &Project,
    sheet_id: &SheetId,
    of: &lookup::grade::GradeOf,
    n: u32,
) -> Result<String> {
    let lookup::grade::GradeOf::Clip(id, layer) = of else {
        return Err(Error::invalid(
            "the Magic Mask works on the grade of a clip",
        ));
    };
    let c = p
        .clip(sheet_id, *id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    let g = lookup::grade::stored(p, sheet_id, of)?;
    let d = g.node(n).ok_or_else(|| lookup::grade::no_node(n))?;
    let (from, nodes) = upstream(&g, d.inputs.first().copied().flatten());
    let below = match *layer > 1 {
        true => lookup::grade::whole(p, sheet_id, *id)?.map(|mut w| {
            w.layers.truncate(layer - 2);
            w.kept_layers.clear();
            w
        }),
        false => None,
    };
    let mut picture = c.picture.as_deref().cloned().unwrap_or_default();
    picture.opacity = None;
    picture.opacity_keys.clear();
    picture.composite_mode = None;
    picture.grade = None;
    picture.pre_clip_grade = None;
    let mut clip = c.cloned();
    (clip.start, clip.enabled, clip.picture) = (0, true, None);
    (clip.name, clip.color, clip.color_group) = (None, None, None);
    (clip.link, clip.linked_at, clip.audio) = (None, None, None);
    (clip.render_cache, clip.versions) = (Default::default(), None);
    clip.id = serde::Deserialize::deserialize(serde::de::value::U64Deserializer::<
        serde::de::value::Error,
    >::new(0))
    .expect("zero clip id");
    let media = p.clip_media(&c).map(|m| {
        let mut m = media_seen(m);
        m.id = serde::Deserialize::deserialize(serde::de::value::U64Deserializer::<
            serde::de::value::Error,
        >::new(0))
        .expect("zero media id");
        m
    });
    let s = &p.settings;
    let group = lookup::color_groups::of_clip(p, sheet_id, *id)
        .ok()
        .and_then(|k| k.pre.as_ref());
    let compound = compounds_seen(p, &c);
    #[derive(serde::Serialize)]
    struct MaskSettings<'a> {
        fps: vidcut_project::time::Rational,
        size: [u32; 2],
        timeline_colors: vidcut_project::model::TimelineColors,
        scaling: vidcut_project::model::Scaling,
        resize_filter: vidcut_project::model::ResizeFilter,
        retime: vidcut_project::model::ProjectRetime,
        upscaler: vidcut_project::model::ProjectUpscaler,
        input_lut: &'a Option<std::path::PathBuf>,
    }
    #[derive(serde::Serialize)]
    struct MaskView<'a> {
        settings: MaskSettings<'a>,
        media: &'a Option<vidcut_project::model::Media>,
        compound: &'a CompoundsSeen<'a>,
        clip: &'a vidcut_project::model::Clip,
        picture: &'a vidcut_project::model::Picture,
        group: Option<&'a vidcut_project::model::Copied<vidcut_project::model::Grade>>,
        below: &'a Option<vidcut_project::model::Grade>,
        input: &'a Option<vidcut_project::model::GradeLink>,
        nodes: &'a [vidcut_project::model::GradeNode],
    }
    let view = MaskView {
        settings: MaskSettings {
            fps: s.fps,
            size: [s.width, s.height],
            timeline_colors: s.timeline_colors,
            scaling: s.scaling,
            resize_filter: s.resize_filter,
            retime: s.retime,
            upscaler: s.upscaler,
            input_lut: &s.input_lut,
        },
        media: &media,
        compound: &compound,
        clip: &clip,
        picture: &picture,
        group,
        below: &below,
        input: &from,
        nodes: &nodes,
    };
    Ok(vidcut_project::fingerprint::digest(
        &rmp_serde::to_vec_named(&view).unwrap_or_default(),
    ))
}

pub(super) fn media_seen(m: &vidcut_project::model::Media) -> vidcut_project::model::Media {
    let mut m = m.clone();
    (m.name, m.bin, m.proxy) = (String::new(), String::new(), None);
    (m.marks, m.words, m.markers) = (Default::default(), Vec::new(), Vec::new());
    (m.color, m.camera, m.reel, m.created) = (None, None, None, None);
    (m.scene, m.shot, m.take, m.comment) = (None, None, None, None);
    m.remote_versions = Vec::new();
    m
}

#[derive(serde::Serialize)]
pub(super) struct GroupGrades<'a>(
    vidcut_project::model::ColorGroupId,
    &'a Option<vidcut_project::model::Copied<vidcut_project::model::Grade>>,
    &'a Option<vidcut_project::model::Copied<vidcut_project::model::Grade>>,
);

#[derive(serde::Serialize)]
pub(super) struct CompoundsSeen<'a> {
    tracks: Vec<(
        vidcut_project::time::Rational,
        Vec<vidcut_project::model::Track>,
    )>,
    media: Vec<vidcut_project::model::Media>,
    groups: Vec<GroupGrades<'a>>,
}

pub(super) fn compounds_seen<'a>(
    p: &'a Project,
    c: &vidcut_project::model::Clip,
) -> CompoundsSeen<'a> {
    let mut found: Vec<Played<'_>> = Vec::new();
    let mut media: Vec<vidcut_project::model::Media> = Vec::new();
    let mut groups: Vec<&'a vidcut_project::model::ColorGroup> = Vec::new();
    let mut next: Vec<Played<'_>> = p.clip_played(c).into_iter().collect();
    while let Some(k) = next.pop() {
        if found.iter().any(|f| f.id() == k.id()) {
            continue;
        }
        found.push(k);
        for x in k.contents().tracks.every_clip() {
            next.extend(p.clip_played(x.clip));
            if let Some(m) = p
                .clip_media(x.clip)
                .filter(|m| !media.iter().any(|v| v.id == m.id))
            {
                media.push(media_seen(m));
            }
            if let Some(g) = vidcut_project::grade::acting(p, x.clip)
                .filter(|g| !groups.iter().any(|v| v.id == g.id))
            {
                groups.push(g);
            }
        }
    }
    let tracks = found
        .iter()
        .map(|k| {
            let all = &k.contents().tracks;
            let mut tracks: Vec<_> = all.iter().map(|t| t.to_track()).collect();
            for c in tracks.iter_mut().flat_map(|t| &mut t.clips) {
                c.versions = None;
            }
            (k.sheet().fps, tracks)
        })
        .collect();
    let groups = groups
        .iter()
        .map(|g| GroupGrades(g.id, &g.pre, &g.post))
        .collect();
    CompoundsSeen {
        tracks,
        media,
        groups,
    }
}

pub(super) fn mask_names(
    p: &Project,
    sheet_id: &SheetId,
    (of, n): (&lookup::grade::GradeOf, u32),
    mask: &vidcut_project::model::MagicMask,
) -> Option<Vec<String>> {
    let input = mask_input(p, sheet_id, of, n).ok()?;
    let model = vidcut_project::masks::Size::of(mask.quality).model().id;
    let names = (mask.maps.iter()).map(|m| {
        let (seen, clicks) = match m.from {
            None => (format!("{input}\nframe {}", m.frame), m.frame),
            Some(f) => (format!("{input}\ntrack {f} {}", m.frame), f),
        };
        let points = ops::grade_masks::points(mask, clicks, m.subject);
        vidcut_project::masks::name(model, &seen, &points)
    });
    Some(names.collect())
}

pub(super) fn graded(c: &vidcut_project::model::Clip) -> Option<&vidcut_project::model::Grade> {
    c.picture.as_ref().and_then(|v| v.grade.as_ref())
}

pub(super) fn mask_count(tracks: &vidcut_project::model::Tracks) -> usize {
    let clips = tracks.every_clip();
    let nodes = clips
        .filter_map(|c| graded(c.clip))
        .flat_map(|g| g.every_node());
    nodes.filter(|d| d.magic_mask.is_some()).count()
}

pub fn masked(p: &Project, sheet_id: &SheetId) -> bool {
    let mut sheets =
        std::iter::once(p.tracks(sheet_id)).chain(p.compounds.iter().map(|k| &k.sheet.tracks));
    sheets.any(vidcut_project::model::Tracks::may_be_masked)
}

pub fn masks_refreshed(p: &mut Project, sheet_id: &SheetId) -> bool {
    if !masked(p, sheet_id) {
        return false;
    }
    let mut changed = false;
    for _ in 0..=p.compounds.len() {
        let mut renamed = sheet_refreshed(p, sheet_id);
        for id in played_compounds(p, sheet_id) {
            let mut inside = p.clone();
            let compound = &SheetId::Compound(id);
            if ops::compound::open_alone(&mut inside, id).is_err()
                || !sheet_refreshed(&mut inside, compound)
            {
                continue;
            }
            let fresh: HashMap<ClipId, &vidcut_project::model::Clip> =
                (inside.tracks(compound).every_clip())
                    .map(|f| (f.id, f.clip))
                    .collect();
            if let Some(k) = p.compound_mut(id) {
                k.sheet.tracks.each_clip(
                    |c| fresh.contains_key(&c.id),
                    |c| {
                        if let Some(f) = fresh.get(&c.id) {
                            c.picture = f.picture.clone();
                        }
                    },
                );
            }
            renamed = true;
        }
        if !renamed {
            break;
        }
        changed = true;
    }
    changed
}

pub(super) fn sheet_refreshed(p: &mut Project, sheet_id: &SheetId) -> bool {
    let count = mask_count(p.tracks(sheet_id));
    let mut failed: Vec<(lookup::grade::GradeOf, u32)> = Vec::new();
    let mut renamed = false;
    for _ in 0..count * count + count {
        let Some((of, n, mut mask, names)) = stale_mask(p, sheet_id, &failed) else {
            break;
        };
        for (m, name) in mask.maps.iter_mut().zip(names) {
            m.name = name;
        }
        match ops::grade_masks::put(p, sheet_id, &of, n, mask) {
            Ok(()) => renamed = true,
            Err(_) => failed.push((of, n)),
        }
    }
    renamed
}

pub(super) type StaleMask = (
    lookup::grade::GradeOf,
    u32,
    vidcut_project::model::MagicMask,
    Vec<String>,
);

pub(super) fn stale_mask(
    p: &Project,
    sheet_id: &SheetId,
    failed: &[(lookup::grade::GradeOf, u32)],
) -> Option<StaleMask> {
    for c in p.tracks(sheet_id).every_clip() {
        let Some(whole) = graded(c.clip) else {
            continue;
        };
        for (i, g) in std::iter::once(whole).chain(&whole.layers).enumerate() {
            let of = lookup::grade::GradeOf::Clip(c.id, i + 1);
            for (k, d) in g.nodes.iter().enumerate() {
                let n = k as u32 + 1;
                let Some(mask) = &d.magic_mask else {
                    continue;
                };
                if failed.iter().any(|(o, m)| *o == of && *m == n) {
                    continue;
                }
                let Some(names) = mask_names(p, sheet_id, (&of, n), mask) else {
                    continue;
                };
                if !(mask.maps.iter().map(|m| &m.name)).eq(&names) {
                    return Some((of, n, mask.clone(), names));
                }
            }
        }
    }
    None
}

pub fn masks_made_only(p: &mut Project, has_mask: &dyn Fn(&str) -> bool) {
    let unmade = |d: &vidcut_project::model::GradeNode, _| {
        (d.magic_mask.as_ref()).is_some_and(|m| m.maps.iter().any(|v| !has_mask(&v.name)))
    };
    let unmake = |d: &mut vidcut_project::model::GradeNode, _| {
        let maps = d.magic_mask.iter_mut().flat_map(|m| m.maps.iter_mut());
        for v in maps.filter(|v| !has_mask(&v.name)) {
            v.name = vidcut_project::masks::UNMADE.to_string();
        }
    };
    let on_clips = vidcut_project::edited::tracks(p).any(|(_, t)| t.may_be_masked());
    match on_clips {
        true => ops::shared::each_node(p, unmade, unmake),
        false => ops::shared::each_node_off_clips(p, unmade, unmake),
    }
}

pub(super) fn mask_track_plan(
    p: &Project,
    sheet_id: &SheetId,
    of: &lookup::grade::GradeOf,
    n: u32,
    frames: (i64, i64),
) -> Result<PlanSpec> {
    let lookup::grade::GradeOf::Clip(..) = of else {
        return Err(Error::invalid(
            "the Magic Mask works on the grade of a clip",
        ));
    };
    let mut g = lookup::grade::stored(p, sheet_id, of)?;
    let d = g.node_mut(n).ok_or_else(|| lookup::grade::no_node(n))?;
    d.magic_mask = None;
    let input = (d.inputs.first().copied().flatten())
        .ok_or_else(|| Error::invalid(format!("nothing comes into node {n}")))?;
    g.output = Some(input);
    g.alpha = None;
    solo_plan(p, sheet_id, of, (None, frames), g)
}

#[derive(Debug, Clone)]
pub struct MaskNeed {
    pub plan: PlanSpec,
    pub size: vidcut_project::masks::Size,
    pub subjects: Vec<(String, Vec<vidcut_project::masks::Point>)>,
    pub download: bool,
}

pub(super) struct MaskEdit {
    pub(super) of: lookup::grade::GradeOf,
    pub(super) n: u32,
    pub(super) mask: vidcut_project::model::MagicMask,
    pub(super) needs: Vec<MaskNeed>,
    pub(super) out: ColorAnswer,
}

pub(super) fn mask_edit(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
    has_mask: &dyn Fn(&str) -> bool,
    get_mask: &dyn Fn(&str) -> Option<std::sync::Arc<[f32]>>,
) -> Result<MaskEdit> {
    use ops::grade_masks::{ClickChange, click_changed, click_removed, clicked, mask_of};
    let opened = |target: &vidcut_commands::GradeMaskTarget| {
        let of = target_of(p, sheet_id, target, playhead)?;
        let n = target.node.unwrap_or(1);
        let mask = mask_of(p, sheet_id, &of, n)?;
        Ok::<_, Error>((of, n, mask))
    };
    let (of, n, mut mask, touched, out, download) = match request {
        Request::Color(ColorCommand::GradeMaskClick(vidcut_commands::GradeMaskClick {
            target,
            at,
            place,
            negative,
            subject,
            download,
        })) => {
            let (of, n, mut mask) = opened(target)?;
            let t = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?.ok_or_else(|| {
                Error::usage("grade.mask.click needs `at` (--at): there is no playhead")
            })?;
            let frame = ops::grade::frame_of(p, sheet_id, &of, t)?;
            let (s, click) = clicked(&mut mask, frame, (*place, *negative), *subject, get_mask)?;
            let out = ColorAnswer::GradeMaskClick { subject: s, click };
            (of, n, mask, vec![(frame, s)], out, *download)
        }
        Request::Color(ColorCommand::GradeMaskPaint(vidcut_commands::GradeMaskPaint {
            target,
            at,
            points,
            width,
            subtract,
        })) => {
            let (of, n, mut mask) = opened(target)?;
            if mask.clicks.is_empty() {
                return Err(Error::invalid(format!(
                    "the Magic Mask of node {n} has no click: click first"
                )));
            }
            if points.is_empty() {
                return Err(Error::usage("a stroke needs at least one point"));
            }
            lookup::grade_masks::stroked(points, *width)?;
            if mask.strokes.len() >= vidcut_project::masks::MOST_STROKES {
                return Err(Error::invalid(format!(
                    "a Magic Mask takes {} strokes at most",
                    vidcut_project::masks::MOST_STROKES
                )));
            }
            let t = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?.ok_or_else(|| {
                Error::usage("grade.mask.paint needs `at` (--at): there is no playhead")
            })?;
            let frame = ops::grade::frame_of(p, sheet_id, &of, t)?;
            mask.strokes.push(vidcut_project::model::MaskStroke {
                frame,
                points: points.clone(),
                width: *width,
                subtract: *subtract,
            });
            let out = ColorAnswer::GradeMaskPaint {
                stroke: mask.strokes.len(),
            };
            (of, n, mask, Vec::new(), out, false)
        }
        Request::Color(ColorCommand::GradeMaskSet {
            target,
            reset,
            change: set,
            download,
        }) => {
            let (of, n, mut mask) = opened(target)?;
            let change = ClickChange {
                on: set.on,
                place: set.place,
                negative: set.negative,
            };
            let finesse = ops::grade_masks::FinesseChange {
                mode: set.mode,
                shape: set.shape,
                radius: set.radius,
                iterations: set.iterations,
                blur_radius: set.blur_radius,
                in_out_ratio: set.in_out_ratio,
                black_clip: set.black_clip,
                white_clip: set.white_clip,
            };
            let settings =
                *reset || set.invert.is_some() || set.quality.is_some() || !finesse.is_empty();
            if settings && mask.clicks.is_empty() {
                return Err(Error::invalid(format!(
                    "the Magic Mask of node {n} has no click: click first"
                )));
            }
            if *reset {
                mask.finesse = vidcut_project::model::MaskFinesse::default();
                mask.current = None;
                mask.maps.clear();
            }
            if let Some(v) = set.invert {
                mask.invert = v;
            }
            mask.finesse = ops::grade_masks::finessed(mask.finesse, &finesse)?;
            let quality = set
                .quality
                .or(reset.then_some(vidcut_project::model::MaskQuality::Faster));
            let other = quality.filter(|q| *q != mask.quality);
            let mut touched = match set.click {
                Some(k) => vec![click_changed(&mut mask, k, &change)?],
                None if change != ClickChange::default() => {
                    return Err(Error::usage("`on`, `place` and `negative` need `click`"));
                }
                None if !settings => {
                    return Err(Error::usage(
                        "give `reset`, `invert`, `quality`, a Matte Finesse value or `click`",
                    ));
                }
                None => Vec::new(),
            };
            if let Some(q) = other {
                mask.quality = q;
                mask.current = None;
                mask.strokes.clear();
                if !*reset {
                    touched.extend(mask.clicks.iter().map(|c| (c.frame, c.subject)));
                    touched.sort_unstable();
                    touched.dedup();
                }
            }
            (of, n, mask, touched, ColorAnswer::GradeMaskSet, *download)
        }
        Request::Color(ColorCommand::GradeMaskClear(vidcut_commands::GradeMaskClear {
            target,
            click,
            at,
            from,
            to,
            download,
        })) => {
            let (of, n, mut mask) = opened(target)?;
            let range = match (from, to) {
                (Some(a), Some(b)) => Some((a, b)),
                (None, None) => None,
                _ => return Err(Error::usage("give both `from` and `to`")),
            };
            let touched = match (click, at, range) {
                (Some(k), None, None) => vec![click_removed(&mut mask, *k)?],
                (None, None, Some((a, b))) => {
                    let (a, b) = (
                        resolve(p, sheet_id, a, playhead)?,
                        resolve(p, sheet_id, b, playhead)?,
                    );
                    let gone: Vec<usize> = (mask.clicks.iter().enumerate())
                        .filter(|(_, c)| {
                            lookup::grade_masks::time_at(p, sheet_id, &of, c.frame)
                                .is_ok_and(|t| a <= t && t < b)
                        })
                        .map(|(i, _)| i + 1)
                        .collect();
                    if gone.is_empty() {
                        return Err(Error::not_found(format!(
                            "the Magic Mask of node {n} has no click from {a} up to {b}"
                        )));
                    }
                    let removed: Result<Vec<_>> = (gone.into_iter().rev())
                        .map(|k| click_removed(&mut mask, k))
                        .collect();
                    removed?
                }
                (None, Some(at), None) => {
                    let t = time_or_playhead(p, sheet_id, Some(at), playhead)?
                        .ok_or_else(|| Error::usage("grade.mask.clear needs a frame for `at`"))?;
                    let frame = ops::grade::frame_of(p, sheet_id, &of, t)?;
                    let gone: Vec<usize> = (mask.clicks.iter().enumerate())
                        .filter(|(_, c)| c.frame == frame)
                        .map(|(i, _)| i + 1)
                        .collect();
                    let strokes = mask.strokes.len();
                    mask.strokes.retain(|s| s.frame != frame);
                    if gone.is_empty() && mask.strokes.len() == strokes {
                        return Err(Error::not_found(format!(
                            "the Magic Mask of node {n} has no click or stroke on frame {frame}"
                        )));
                    }
                    let removed: Result<Vec<_>> = (gone.into_iter().rev())
                        .map(|k| click_removed(&mut mask, k))
                        .collect();
                    removed?
                }
                (None, None, None) => {
                    mask = lookup::grade_masks::settings_of(&mask);
                    Vec::new()
                }
                _ => return Err(Error::usage("give one of `click`, `at` and `from`")),
            };
            (of, n, mask, touched, ColorAnswer::GradeMaskClear, *download)
        }
        _ => return Err(Error::invalid("not a Magic Mask request")),
    };
    let needs = mask_maps(
        p,
        sheet_id,
        (&of, n),
        &mut mask,
        &touched,
        download,
        has_mask,
    )?;
    Ok(MaskEdit {
        of,
        n,
        mask,
        needs,
        out,
    })
}

pub(super) fn mask_maps(
    p: &Project,
    sheet_id: &SheetId,
    (of, n): (&lookup::grade::GradeOf, u32),
    mask: &mut vidcut_project::model::MagicMask,
    touched: &[(i64, u32)],
    download: bool,
    has_mask: &dyn Fn(&str) -> bool,
) -> Result<Vec<MaskNeed>> {
    for &(f, _) in touched {
        mask.current = ops::grade_masks::outdated(mask.current, mask.reference, f);
    }
    let current = mask.current;
    mask.maps
        .retain(|m| m.from.is_none() || current.is_some_and(|[a, b]| (a..=b).contains(&m.frame)));
    click_maps(p, sheet_id, (of, n), mask, touched, download, has_mask)
}

pub(super) fn click_maps(
    p: &Project,
    sheet_id: &SheetId,
    (of, n): (&lookup::grade::GradeOf, u32),
    mask: &mut vidcut_project::model::MagicMask,
    touched: &[(i64, u32)],
    download: bool,
    has_mask: &dyn Fn(&str) -> bool,
) -> Result<Vec<MaskNeed>> {
    let size = vidcut_project::masks::Size::of(mask.quality);
    let mut frames: Vec<i64> = touched.iter().map(|v| v.0).collect();
    frames.sort_unstable();
    frames.dedup();
    let input = mask_input(p, sheet_id, of, n)?;
    let mut needs = Vec::new();
    for frame in frames {
        let Ok(t) = lookup::grade_masks::time_at(p, sheet_id, of, frame) else {
            let gone: Vec<u32> = (touched.iter().filter(|v| v.0 == frame).map(|v| v.1)).collect();
            mask.maps
                .retain(|m| m.frame != frame || !gone.contains(&m.subject));
            continue;
        };
        let plan = mask_plan(p, sheet_id, of, n, t)?;
        let seen = format!("{input}\nframe {frame}");
        let mut subjects: Vec<(String, Vec<vidcut_project::masks::Point>)> = Vec::new();
        for &(_, s) in touched.iter().filter(|v| v.0 == frame) {
            mask.maps.retain(|m| m.frame != frame || m.subject != s);
            let points = ops::grade_masks::points(mask, frame, s);
            if points.is_empty() {
                continue;
            }
            let name = vidcut_project::masks::name(size.model().id, &seen, &points);
            if !has_mask(&name) && !subjects.iter().any(|(v, _)| *v == name) {
                subjects.push((name.clone(), points));
            }
            mask.maps.push(vidcut_project::model::MaskMap {
                frame,
                subject: s,
                name,
                from: None,
            });
        }
        if !subjects.is_empty() {
            needs.push(MaskNeed {
                plan,
                size,
                subjects,
                download,
            });
        }
    }
    mask.maps.sort_by_key(|m| (m.frame, m.subject));
    Ok(needs)
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackNeed {
    pub plan: PlanSpec,
    pub size: vidcut_project::masks::Size,
    pub source: std::path::PathBuf,
    pub at: i64,
    pub clip: usize,
    pub backward: bool,
    pub forward: bool,
    pub subjects: Vec<Vec<vidcut_project::masks::Point>>,
    pub later: Vec<(i64, usize, Vec<vidcut_project::masks::Point>)>,
    pub names: Vec<(i64, usize, String)>,
    pub download: bool,
    pub widen: Option<(i64, i64)>,
}

pub(super) struct TrackEdit {
    pub(super) of: lookup::grade::GradeOf,
    pub(super) n: u32,
    pub(super) mask: vidcut_project::model::MagicMask,
    pub(super) needs: Vec<MaskNeed>,
    pub(super) need: Option<TrackNeed>,
    pub(super) out: ColorAnswer,
}

pub(super) fn mask_track(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
    has_mask: &dyn Fn(&str) -> bool,
) -> Result<TrackEdit> {
    let Request::Color(ColorCommand::GradeMaskTrack {
        target,
        way,
        length,
        download,
    }) = request
    else {
        return Err(Error::invalid("not a grade.mask.track request"));
    };
    let of = target_of(p, sheet_id, target, playhead)?;
    let n = target.node.unwrap_or(1);
    let mut mask = ops::grade_masks::mask_of(p, sheet_id, &of, n)?;
    let size = vidcut_project::masks::Size::of(mask.quality);
    let frame = mask.reference.ok_or_else(|| {
        Error::invalid(format!(
            "the Magic Mask of node {n} has no click: click first"
        ))
    })?;
    let lookup::grade::GradeOf::Clip(id, _) = &of else {
        return Err(Error::invalid(
            "the Magic Mask works on the grade of a clip",
        ));
    };
    let c = p
        .clip(sheet_id, *id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    let t = lookup::grade_masks::time_at(p, sheet_id, &of, frame).map_err(|_| {
        Error::invalid(format!(
            "{id} does not show frame {frame}, the reference frame of the Magic Mask"
        ))
    })?;
    let subjects = ops::grade_masks::clicked_subjects(&mask, frame);
    if subjects.is_empty() {
        return Err(Error::invalid(format!(
            "the Magic Mask of node {n} has no click on its reference frame {frame}: click there first"
        )));
    }
    let reach = length.map_or(i64::MAX, i64::from);
    let t0 = match way.backward() {
        true => t.saturating_sub(reach).max(c.start),
        false => t,
    };
    let t1 = match way.forward() {
        true => t.saturating_add(reach).min(c.end() - 1) + 1,
        false => t + 1,
    };
    let source = (p.clip_media(&c).map(|m| m.path.clone())).unwrap_or_default();
    let plan = mask_track_plan(p, sheet_id, &of, n, (t0, t1))?;
    let input = mask_input(p, sheet_id, &of, n)?;
    let mut seen = std::collections::BTreeSet::from([frame]);
    let mut reached = Vec::new();
    for u in (t + 1..t1).chain((t0..t).rev()) {
        let f = ops::grade::frame_of(p, sheet_id, &of, u)?;
        if seen.insert(f) {
            reached.push((u - t0, f));
        }
    }
    let clicked: Vec<Vec<vidcut_project::masks::Point>> = (subjects.iter())
        .map(|s| ops::grade_masks::points(&mask, frame, *s))
        .collect();
    let mut bare: Vec<(i64, u32)> = (std::iter::once(frame).chain(reached.iter().map(|v| v.1)))
        .flat_map(|f| {
            ops::grade_masks::clicked_subjects(&mask, f)
                .into_iter()
                .map(move |s| (f, s))
        })
        .filter(|(f, s)| !(mask.maps.iter()).any(|m| m.frame == *f && m.subject == *s))
        .collect();
    bare.sort_unstable();
    bare.dedup();
    let needs = click_maps(p, sheet_id, (&of, n), &mut mask, &bare, *download, has_mask)?;
    let mut names = Vec::new();
    let mut made = Vec::new();
    let mut later = Vec::new();
    for &(i, f) in &reached {
        for (k, &s) in subjects.iter().enumerate() {
            let points = ops::grade_masks::points(&mask, f, s);
            let stays = !points.is_empty();
            if stays {
                later.push((i, k, points));
            }
            if stays && vidcut_project::masks::RULES.clicked_stays {
                continue;
            }
            let start = ops::grade_masks::track_start(&mask, frame, f, s);
            let looked = format!("{input}\ntrack {start} {f}");
            let carried = ops::grade_masks::points(&mask, start, s);
            let name = vidcut_project::masks::name(size.model().id, &looked, &carried);
            names.push((i, k, name.clone()));
            made.push(vidcut_project::model::MaskMap {
                frame: f,
                subject: s,
                name,
                from: Some(start),
            });
        }
    }
    let over: std::collections::BTreeSet<(i64, u32)> =
        made.iter().map(|m| (m.frame, m.subject)).collect();
    mask.maps.retain(|m| !over.contains(&(m.frame, m.subject)));
    let count = made.len();
    mask.maps.extend(made);
    mask.maps.sort_by_key(|m| (m.frame, m.subject));
    let ends = reached.iter().map(|v| v.1).chain([frame]);
    let (first, last) = (
        ends.clone().min().unwrap_or(frame),
        ends.max().unwrap_or(frame),
    );
    let joined =
        |v: Option<[i64; 2]>| Some(v.map_or([first, last], |[a, b]| [a.min(first), b.max(last)]));
    mask.tracked = joined(mask.tracked);
    mask.current = joined(mask.current);
    let out = ColorAnswer::GradeMaskTrack {
        subjects,
        first,
        last,
        maps: count,
    };
    let need = (!names.is_empty()).then(|| TrackNeed {
        plan,
        size,
        source,
        at: t - t0,
        clip: usize::try_from(c.duration).unwrap_or(0),
        backward: way.backward(),
        forward: way.forward(),
        subjects: clicked,
        later,
        names,
        download: *download,
        widen: None,
    });
    Ok(TrackEdit {
        of,
        n,
        mask,
        needs,
        need,
        out,
    })
}

pub(super) fn mask_retrack(
    p: &mut Project,
    sheet_id: &SheetId,
    download: bool,
    has_mask: &dyn Fn(&str) -> bool,
) -> Result<(usize, Vec<TrackNeed>)> {
    let mut found = Vec::new();
    for c in p.tracks(sheet_id).every_clip().filter(|c| c.enabled) {
        let Some(whole) = graded(c.clip) else {
            continue;
        };
        for (i, g) in std::iter::once(whole).chain(&whole.layers).enumerate() {
            for (k, d) in g.nodes.iter().enumerate() {
                let stale = (d.magic_mask.as_ref()).is_some_and(|m| m.stale().next().is_some());
                if stale {
                    found.push((c.id, i + 1, k as u32 + 1));
                }
            }
        }
    }
    let mut frames = 0;
    let mut needs = Vec::new();
    for (id, layer, node) in found {
        let of = lookup::grade::GradeOf::Clip(id, layer);
        let Ok(mask) = ops::grade_masks::mask_of(p, sheet_id, &of, node) else {
            continue;
        };
        let Some(r) = mask.reference else {
            continue;
        };
        let before = mask.stale().count();
        let ways = [
            (
                vidcut_project::model::TrackWay::Forward,
                mask.stale().filter(|f| *f >= r).max().map(|f| f - r),
            ),
            (
                vidcut_project::model::TrackWay::Backward,
                mask.stale().filter(|f| *f < r).min().map(|f| r - f),
            ),
        ];
        for (way, length) in ways {
            let Some(length) = length.and_then(|v| u32::try_from(v).ok()) else {
                continue;
            };
            let request = Request::Color(ColorCommand::GradeMaskTrack {
                target: vidcut_commands::GradeMaskTarget {
                    clip: Some(vidcut_commands::ClipRef::Id(id)),
                    layer: Some(layer),
                    node: Some(node),
                },
                way,
                length: Some(length),
                download,
            });
            let Ok(edit) = mask_track(p, sheet_id, &request, None, has_mask) else {
                continue;
            };
            needs.extend(edit.need);
            ops::grade_masks::put(p, sheet_id, &edit.of, edit.n, edit.mask)?;
        }
        let after =
            ops::grade_masks::mask_of(p, sheet_id, &of, node).map_or(before, |m| m.stale().count());
        frames += before.saturating_sub(after);
    }
    Ok((frames, needs))
}

pub fn mask_retrack_looks(
    p: &Project,
    sheet_id: &SheetId,
    download: bool,
    has_mask: &dyn Fn(&str) -> bool,
) -> (usize, Vec<TrackNeed>) {
    mask_retrack(&mut p.clone(), sheet_id, download, has_mask).unwrap_or_default()
}

pub fn prepared_for_plan<'a>(
    p: &'a Project,
    spec: &PlanSpec,
    widen: Option<(i64, i64)>,
) -> std::borrow::Cow<'a, Project> {
    let mut owned: Option<Project> = None;
    if let PlanSpec::Solo {
        sheet: SheetId::Compound(id),
        ..
    } = spec
        && p.open_sheet() != SheetId::Compound(*id)
    {
        let mut inside = p.clone();
        if ops::compound::open_alone(&mut inside, *id).is_ok() {
            owned = Some(inside);
        }
    }
    if let Some((lo, hi)) = widen
        && let PlanSpec::Solo { sheet, clip, .. } = spec
    {
        let base = owned.as_ref().unwrap_or(p);
        if let Some(wide) = widened(base, sheet, *clip, (lo, hi)) {
            owned = Some(wide);
        }
    }
    match owned {
        Some(q) => std::borrow::Cow::Owned(q),
        None => std::borrow::Cow::Borrowed(p),
    }
}

pub(crate) fn mask_tracked_calc(p: &Project, calc: &mut CalcCtx<'_>, need: &TrackNeed) -> Ask<()> {
    if need
        .names
        .iter()
        .all(|(_, _, name)| calc.known.masks.has(name))
    {
        return Ok(());
    }
    let prepared = prepared_for_plan(p, &need.plan, need.widen);
    let _ = calc.subject_tracks(&prepared, need)??;
    Ok(())
}

pub fn mask_track_looks(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
    has_mask: &dyn Fn(&str) -> bool,
) -> Vec<TrackNeed> {
    mask_track(p, sheet_id, request, playhead, has_mask)
        .ok()
        .and_then(|e| e.need)
        .into_iter()
        .collect()
}

pub(crate) fn mask_made_calc(p: &Project, calc: &mut CalcCtx<'_>, need: &MaskNeed) -> Ask<()> {
    let points: Vec<Vec<vidcut_project::masks::Point>> =
        need.subjects.iter().map(|(_, p)| p.clone()).collect();
    let prepared = prepared_for_plan(p, &need.plan, None);
    let maps = calc.subject_masks(&prepared, &need.plan, need.size, &points, need.download)??;
    for ((name, _), map) in need.subjects.iter().zip(maps) {
        calc.mask_puts.push((name.clone(), map));
    }
    Ok(())
}

pub(super) fn played_compounds(p: &Project, sheet_id: &SheetId) -> Vec<TimelineId> {
    let mut found: Vec<TimelineId> = Vec::new();
    let mut sheets: Vec<&vidcut_project::model::Tracks> = vec![p.tracks(sheet_id)];
    while let Some(tracks) = sheets.pop() {
        let clips = tracks.every_clip().filter(|c| c.enabled);
        for k in clips.filter_map(|c| p.clip_played(c.clip)) {
            if !found.contains(&k.id()) {
                found.push(k.id());
                sheets.push(k.contents().tracks);
            }
        }
    }
    found
}

pub fn mask_remakes(
    p: &Project,
    sheet_id: &SheetId,
    download: bool,
    has_mask: &dyn Fn(&str) -> bool,
) -> (Vec<MaskNeed>, Vec<TrackNeed>) {
    let mut needs = sheet_remakes(p, sheet_id, download, has_mask);
    for id in played_compounds(p, sheet_id) {
        let mut inside = p.clone();
        if ops::compound::open_alone(&mut inside, id).is_ok() {
            let (clicks, tracks) =
                sheet_remakes(&inside, &SheetId::Compound(id), download, has_mask);
            needs.0.extend(clicks);
            needs.1.extend(tracks);
        }
    }
    needs
}

pub(super) fn track_remake(
    p: &Project,
    sheet_id: &SheetId,
    (of, n): (&lookup::grade::GradeOf, u32),
    mask: &vidcut_project::model::MagicMask,
    (from, download): (i64, bool),
    has_mask: &dyn Fn(&str) -> bool,
) -> Option<TrackNeed> {
    let lookup::grade::GradeOf::Clip(id, _) = of else {
        return None;
    };
    let ours: Vec<&vidcut_project::model::MaskMap> =
        (mask.maps.iter().filter(|m| m.from == Some(from))).collect();
    let missing: Vec<&vidcut_project::model::MaskMap> = (ours.iter().copied())
        .filter(|m| !has_mask(&m.name))
        .collect();
    if !(missing.iter()).any(|m| lookup::grade_masks::time_at(p, sheet_id, of, m.frame).is_ok()) {
        return None;
    }
    let whole = p.clip(sheet_id, *id)?.duration;
    let lo = ours.iter().map(|m| m.frame).chain([from]).min()?;
    let hi = ours.iter().map(|m| m.frame).chain([from]).max()?;
    let wide = widened(p, sheet_id, *id, (lo, hi))?;
    let c = wide.clip(sheet_id, *id)?;
    let plan = mask_track_plan(&wide, sheet_id, of, n, (c.start, c.end())).ok()?;
    let subjects = ops::grade_masks::clicked_subjects(mask, from);
    let clicked: Vec<Vec<vidcut_project::masks::Point>> = (subjects.iter())
        .map(|s| ops::grade_masks::points(mask, from, *s))
        .collect();
    let names: Vec<(i64, usize, String)> = (missing.iter())
        .filter_map(|m| {
            let k = subjects.iter().position(|s| *s == m.subject)?;
            Some((m.frame - lo, k, m.name.clone()))
        })
        .collect();
    let mut later = Vec::new();
    for g in (lo..=hi).filter(|g| *g != from) {
        for (k, &s) in subjects.iter().enumerate() {
            let points = ops::grade_masks::points(mask, g, s);
            if !points.is_empty() {
                later.push((g - lo, k, points));
            }
        }
    }
    let source = (p.clip_media(&c).map(|m| m.path.clone())).unwrap_or_default();
    Some(TrackNeed {
        plan,
        size: vidcut_project::masks::Size::of(mask.quality),
        source,
        at: from - lo,
        clip: usize::try_from(whole).unwrap_or(0),
        backward: lo < from,
        forward: from < hi,
        subjects: clicked,
        later,
        names,
        download,
        widen: Some((lo, hi)),
    })
}

pub(super) fn widened(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    (lo, hi): (i64, i64),
) -> Option<Project> {
    let mut wide = p.clone();
    let (ti, ci) = wide.find_clip(sheet_id, id)?;
    let mut c = wide.tracks_mut(sheet_id).clip_mut(ti, ci);
    let by = lo - c.view().content_at(c.start);
    c.walk(by);
    c.duration = hi - lo + 1;
    drop(c);
    Some(wide)
}

pub(super) fn sheet_remakes(
    p: &Project,
    sheet_id: &SheetId,
    download: bool,
    has_mask: &dyn Fn(&str) -> bool,
) -> (Vec<MaskNeed>, Vec<TrackNeed>) {
    let mut needs = Vec::new();
    let mut tracks = Vec::new();
    let clips = p.tracks(sheet_id).every_clip().filter(|c| c.enabled);
    for c in clips {
        let Some(whole) = c.picture.as_ref().and_then(|v| v.grade.as_ref()) else {
            continue;
        };
        let layers = std::iter::once(whole).chain(&whole.layers);
        for (i, g) in layers.enumerate() {
            let of = lookup::grade::GradeOf::Clip(c.id, i + 1);
            for (k, d) in g.nodes.iter().enumerate() {
                let Some(stored) = &d.magic_mask else {
                    continue;
                };
                let on = (&of, k as u32 + 1);
                let names = mask_names(p, sheet_id, on, stored).unwrap_or_default();
                let mut mask = stored.clone();
                mask.maps = (mask.maps.into_iter().zip(names))
                    .filter(|(m, v)| m.name == *v)
                    .map(|(m, _)| m)
                    .collect();
                let mask = &mask;
                let mut froms: Vec<i64> = (mask.maps.iter())
                    .filter(|m| !has_mask(&m.name))
                    .filter_map(|m| m.from)
                    .collect();
                froms.sort_unstable();
                froms.dedup();
                let remade = froms
                    .into_iter()
                    .filter_map(|f| track_remake(p, sheet_id, on, mask, (f, download), has_mask));
                tracks.extend(remade);
                let missing: Vec<&vidcut_project::model::MaskMap> = (mask.maps.iter())
                    .filter(|m| m.from.is_none() && !has_mask(&m.name))
                    .collect();
                let mut frames: Vec<i64> = missing.iter().map(|m| m.frame).collect();
                frames.sort_unstable();
                frames.dedup();
                for frame in frames {
                    let Ok(t) = lookup::grade_masks::time_at(p, sheet_id, &of, frame) else {
                        continue;
                    };
                    let Ok(plan) = mask_plan(p, sheet_id, &of, k as u32 + 1, t) else {
                        continue;
                    };
                    let mut subjects: Vec<(String, Vec<vidcut_project::masks::Point>)> = Vec::new();
                    for m in missing.iter().filter(|m| m.frame == frame) {
                        let points = ops::grade_masks::points(mask, frame, m.subject);
                        if !points.is_empty() && !subjects.iter().any(|(v, _)| *v == m.name) {
                            subjects.push((m.name.clone(), points));
                        }
                    }
                    if !subjects.is_empty() {
                        needs.push(MaskNeed {
                            plan,
                            size: vidcut_project::masks::Size::of(mask.quality),
                            subjects,
                            download,
                        });
                    }
                }
            }
        }
    }
    (needs, tracks)
}

pub fn mask_looks(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
    has_mask: &dyn Fn(&str) -> bool,
    get_mask: &dyn Fn(&str) -> Option<std::sync::Arc<[f32]>>,
) -> Vec<MaskNeed> {
    mask_edit(p, sheet_id, request, playhead, has_mask, get_mask)
        .map_or_else(|_| Vec::new(), |e| e.needs)
}

pub fn track_looks(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Vec<TrackLook> {
    let Request::Picture(PictureCommand::MotionTrack(vidcut_commands::MotionTrack {
        clip,
        node,
        pattern,
        frame,
        way,
        length,
        download,
    })) = request
    else {
        return Vec::new();
    };
    let id = resolve_clip(p, sheet_id, clip, playhead).ok();
    let on = (node.as_str(), pattern.unwrap_or(1), *frame);
    let start = id.and_then(|id| track_start(p, sheet_id, id, on, playhead, (*way, *length)).ok());
    start
        .map(|(media, _, plan, follow)| (media, plan, follow, *download))
        .into_iter()
        .collect()
}
