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
    let lone = v.local.len() == 1 && v.local[0].name.is_empty();
    p.tracks[ti].clips[ci].versions = (!lone).then_some(v);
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

pub fn add(p: &mut Project, clips: &[String], name: Option<&str>) -> Result<()> {
    let name = name.map(named).transpose()?;
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        v.local[v.current - 1].grade = whole(p, id)?;
        let number = v.local.len() + 1;
        let name = (name.clone()).unwrap_or_else(|| format!("Version {number}"));
        v.local.push(GradeVersion { name, grade: None });
        v.current = number;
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
                v.local.remove(i);
                if i + 1 < v.current {
                    v.current -= 1;
                }
            }
            None => {
                v.local = vec![v.local.swap_remove(v.current - 1)];
                v.current = 1;
            }
        }
        put(p, id, v)?;
    }
    Ok(())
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
