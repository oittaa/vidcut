use vidcut_project::error::{Error, Result};
use vidcut_project::model::{ColorGroup, GroupVersion, GroupVersions, Project};

pub const FIRST: &str = "Version 1";

pub fn listed(g: &ColorGroup) -> GroupVersions {
    g.versions.clone().unwrap_or_else(|| GroupVersions {
        list: vec![GroupVersion {
            name: FIRST.to_string(),
            ..Default::default()
        }],
        current: 1,
    })
}

fn put(g: &mut ColorGroup, v: GroupVersions) {
    let alone = v.list.len() == 1 && v.list[0].name == FIRST;
    g.versions = (!alone).then_some(v);
}

fn found<'a>(p: &'a mut Project, id: &str) -> Result<&'a mut ColorGroup> {
    p.color_group_mut(id)
        .ok_or_else(|| Error::not_found(format!("no color group {id}")))
}

fn index(g: &ColorGroup, v: &GroupVersions, n: usize) -> Result<usize> {
    let len = v.list.len();
    match (1..=len).contains(&n) {
        true => Ok(n - 1),
        false => Err(Error::not_found(format!(
            "{} has no version {n}: its versions are 1 to {len}",
            g.id
        ))),
    }
}

fn named(name: &str) -> Result<String> {
    match name.trim() {
        "" => Err(Error::usage("give the version a name")),
        n => Ok(n.to_string()),
    }
}

fn switched(g: &mut ColorGroup, v: &mut GroupVersions, i: usize) {
    if v.current == i + 1 {
        return;
    }
    let left = &mut v.list[v.current - 1];
    left.pre = g.pre.take();
    left.post = g.post.take();
    g.pre = v.list[i].pre.take();
    g.post = v.list[i].post.take();
    v.current = i + 1;
}

pub fn fresh_name(list: &[GroupVersion]) -> String {
    (1..)
        .map(|n| format!("Version {n}"))
        .find(|name| list.iter().all(|v| v.name != *name))
        .expect("a free name")
}

pub fn add(p: &mut Project, group: &str, name: Option<&str>) -> Result<()> {
    let name = name.map(named).transpose()?;
    let g = found(p, group)?;
    let mut v = listed(g);
    let left = &mut v.list[v.current - 1];
    left.pre.clone_from(&g.pre);
    left.post.clone_from(&g.post);
    let name = name.unwrap_or_else(|| fresh_name(&v.list));
    v.list.push(GroupVersion {
        name,
        ..Default::default()
    });
    v.current = v.list.len();
    put(g, v);
    Ok(())
}

pub fn load(p: &mut Project, group: &str, n: usize) -> Result<()> {
    let g = found(p, group)?;
    let mut v = listed(g);
    let i = index(g, &v, n)?;
    switched(g, &mut v, i);
    put(g, v);
    Ok(())
}

pub fn rename(p: &mut Project, group: &str, n: usize, name: &str) -> Result<()> {
    let name = named(name)?;
    let g = found(p, group)?;
    let mut v = listed(g);
    let i = index(g, &v, n)?;
    v.list[i].name = name;
    put(g, v);
    Ok(())
}

pub fn remove(p: &mut Project, group: &str, n: Option<usize>) -> Result<()> {
    let g = found(p, group)?;
    let mut v = listed(g);
    match n {
        Some(n) => {
            let i = index(g, &v, n)?;
            if v.current == n {
                return Err(Error::invalid(format!(
                    "version {n} of {group} is in use: load another version first"
                )));
            }
            v.list.remove(i);
            if i + 1 < v.current {
                v.current -= 1;
            }
        }
        None => {
            let kept = v.list.swap_remove(v.current - 1);
            v.list = vec![kept];
            v.current = 1;
        }
    }
    put(g, v);
    Ok(())
}

pub fn step(p: &mut Project, group: &str, forward: bool) -> Result<()> {
    let g = found(p, group)?;
    let mut v = listed(g);
    let len = v.list.len();
    let i = match forward {
        true => v.current % len,
        false => (v.current + len - 2) % len,
    };
    switched(g, &mut v, i);
    put(g, v);
    Ok(())
}

pub fn problem(g: &ColorGroup) -> Option<String> {
    let v = g.versions.as_ref()?;
    if !(1..=v.list.len()).contains(&v.current) {
        return Some(format!("it uses version {} of {}", v.current, v.list.len()));
    }
    let used = &v.list[v.current - 1];
    if used.pre.is_some() || used.post.is_some() {
        return Some("the version in use holds grades of its own".into());
    }
    if v.list.iter().any(|x| x.name.trim().is_empty()) {
        return Some("a version has no name".into());
    }
    if v.list.len() == 1 && v.list[0].name == FIRST {
        return Some(format!("it lists one version, {FIRST}"));
    }
    None
}
