use vidcut_commands::GradeAdd;
use vidcut_project::edited;
use vidcut_project::effect_keys::Keyed;
use vidcut_project::error::{Error, Result};
use vidcut_project::grade::{current, shared_part};
use vidcut_project::model::{Copied, Grade, GradeNode, GradeVersion, Media, Project, SharedNode};
use vidcut_project::shared::Shared;
use vidcut_project::time::Rational;

use super::grade;
use vidcut_project::lookup;
use vidcut_project::lookup::grade::GradeOf;

fn found(p: &Project, number: u64) -> Result<&SharedNode> {
    (p.shared_nodes.iter())
        .find(|s| s.number == number)
        .ok_or_else(|| Error::not_found(format!("no shared node {number}")))
}

fn labels_free<'a>(p: &Project, parts: impl IntoIterator<Item = (u64, &'a str)>) -> Result<()> {
    let mut taken: Vec<(u64, &str)> = (p.shared_nodes.iter())
        .map(|s| (s.number, s.node.raw().label.as_str()))
        .collect();
    for (n, label) in parts {
        if label.is_empty() {
            return Err(Error::invalid("a shared node needs a label"));
        }
        taken.retain(|(m, _)| *m != n);
        if let Some((m, _)) = taken.iter().find(|(_, l)| *l == label) {
            return Err(Error::invalid(format!(
                "shared node {m} has the label {label:?}"
            )));
        }
        taken.push((n, label));
    }
    Ok(())
}

pub fn share(p: &mut Project, of: &GradeOf, n: u32) -> Result<u64> {
    let g = lookup::grade::stored(p, of)?;
    let d = g.node(n).ok_or_else(|| lookup::grade::no_node(n))?;
    if d.tool.is_mixer() {
        return Err(Error::invalid(format!("node {n} is a mixer")));
    }
    if let Some(s) = d.shared {
        return Err(Error::invalid(format!(
            "node {n} is already shared node {s}"
        )));
    }
    let number = p.next_id.shared;
    let label = match d.label.as_str() {
        "" => format!("Shared Node {number}"),
        _ => d.label.clone(),
    };
    labels_free(p, [(number, label.as_str())])?;
    p.next_id.shared += 1;
    let node = GradeNode {
        locked: true,
        label: label.clone(),
        ..d.shared_part()
    };
    let node = Copied::new(node, p.fps());
    p.shared_nodes.push(SharedNode { number, node });
    grade::edited(p, of, |g| {
        let d = grade::node(g, n)?;
        d.shared = Some(number);
        d.locked = true;
        d.label = label;
        Ok(())
    })?;
    Ok(number)
}

pub fn unshare(p: &mut Project, of: &GradeOf, n: u32) -> Result<()> {
    grade::edited(p, of, |g| {
        let d = grade::node(g, n)?;
        if d.shared.take().is_none() {
            return Err(Error::invalid(format!("node {n} is not a shared node")));
        }
        d.label.clear();
        Ok(())
    })
}

pub fn add(p: &mut Project, of: &GradeOf, after: u32, number: u64) -> Result<u32> {
    let part = shared_part(found(p, number)?, p.fps()).into_owned();
    let added = grade::add(
        p,
        of,
        GradeAdd::Serial,
        (Some(after), None),
        (None, None, None),
    )?;
    let made = (added["node"].as_u64())
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| Error::internal("the new node has no number"))?;
    grade::edited(p, of, |g| {
        let d = grade::node(g, made)?;
        d.take_shared(&part);
        d.shared = Some(number);
        Ok(())
    })?;
    Ok(made)
}

pub fn remove(p: &mut Project, number: u64) -> Result<()> {
    found(p, number)?;
    p.shared_nodes.retain(|s| s.number != number);
    let frame = p.frame_size();
    each_node(
        p,
        |d, _| d.shared == Some(number),
        |d, _| {
            let mut fresh = GradeNode::corrector(None, d.place, frame);
            fresh.inputs = std::mem::take(&mut d.inputs);
            fresh.key_from = d.key_from;
            *d = fresh;
        },
    );
    Ok(())
}

pub(super) fn took(p: &mut Project, was: &Grade, now: &mut Grade) -> Result<()> {
    let fps = p.fps();
    let had = |n: u64| was.every_node().any(|d| d.shared == Some(n));
    let changes: Vec<(usize, GradeNode)> = (now.every_node())
        .filter_map(|d| {
            let n = d.shared.filter(|&n| had(n))?;
            let i = p.shared_nodes.iter().position(|s| s.number == n)?;
            let own = d.shared_part();
            (*shared_part(&p.shared_nodes[i], fps) != own).then_some((i, own))
        })
        .collect();
    if changes.is_empty() {
        return Ok(());
    }
    labels_free(
        p,
        (changes.iter()).map(|(i, part)| (p.shared_nodes[*i].number, part.label.as_str())),
    )?;
    if let Some((i, _)) = (changes.iter()).find(|(i, part)| {
        (!part.keys.is_empty()
            || part
                .effect
                .as_ref()
                .is_some_and(vidcut_project::model::Effect::has_keys))
            && in_group(p, p.shared_nodes[*i].number)
    }) {
        let n = p.shared_nodes[*i].number;
        return Err(Error::invalid(format!(
            "shared node {n} has a copy in a group grade: it has no keyframes"
        )));
    }
    for (i, part) in changes {
        p.shared_nodes[i].node = Copied::new(part, fps);
    }
    synced(p);
    current(p, now, fps);
    Ok(())
}

fn in_group(p: &Project, n: u64) -> bool {
    (p.color_groups.iter())
        .flat_map(|g| g.grades())
        .any(|g| g.raw().every_node().any(|d| d.shared == Some(n)))
}

pub fn after_edit(before: &Project, p: &mut Project) {
    if before.shared_nodes != p.shared_nodes || edited_stale(before, p) {
        synced(p);
    }
}

fn synced(p: &mut Project) {
    let registry = std::mem::take(&mut p.shared_nodes);
    let held = |n: u64, fps| {
        let s = registry.iter().find(|s| s.number == n)?;
        Some(shared_part(s, fps))
    };
    let stale = |d: &GradeNode, fps| {
        (d.shared).is_some_and(|n| held(n, fps).is_none_or(|s| *s != d.shared_part()))
    };
    each_node(p, stale, |d, fps| {
        match d.shared.and_then(|n| held(n, fps)) {
            Some(s) => d.take_shared(&s),
            None => d.shared = None,
        }
    });
    p.shared_nodes = registry;
}

fn edited_stale(before: &Project, p: &Project) -> bool {
    let any = |g: &Grade, fps| {
        g.every_node().any(|d| {
            d.shared.is_some_and(|n| {
                let held = p.shared_nodes.iter().find(|s| s.number == n);
                held.is_none_or(|s| *shared_part(s, fps) != d.shared_part())
            })
        })
    };
    let versions = |m: &Media| {
        let mut grades =
            (m.remote_versions.iter()).filter_map(|v| Some((v, v.raw().grade.as_ref()?)));
        grades.any(|(v, g)| any(g, v.fps()))
    };
    let mut clips = edited::clips(before, p).into_iter().filter(|e| {
        !e.was.is_some_and(|w| {
            let same_pic = match (&w.picture, &e.now.picture) {
                (None, None) => true,
                (Some(a), Some(b)) => Shared::ptr_eq(a, b),
                _ => false,
            };
            same_pic && w.versions == e.now.versions
        })
    });
    clips.any(|e| (e.now.grades()).any(|g| any(g, edited::rate(p, e.held))))
        || (p.timelines.iter()).any(|t| {
            let fps = t.own.map_or(p.settings.fps, |o| o.fps);
            t.grade.as_ref().is_some_and(|g| any(g, fps))
        })
        || (p.color_groups.iter()).any(|g| g.grades().any(|g| any(g.raw(), g.fps())))
        || !p.media.same(&before.media) && p.media.iter().any(versions)
}

pub fn each_node(
    p: &mut Project,
    pick: impl Fn(&GradeNode, Rational) -> bool,
    mut fix: impl FnMut(&mut GradeNode, Rational),
) {
    p.change_clips(
        |c, fps| c.grades().any(|g| picked(&pick, g, fps)),
        |c, fps| (c.grades_mut()).for_each(|g| fix_picked((&pick, &mut fix), g, fps)),
    );
    each_node_off_clips(p, pick, fix);
}

fn picked(pick: &impl Fn(&GradeNode, Rational) -> bool, g: &Grade, fps: Rational) -> bool {
    g.every_node().any(|d| pick(d, fps))
}

fn fix_picked(
    (pick, fix): (
        &impl Fn(&GradeNode, Rational) -> bool,
        &mut impl FnMut(&mut GradeNode, Rational),
    ),
    g: &mut Grade,
    fps: Rational,
) {
    g.visit_nodes_mut(&mut |d| {
        if pick(d, fps) {
            fix(d, fps);
        }
    });
}

pub fn each_node_off_clips(
    p: &mut Project,
    pick: impl Fn(&GradeNode, Rational) -> bool,
    mut fix: impl FnMut(&mut GradeNode, Rational),
) {
    let picked = |g: &Grade, fps| picked(&pick, g, fps);
    let mut fixed = |g: &mut Grade, fps| fix_picked((&pick, &mut fix), g, fps);
    let whole = p.settings.fps;
    for i in 0..p.timelines.len() {
        let fps = p.timelines[i].own.map_or(whole, |o| o.fps);
        let held = p.timelines[i].grade.as_ref();
        if held.is_some_and(|g| picked(g, fps)) {
            p.timelines[i].grade.iter_mut().for_each(|g| fixed(g, fps));
        }
    }
    for g in p.color_groups.iter_mut().flat_map(|g| g.grades_mut()) {
        let fps = g.fps();
        fixed(g.raw_mut(), fps);
    }
    let holds = |v: &Copied<GradeVersion>| {
        let grade = v.raw().grade.as_ref();
        grade.is_some_and(|g| picked(g, v.fps()))
    };
    p.media.each(
        |m| m.remote_versions.iter().any(holds),
        |m| {
            for v in &mut m.remote_versions {
                let fps = v.fps();
                v.raw_mut().grade.iter_mut().for_each(|g| fixed(g, fps));
            }
        },
    );
}
