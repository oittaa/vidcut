use crate::edited;
use crate::effect_keys::Keyed;
use crate::error::{Error, Result};
use crate::model::Tracks;
use crate::model::{Clip, Grade, GradeNode, GradeVersion, Media, Project, SharedNode};
use crate::request::GradeAdd;

use super::grade::{self, GradeOf};

fn found(p: &Project, number: u64) -> Result<&SharedNode> {
    (p.shared_nodes.iter())
        .find(|s| s.number == number)
        .ok_or_else(|| Error::not_found(format!("no shared node {number}")))
}

fn labels_free<'a>(p: &Project, parts: impl IntoIterator<Item = (u64, &'a str)>) -> Result<()> {
    let mut taken: Vec<(u64, &str)> = (p.shared_nodes.iter())
        .map(|s| (s.number, s.node.label.as_str()))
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
    let g = grade::stored(p, of)?;
    let d = g.node(n).ok_or_else(|| grade::no_node(n))?;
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
    let part = found(p, number)?.node.clone();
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
        |d| d.shared == Some(number),
        |d| {
            let mut fresh = GradeNode::corrector(None, d.place, frame);
            fresh.inputs = std::mem::take(&mut d.inputs);
            fresh.key_from = d.key_from;
            *d = fresh;
        },
    );
    Ok(())
}

pub(super) fn took(p: &mut Project, was: &Grade, now: &mut Grade) -> Result<()> {
    let had = |n: u64| was.every_node().any(|d| d.shared == Some(n));
    let changes: Vec<(usize, GradeNode)> = (now.every_node())
        .filter_map(|d| {
            let n = d.shared.filter(|&n| had(n))?;
            let i = p.shared_nodes.iter().position(|s| s.number == n)?;
            let part = d.shared_part();
            (p.shared_nodes[i].node != part).then_some((i, part))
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
                .is_some_and(crate::model::Effect::has_keys))
            && in_group(p, p.shared_nodes[*i].number)
    }) {
        let n = p.shared_nodes[*i].number;
        return Err(Error::invalid(format!(
            "shared node {n} has a copy in a group grade: it has no keyframes"
        )));
    }
    for (i, part) in changes {
        p.shared_nodes[i].node = part;
    }
    synced(p);
    current(p, now);
    Ok(())
}

fn in_group(p: &Project, n: u64) -> bool {
    (p.color_groups.iter())
        .flat_map(|g| g.grades())
        .any(|g| g.every_node().any(|d| d.shared == Some(n)))
}

pub(super) fn current(p: &Project, g: &mut Grade) {
    g.visit_nodes_mut(&mut |d| {
        if d.shared.is_none() {
            return;
        }
        let shared = (p.shared_nodes.iter()).find(|s| Some(s.number) == d.shared);
        match shared {
            Some(s) if s.node != d.shared_part() => d.take_shared(&s.node),
            Some(_) => {}
            None => d.shared = None,
        }
    });
}

pub fn after_edit(before: &Project, p: &mut Project) {
    if before.shared_nodes != p.shared_nodes || edited_stale(before, p) {
        synced(p);
    }
}

fn synced(p: &mut Project) {
    let registry = std::mem::take(&mut p.shared_nodes);
    let part = |n: u64| (registry.iter()).find(|s| s.number == n).map(|s| &s.node);
    let stale =
        |d: &GradeNode| (d.shared).is_some_and(|n| part(n).is_none_or(|s| *s != d.shared_part()));
    each_node(p, stale, |d| match d.shared.and_then(part) {
        Some(s) => d.take_shared(s),
        None => d.shared = None,
    });
    p.shared_nodes = registry;
}

fn edited_stale(before: &Project, p: &Project) -> bool {
    let stale = |d: &GradeNode| {
        d.shared.is_some_and(|n| {
            let held = p.shared_nodes.iter().find(|s| s.number == n);
            held.is_none_or(|s| s.node != d.shared_part())
        })
    };
    let any = |g: &Grade| g.every_node().any(stale);
    let versions = |m: &Media| {
        let mut grades = m.remote_versions.iter().filter_map(|v| v.grade.as_ref());
        grades.any(any)
    };
    let mut clips = edited::clips(before, p).into_iter();
    clips.any(|e| has(e.now, &stale))
        || (p.timelines.iter()).any(|t| t.grade.as_ref().is_some_and(any))
        || p.color_groups.iter().any(|g| g.grades().any(any))
        || !p.media.same(&before.media) && p.media.iter().any(versions)
}

fn has(c: &Clip, pick: &impl Fn(&GradeNode) -> bool) -> bool {
    c.grades().any(|g| g.every_node().any(pick))
}

fn fixed(
    tracks: &mut Tracks,
    pick: &impl Fn(&GradeNode) -> bool,
    fix: &mut impl FnMut(&mut GradeNode),
) {
    for i in 0..tracks.len() {
        if !tracks.at(i).clips.iter().any(|c| has(c, pick)) {
            continue;
        }
        tracks.clips_mut(i).each(
            |c| has(c, pick),
            |c| {
                for g in c.grades_mut() {
                    g.visit_nodes_mut(&mut |d| {
                        if pick(d) {
                            fix(d);
                        }
                    });
                }
            },
        );
    }
}

pub(crate) fn each_node(
    p: &mut Project,
    pick: impl Fn(&GradeNode) -> bool,
    mut fix: impl FnMut(&mut GradeNode),
) {
    let any = |tracks: &Tracks| {
        (tracks.iter())
            .flat_map(|t| t.clips.iter())
            .any(|c| has(c, &pick))
    };
    if any(&p.tracks) {
        fixed(&mut p.tracks, &pick, &mut fix);
    }
    for i in 0..p.timelines.len() {
        if any(&p.timelines[i].tracks) {
            fixed(&mut p.timelines[i].tracks, &pick, &mut fix);
        }
    }
    for i in 0..p.compounds.len() {
        if any(&p.compounds[i].tracks) {
            fixed(&mut p.compounds[i].tracks, &pick, &mut fix);
        }
    }
    for i in 0..p.timelines.len() {
        let holds = |g: &Grade| g.every_node().any(&pick);
        if p.timelines[i].grade.as_ref().is_some_and(holds) {
            let grade = p.timelines[i].grade.as_mut().expect("found above");
            grade.visit_nodes_mut(&mut |d| {
                if pick(d) {
                    fix(d);
                }
            });
        }
    }
    for g in p.color_groups.iter_mut() {
        for grade in g.grades_mut() {
            grade.visit_nodes_mut(&mut |d| {
                if pick(d) {
                    fix(d);
                }
            });
        }
    }
    let holds = |v: &GradeVersion| v.grade.as_ref().is_some_and(|g| g.every_node().any(&pick));
    p.media.each(
        |m| m.remote_versions.iter().any(holds),
        |m| {
            let stored = m.remote_versions.iter_mut();
            for grade in stored.filter_map(|v| v.grade.as_mut()) {
                grade.visit_nodes_mut(&mut |d| {
                    if pick(d) {
                        fix(d);
                    }
                });
            }
        },
    );
}
