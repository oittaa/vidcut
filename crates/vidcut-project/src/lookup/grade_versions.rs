use crate::model::{ClipRef, Copied, GradeVersion, Project};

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

pub fn remote<'a, 'b>(
    p: &'a Project,
    c: impl Into<ClipRef<'b>>,
) -> impl Iterator<Item = &'a GradeVersion> {
    let c = c.into();
    let list = p.media(c.media).map(|m| m.remote_versions.iter());
    list.into_iter().flatten().map(Copied::raw)
}
