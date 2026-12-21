use crate::model::{Clip, Copied, GradeVersion, Project};

pub const VERSION_NAMES: usize = 10;

pub fn fresh_name<'a>(list: impl Iterator<Item = &'a GradeVersion>) -> String {
    let names: Vec<String> = (list.enumerate()).map(|(i, v)| v.shown(i + 1)).collect();
    let taken = |n: usize| names.contains(&format!("Version {n}"));
    let mut n = names.len() + 1;
    while taken(n) {
        n += 1;
    }
    format!("Version {n}")
}

pub fn remote<'a>(p: &'a Project, c: &Clip) -> impl Iterator<Item = &'a GradeVersion> {
    let list = p.clip_media(c).map(|m| m.remote_versions.iter());
    list.into_iter().flatten().map(Copied::raw)
}

pub fn local_problem(v: &crate::model::GradeVersions) -> Option<String> {
    if !v.remote {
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
        let bare = |x: &GradeVersion| x.name.is_empty() && !x.render_disabled && !x.flat_pass;
        if v.local.len() == 1 && bare(&v.local[0]) {
            return Some("it lists one version with no name and no flag".into());
        }
    }
    let bad = v.local.iter().filter_map(|x| x.grade.as_ref());
    bad.map(super::grade::checked)
        .find_map(|r| r.err())
        .map(|e| format!("a version of its grade: {}", e.message))
}

pub fn remote_in_use(c: &Clip) -> Option<usize> {
    c.versions.as_ref().filter(|v| v.remote).map(|v| v.current)
}

pub fn active_version_count(p: &Project, c: &Clip) -> usize {
    match &c.versions {
        Some(v) if v.remote => p
            .clip_media(c)
            .map_or(1, |m| m.remote_versions.len().max(1)),
        Some(v) => v.local.len().max(1),
        None => 1,
    }
}
