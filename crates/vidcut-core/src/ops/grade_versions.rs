use std::collections::HashSet;

use crate::error::{Error, Result};
use crate::model::{Grade, GradeVersion, GradeVersions, Project};

use super::grade::{put_whole, whole};
use super::locate;

pub const VERSION_NAMES: usize = 10;

fn unique(clips: &[String]) -> Result<Vec<&String>> {
    if clips.is_empty() {
        return Err(Error::usage("give the clips"));
    }
    let mut seen = HashSet::new();
    Ok(clips.iter().filter(|id| seen.insert(id.as_str())).collect())
}

fn listed(p: &Project, id: &str) -> Result<GradeVersions> {
    whole(p, id)?;
    let (ti, ci) = locate(p, id)?;
    let lone = || GradeVersions {
        local: vec![GradeVersion::default()],
        current: 1,
    };
    Ok(p.tracks[ti].clips[ci].versions.clone().unwrap_or_else(lone))
}

fn put(p: &mut Project, id: &str, v: GradeVersions) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let first = |x: &GradeVersion| x.name.is_empty() || x.name == "Version 1";
    let alone = v.local.len() == 1 && first(&v.local[0]);
    p.tracks[ti].clips[ci].versions = (!alone).then_some(v);
    Ok(())
}

fn index(v: &GradeVersions, id: &str, n: usize) -> Result<usize> {
    match (1..=v.local.len()).contains(&n) {
        true => Ok(n - 1),
        false => Err(Error::not_found(format!(
            "{id} has no version {n}: its versions are 1 to {}",
            v.local.len()
        ))),
    }
}

fn named(name: &str) -> Result<String> {
    match name.trim() {
        "" => Err(Error::usage("give the version a name")),
        n => Ok(n.to_string()),
    }
}

fn switched(p: &mut Project, id: &str, v: &mut GradeVersions, to: usize) -> Result<()> {
    let from = v.current - 1;
    if from == to {
        return Ok(());
    }
    v.local[from].grade = whole(p, id)?;
    let grade = v.local[to].grade.take();
    put_whole(p, id, grade.unwrap_or_else(|| Grade::usual(p.frame_size())))?;
    v.current = to + 1;
    Ok(())
}

pub fn fresh_name(list: &[GradeVersion]) -> String {
    let taken = |n: usize| {
        let name = format!("Version {n}");
        (list.iter().enumerate()).any(|(i, v)| v.shown(i + 1) == name)
    };
    let mut n = list.len() + 1;
    while taken(n) {
        n += 1;
    }
    format!("Version {n}")
}

fn fix_names(list: &mut [GradeVersion]) {
    for (i, v) in list.iter_mut().enumerate() {
        if v.name.is_empty() {
            v.name = format!("Version {}", i + 1);
        }
    }
}

fn first_marks(g: &mut Grade) {
    for d in g.every_node_mut() {
        d.keys.truncate(1);
        for w in &mut d.windows {
            w.keys.truncate(1);
        }
        d.animated = d.is_animated();
    }
}

pub fn add(
    p: &mut Project,
    clips: &[String],
    name: Option<&str>,
    first_mark_only: bool,
) -> Result<()> {
    let name = name.map(named).transpose()?;
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        let live = whole(p, id)?;
        v.local[v.current - 1].grade.clone_from(&live);
        let name = (name.clone()).unwrap_or_else(|| fresh_name(&v.local));
        v.local.push(GradeVersion { name, grade: None });
        v.current = v.local.len();
        if let Some(mut g) = live.filter(|_| first_mark_only) {
            first_marks(&mut g);
            put_whole(p, id, g)?;
        }
        put(p, id, v)?;
    }
    Ok(())
}

pub fn load(p: &mut Project, clips: &[String], n: usize) -> Result<()> {
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        let to = index(&v, id, n)?;
        switched(p, id, &mut v, to)?;
        put(p, id, v)?;
    }
    Ok(())
}

pub fn step(p: &mut Project, clips: &[String], forward: bool) -> Result<()> {
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        let to = match forward {
            true => (v.current < v.local.len()).then_some(v.current),
            false => (v.current > 1).then(|| v.current - 2),
        };
        if let Some(i) = to {
            switched(p, id, &mut v, i)?;
            put(p, id, v)?;
        }
    }
    Ok(())
}

pub fn rename(p: &mut Project, clips: &[String], n: usize, name: &str) -> Result<()> {
    let name = named(name)?;
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        let i = index(&v, id, n)?;
        v.local[i].name.clone_from(&name);
        put(p, id, v)?;
    }
    Ok(())
}

pub fn remove(p: &mut Project, clips: &[String], n: Option<usize>) -> Result<()> {
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        match n {
            Some(n) => {
                let i = index(&v, id, n)?;
                if i + 1 == v.current {
                    return Err(Error::invalid(format!(
                        "version {n} of {id} is in use: load another version first"
                    )));
                }
                fix_names(&mut v.local);
                v.local.remove(i);
                if i + 1 < v.current {
                    v.current -= 1;
                }
            }
            None => kept(&mut v),
        }
        put(p, id, v)?;
    }
    Ok(())
}

pub fn remove_unused(p: &mut Project, clips: &[String]) -> Result<()> {
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        kept(&mut v);
        put(p, id, v)?;
    }
    Ok(())
}

fn kept(v: &mut GradeVersions) {
    fix_names(&mut v.local);
    v.local = vec![v.local.swap_remove(v.current - 1)];
    v.current = 1;
}

pub fn problem(v: &GradeVersions) -> Option<String> {
    if v.local.is_empty() {
        return Some("its grade has no version".into());
    }
    if !(1..=v.local.len()).contains(&v.current) {
        return Some(format!(
            "it uses version {} of {}",
            v.current,
            v.local.len()
        ));
    }
    if v.local[v.current - 1].grade.is_some() {
        return Some("the version in use holds a grade of its own".into());
    }
    if v.local.len() == 1 && v.local[0].name.is_empty() {
        return Some("it lists one version with no name".into());
    }
    let bad = v.local.iter().filter_map(|x| x.grade.as_ref());
    bad.map(super::grade::checked)
        .find_map(|r| r.err())
        .map(|e| format!("a version of its grade: {}", e.message))
}
