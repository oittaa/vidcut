use std::borrow::Cow;
use std::collections::HashSet;
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_commands::ColorGroupAnswer;
use vidcut_project::grade::GroupGrade;
use vidcut_project::model::{
    Clip, ClipId, ColorGroup, ColorGroupId, Grade, Project, Timed, Tracks,
};

use super::grade;
use vidcut_project::lookup;
use vidcut_project::lookup::color_groups::{of_clip, proposed_name};
use vidcut_project::lookup::grade::GradeOf;

pub(crate) fn grade_of(
    p: &Project,
    sheet_id: &SheetId,
    clip: ClipId,
    side: GroupGrade,
) -> Result<GradeOf> {
    of_clip(p, sheet_id, clip)?;
    Ok(GradeOf::Group(clip, side))
}

pub(crate) fn grades_of(
    p: &Project,
    sheet_id: &SheetId,
    clips: &[ClipId],
    side: GroupGrade,
) -> Result<Vec<GradeOf>> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for &id in clips {
        if seen.insert(of_clip(p, sheet_id, id)?.id) {
            out.push(GradeOf::Group(id, side));
        }
    }
    Ok(out)
}

fn named(name: &str) -> Result<String> {
    match name.trim() {
        "" => Err(Error::usage("give the color group a name")),
        name => Ok(name.to_string()),
    }
}

fn found(p: &Project, id: ColorGroupId) -> Result<&ColorGroup> {
    p.color_group(id)
        .ok_or_else(|| Error::not_found(format!("no color group {id}")))
}

fn joined(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[ClipId],
    group: ColorGroupId,
) -> Result<()> {
    if clips.is_empty() {
        return Err(Error::usage("give the clips"));
    }
    for &id in clips {
        lookup::grade::whole(p, sheet_id, id)?;
    }
    let clips: HashSet<ClipId> = clips.iter().copied().collect();
    p.tracks_mut(sheet_id)
        .each_clip(|c| clips.contains(&c.id), |c| c.color_group = Some(group));
    Ok(())
}

pub fn add(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[ClipId],
    name: Option<&str>,
) -> Result<ColorGroupId> {
    if clips.is_empty() {
        return Err(Error::usage("give the clips"));
    }
    let name = match name {
        Some(n) => named(n)?,
        None => proposed_name(p),
    };
    for &id in clips {
        lookup::grade::whole(p, sheet_id, id)?;
    }
    let id = p.alloc_color_group_id();
    p.color_groups.push(ColorGroup {
        id,
        name,
        pre: None,
        post: None,
        versions: None,
    });
    joined(p, sheet_id, clips, id)?;
    Ok(id)
}

pub fn assign(
    p: &mut Project,
    sheet_id: &SheetId,
    group: ColorGroupId,
    clips: &[ClipId],
) -> Result<()> {
    found(p, group)?;
    joined(p, sheet_id, clips, group)
}

pub fn unassign(p: &mut Project, sheet_id: &SheetId, clips: &[ClipId]) -> Result<()> {
    if clips.is_empty() {
        return Err(Error::usage("give the clips"));
    }
    for &id in clips {
        of_clip(p, sheet_id, id)?;
    }
    let clips: HashSet<ClipId> = clips.iter().copied().collect();
    p.tracks_mut(sheet_id)
        .each_clip(|c| clips.contains(&c.id), |c| c.color_group = None);
    Ok(())
}

pub fn rename(p: &mut Project, group: ColorGroupId, name: &str) -> Result<()> {
    let name = named(name)?;
    found(p, group)?;
    if let Some(g) = p.color_group_mut(group) {
        g.name = name;
    }
    Ok(())
}

fn left(tracks: &mut Tracks, group: ColorGroupId) {
    tracks.each_clip(|c| c.color_group == Some(group), |c| c.color_group = None);
}

pub fn remove(p: &mut Project, group: ColorGroupId) -> Result<()> {
    found(p, group)?;
    p.color_groups.retain(|g| g.id != group);
    left(&mut p.draft.tracks, group);
    for t in p.timelines.iter_mut() {
        left(&mut t.sheet.tracks, group);
        if matches!(&t.clip_filter, vidcut_project::model::ClipFilter::Grouped { group: g } if *g == group)
        {
            t.clip_filter = vidcut_project::model::ClipFilter::All;
            if t.render == vidcut_project::model::RenderRange::Filtered {
                t.render = vidcut_project::model::RenderRange::InOut;
            }
        }
    }
    for k in p.compounds.iter_mut() {
        left(&mut k.sheet.tracks, group);
    }
    Ok(())
}

pub fn collapse(p: &mut Project, sheet_id: &SheetId, clips: &[ClipId]) -> Result<()> {
    if clips.is_empty() {
        return Err(Error::usage("give the clips"));
    }
    let mut seen = HashSet::new();
    let clips: Vec<ClipId> = clips
        .iter()
        .copied()
        .filter(|&id| seen.insert(id))
        .collect();
    let frame = p.frame_size();
    let usual = Grade::usual(frame);
    let mut flats = Vec::new();
    for &id in &clips {
        let g = of_clip(p, sheet_id, id)?;
        let own = lookup::grade::stored(p, sheet_id, &GradeOf::Clip(id, 1))?;
        let side = |side| {
            vidcut_project::grade::side_shown(p, g, side, p.fps()).unwrap_or(Cow::Borrowed(&usual))
        };
        let mut flat = side(GroupGrade::Pre).into_owned();
        grade::appended(&mut flat, &own);
        grade::appended(&mut flat, &side(GroupGrade::Post));
        vidcut_project::lookup::grade::checked(&flat)?;
        flats.push(flat);
    }
    for (&id, flat) in clips.iter().zip(&flats) {
        grade::store(p, sheet_id, &GradeOf::Clip(id, 1), flat)?;
    }
    p.tracks_mut(sheet_id)
        .each_clip(|c| seen.contains(&c.id), |c| c.color_group = None);
    Ok(())
}

pub fn get(p: &Project, sheet_id: &SheetId) -> Vec<ColorGroupAnswer> {
    let mut clips: Vec<Timed<&Clip>> = (p.tracks(sheet_id).every_clip())
        .filter(|c| c.color_group.is_some())
        .collect();
    clips.sort_by_key(|c| c.start);
    p.color_groups
        .iter()
        .map(|g| {
            let members: Vec<ClipId> = (clips.iter())
                .filter(|c| c.color_group == Some(g.id))
                .map(|c| c.id)
                .collect();
            let v = lookup::group_versions::listed(g);
            let names: Vec<String> = v.list.into_iter().map(|x| x.name).collect();
            ColorGroupAnswer {
                id: g.id,
                name: g.name.clone(),
                clips: members,
                pre_clip: g.pre.is_some(),
                post_clip: g.post.is_some(),
                versions: names,
                version: v.current,
            }
        })
        .collect()
}
