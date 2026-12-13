use std::collections::{HashMap, HashSet};

use crate::edited::{self, EditedClip};
use crate::error::{Error, Result};
use crate::export::FlatPass;
use crate::model::MediaNo;
use crate::model::Tracks;
use crate::model::{Clip, Grade, GradeVersion, GradeVersions, Project, VersionKind};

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

fn lone() -> GradeVersions {
    GradeVersions {
        local: vec![GradeVersion::default()],
        current: 1,
        remote: false,
    }
}

pub fn kind_of(v: &GradeVersions) -> VersionKind {
    match v.remote {
        true => VersionKind::Remote,
        false => VersionKind::Local,
    }
}

fn word(kind: VersionKind) -> &'static str {
    match kind {
        VersionKind::Local => "local",
        VersionKind::Remote => "remote",
    }
}

fn listed(p: &Project, id: &str) -> Result<GradeVersions> {
    whole(p, id)?;
    let (ti, ci) = locate(p, id)?;
    Ok(p.tracks.at(ti).clips[ci]
        .versions
        .clone()
        .unwrap_or_else(lone))
}

fn put(p: &mut Project, id: &str, v: GradeVersions) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let named = |x: &GradeVersion| x.name.is_empty() || x.name == "Version 1";
    let first = |x: &GradeVersion| named(x) && !x.render_disabled && !x.flat_pass;
    let alone = !v.remote && v.local.len() == 1 && first(&v.local[0]);
    p.tracks.clip_mut(ti, ci).versions = (!alone).then_some(v);
    Ok(())
}

fn source(p: &Project, id: &str) -> Result<MediaNo> {
    let (ti, ci) = locate(p, id)?;
    let media = &p.tracks.at(ti).clips[ci].media;
    match p.media.no(media) {
        Some(i) => Ok(i),
        None => Err(Error::invalid(format!(
            "{id} has no media in the pool, which holds remote versions"
        ))),
    }
}

fn count(p: &Project, id: &str, v: &GradeVersions, kind: VersionKind) -> Result<usize> {
    match kind {
        VersionKind::Local => Ok(v.local.len()),
        VersionKind::Remote => Ok(p.media[source(p, id)?].remote_versions.len()),
    }
}

fn index(p: &Project, id: &str, v: &GradeVersions, kind: VersionKind, n: usize) -> Result<usize> {
    let len = count(p, id, v, kind)?;
    let kind = word(kind);
    match ((1..=len).contains(&n), len) {
        (true, _) => Ok(n - 1),
        (false, 0) => Err(Error::not_found(format!("{id} has no {kind} versions"))),
        (false, _) => Err(Error::not_found(format!(
            "{id} has no {kind} version {n}: its {kind} versions are 1 to {len}"
        ))),
    }
}

fn named(name: &str) -> Result<String> {
    match name.trim() {
        "" => Err(Error::usage("give the version a name")),
        n => Ok(n.to_string()),
    }
}

fn stash(p: &mut Project, id: &str, v: &mut GradeVersions) -> Result<()> {
    let live = whole(p, id)?;
    match v.remote {
        false => v.local[v.current - 1].grade = live,
        true => {
            let m = source(p, id)?;
            p.media[m].remote_versions[v.current - 1].grade = live;
        }
    }
    Ok(())
}

fn enter(
    p: &mut Project,
    id: &str,
    v: &mut GradeVersions,
    kind: VersionKind,
    i: usize,
) -> Result<()> {
    let grade = match kind {
        VersionKind::Local => v.local[i].grade.take(),
        VersionKind::Remote => {
            let m = source(p, id)?;
            p.media[m].remote_versions[i].grade.clone()
        }
    };
    v.remote = kind == VersionKind::Remote;
    v.current = i + 1;
    put_whole(p, id, grade.unwrap_or_else(|| Grade::usual(p.frame_size())))
}

fn switched(
    p: &mut Project,
    id: &str,
    v: &mut GradeVersions,
    kind: VersionKind,
    i: usize,
) -> Result<()> {
    if kind_of(v) == kind && v.current == i + 1 {
        return Ok(());
    }
    stash(p, id, v)?;
    enter(p, id, v, kind, i)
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

fn first_marks(grade: Option<Grade>, only: bool) -> Option<Grade> {
    let mut g = grade?;
    if only {
        g.visit_nodes_mut(&mut |d| {
            d.keys.truncate(1);
            for w in &mut d.windows {
                w.keys.truncate(1);
            }
            if let Some(e) = &mut d.effect {
                for c in &mut e.keys {
                    c.keys.truncate(1);
                    c.y.truncate(1);
                }
            }
            d.animated = d.is_animated();
        });
    }
    Some(g)
}

pub fn add(
    p: &mut Project,
    clips: &[String],
    name: Option<&str>,
    kind: Option<VersionKind>,
    first_mark_only: bool,
) -> Result<()> {
    let name = name.map(named).transpose()?;
    let mut made: HashMap<MediaNo, usize> = HashMap::new();
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        let kind = kind.unwrap_or(kind_of(&v));
        stash(p, id, &mut v)?;
        match kind {
            VersionKind::Local => {
                let number = v.local.len() + 1;
                let live = first_marks(whole(p, id)?, first_mark_only);
                let name = (name.clone()).unwrap_or_else(|| fresh_name(&v.local));
                v.local.push(GradeVersion {
                    name,
                    grade: live,
                    ..Default::default()
                });
                enter(p, id, &mut v, kind, number - 1)?;
            }
            VersionKind::Remote => {
                let m = source(p, id)?;
                let number = match made.get(&m) {
                    Some(&n) => n,
                    None => {
                        let list = &p.media[m].remote_versions;
                        let number = list.len() + 1;
                        let fresh = fresh_name(list);
                        let grade = first_marks(whole(p, id)?, first_mark_only);
                        p.media[m].remote_versions.push(GradeVersion {
                            name: (name.clone()).unwrap_or(fresh),
                            grade,
                            ..Default::default()
                        });
                        made.insert(m, number);
                        number
                    }
                };
                enter(p, id, &mut v, kind, number - 1)?;
            }
        }
        put(p, id, v)?;
    }
    Ok(())
}

pub fn load(p: &mut Project, clips: &[String], n: usize, kind: Option<VersionKind>) -> Result<()> {
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        let kind = kind.unwrap_or(kind_of(&v));
        let i = index(p, id, &v, kind, n)?;
        switched(p, id, &mut v, kind, i)?;
        put(p, id, v)?;
    }
    Ok(())
}

pub fn rename(
    p: &mut Project,
    clips: &[String],
    n: usize,
    name: &str,
    kind: Option<VersionKind>,
) -> Result<()> {
    let name = named(name)?;
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        let kind = kind.unwrap_or(kind_of(&v));
        let i = index(p, id, &v, kind, n)?;
        match kind {
            VersionKind::Local => v.local[i].name.clone_from(&name),
            VersionKind::Remote => {
                let m = source(p, id)?;
                p.media[m].remote_versions[i].name.clone_from(&name);
            }
        }
        put(p, id, v)?;
    }
    Ok(())
}

pub fn flag(
    p: &mut Project,
    clips: &[String],
    (n, kind): (usize, Option<VersionKind>),
    (render_disabled, flat_pass): (Option<bool>, Option<bool>),
) -> Result<()> {
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        let kind = kind.unwrap_or(kind_of(&v));
        let i = index(p, id, &v, kind, n)?;
        let x = match kind {
            VersionKind::Local => &mut v.local[i],
            VersionKind::Remote => {
                let m = source(p, id)?;
                &mut p.media[m].remote_versions[i]
            }
        };
        if let Some(on) = render_disabled {
            x.render_disabled = on;
        }
        if let Some(on) = flat_pass {
            x.flat_pass = on;
        }
        put(p, id, v)?;
    }
    Ok(())
}

pub fn in_use<'a>(p: &'a Project, c: &'a Clip) -> Option<&'a GradeVersion> {
    let v = c.versions.as_ref()?;
    let i = v.current.wrapping_sub(1);
    match v.remote {
        false => v.local.get(i),
        true => p.media(&c.media)?.remote_versions.get(i),
    }
}

pub fn is_flat(p: &Project, c: &Clip, how: FlatPass) -> bool {
    match how {
        FlatPass::Off => false,
        FlatPass::Clip => in_use(p, c).is_some_and(|v| v.flat_pass),
        FlatPass::Always => true,
    }
}

pub fn passes(p: &Project, c: &Clip) -> Vec<(VersionKind, usize, String)> {
    let v = c.versions.clone().unwrap_or_else(lone);
    let kind = kind_of(&v);
    let remote = p
        .media(&c.media)
        .map_or(&[][..], |m| m.remote_versions.as_slice());
    let list = match kind {
        VersionKind::Local => v.local.as_slice(),
        VersionKind::Remote => remote,
    };
    (list.iter().enumerate())
        .filter(|(_, x)| !x.render_disabled)
        .map(|(i, x)| (kind, i + 1, x.shown(i + 1)))
        .collect()
}

pub fn rendered_with(p: &mut Project, id: &str, (kind, n): (VersionKind, usize)) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let v = p.tracks.at(ti).clips[ci]
        .versions
        .clone()
        .unwrap_or_else(lone);
    if kind_of(&v) == kind && v.current == n {
        return Ok(());
    }
    load(p, &[id.to_string()], n, Some(kind))
}

pub fn flat_passed(p: &mut Project, how: FlatPass) {
    if how == FlatPass::Always {
        for t in p.timelines.iter_mut() {
            t.grade = None;
        }
    }
    let mut flat: HashSet<String> = HashSet::new();
    each_set(p, |tracks| {
        for c in tracks.iter().flat_map(|t| t.clips.iter()) {
            let graded =
                c.color_group.is_some() || (c.picture.as_ref()).is_some_and(|x| x.grade.is_some());
            if graded && is_flat(p, c, how) {
                flat.insert(c.id.clone());
            }
        }
    });
    if flat.is_empty() {
        return;
    }
    each_set_mut(p, |tracks| {
        for i in 0..tracks.len() {
            if !tracks.at(i).clips.iter().any(|c| flat.contains(&c.id)) {
                continue;
            }
            tracks.clips_mut(i).each(
                |c| flat.contains(&c.id),
                |c| {
                    c.color_group = None;
                    if let Some(mut picture) = c.picture.take() {
                        picture.grade = None;
                        c.picture = (!picture.is_usual()).then_some(picture);
                    }
                },
            );
        }
    });
}

pub fn remove(
    p: &mut Project,
    clips: &[String],
    n: Option<usize>,
    kind: Option<VersionKind>,
) -> Result<()> {
    let mut done = HashSet::new();
    let mut shared = Shared::of(p);
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        match n {
            Some(n) => {
                let kind = kind.unwrap_or(kind_of(&v));
                if kind == VersionKind::Remote && done.contains(&source(p, id)?) {
                    continue;
                }
                let i = index(p, id, &v, kind, n)?;
                if kind_of(&v) == kind && v.current == n {
                    return Err(Error::invalid(format!(
                        "version {n} of {id} is in use: load another version first"
                    )));
                }
                match kind {
                    VersionKind::Local => {
                        fix_names(&mut v.local);
                        v.local.remove(i);
                        if !v.remote && i + 1 < v.current {
                            v.current -= 1;
                        }
                    }
                    VersionKind::Remote => {
                        let m = source(p, id)?;
                        done.insert(m);
                        let len = p.media[m].remote_versions.len();
                        let gone: Vec<bool> = (0..len).map(|at| at == i).collect();
                        dropped(p, m, &gone, &mut shared)?;
                    }
                }
            }
            None => {
                let kinds = match kind {
                    Some(k) => vec![k],
                    None => vec![VersionKind::Local, VersionKind::Remote],
                };
                for each in kinds {
                    match each {
                        VersionKind::Local => local_kept(&mut v),
                        VersionKind::Remote => {
                            let m = match (source(p, id), kind) {
                                (Ok(m), _) => m,
                                (Err(_), None) => continue,
                                (Err(e), Some(_)) => return Err(e),
                            };
                            if done.insert(m) {
                                remote_kept(p, id, m, &mut shared)?;
                            }
                        }
                    }
                }
            }
        }
        put(p, id, v)?;
    }
    shared.renumber(p);
    Ok(())
}

pub fn remove_unused(p: &mut Project, clips: &[String]) -> Result<()> {
    let mut done = HashSet::new();
    let mut shared = Shared::of(p);
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        match v.remote {
            false => local_kept(&mut v),
            true => {
                let m = source(p, id)?;
                if done.insert(m) {
                    remote_kept(p, id, m, &mut shared)?;
                }
            }
        }
        put(p, id, v)?;
    }
    shared.renumber(p);
    Ok(())
}

fn local_kept(v: &mut GradeVersions) {
    fix_names(&mut v.local);
    match v.remote {
        false => {
            v.local = vec![v.local.swap_remove(v.current - 1)];
            v.current = 1;
        }
        true => v.local.clear(),
    }
}

#[derive(Default)]
struct Shared {
    users: HashMap<String, Vec<(String, usize)>>,
    moved: HashMap<String, Vec<usize>>,
}

impl Shared {
    fn of(p: &Project) -> Self {
        let mut out = Self::default();
        each_set(p, |tracks| {
            for c in tracks.iter().flat_map(|t| t.clips.iter()) {
                if let Some(v) = c.versions.as_ref().filter(|v| v.remote) {
                    let on = out.users.entry(c.media.clone()).or_default();
                    on.push((c.id.clone(), v.current));
                }
            }
        });
        out
    }

    fn users(&self, media: &str) -> &[(String, usize)] {
        self.users.get(media).map_or(&[], Vec::as_slice)
    }

    fn renumber(self, p: &mut Project) {
        if self.moved.is_empty() {
            return;
        }
        let to = |c: &Clip| {
            let v = c.versions.as_ref().filter(|v| v.remote)?;
            let to = *self.moved.get(&c.media)?.get(v.current.checked_sub(1)?)?;
            (to != v.current).then_some(to)
        };
        each_set_mut(p, |tracks| {
            for i in 0..tracks.len() {
                if !tracks.at(i).clips.iter().any(|c| to(c).is_some()) {
                    continue;
                }
                tracks.clips_mut(i).each(
                    |c| to(c).is_some(),
                    |c| {
                        if let (Some(n), Some(v)) = (to(c), c.versions.as_mut()) {
                            v.current = n;
                        }
                    },
                );
            }
        });
    }
}

fn remote_kept(p: &mut Project, id: &str, m: MediaNo, shared: &mut Shared) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let own = (p.tracks.at(ti).clips[ci].versions.as_ref())
        .filter(|v| v.remote)
        .map(|v| v.current - 1);
    let mut gone = vec![true; p.media[m].remote_versions.len()];
    let used = shared.users(&p.media[m].id).iter().map(|(_, n)| n - 1);
    for i in own.into_iter().chain(used) {
        if let Some(gone) = gone.get_mut(i) {
            *gone = false;
        }
    }
    dropped(p, m, &gone, shared)?;
    if let Some(first) = own {
        let at = first - gone.iter().take(first).filter(|&&gone| gone).count();
        moved_first(p, m, at, shared);
    }
    Ok(())
}

fn dropped(p: &mut Project, m: MediaNo, gone: &[bool], shared: &mut Shared) -> Result<()> {
    if !gone.contains(&true) {
        return Ok(());
    }
    let media = p.media[m].id.clone();
    fix_names(&mut p.media[m].remote_versions);
    let lost = |n: usize| gone.get(n - 1).is_some_and(|&gone| gone);
    if let Some((c, n)) = shared.users(&media).iter().find(|(_, n)| lost(*n)) {
        return Err(Error::invalid(format!(
            "remote version {n} of {media} is in use by {c}: load another version on it first"
        )));
    }
    let list = std::mem::take(&mut p.media[m].remote_versions);
    let mut kept = Vec::new();
    let mut to = Vec::new();
    for (v, &gone) in list.into_iter().zip(gone) {
        to.push(kept.len() + 1);
        if !gone {
            kept.push(v);
        }
    }
    p.media[m].remote_versions = kept;
    shared.moved.insert(media, to);
    Ok(())
}

fn moved_first(p: &mut Project, m: MediaNo, at: usize, shared: &mut Shared) {
    if at == 0 {
        return;
    }
    let media = p.media[m].id.clone();
    let list = &mut p.media[m].remote_versions;
    fix_names(list);
    let v = list.remove(at);
    list.insert(0, v);
    let len = list.len();
    let to = (shared.moved.entry(media)).or_insert_with(|| (1..=len).collect());
    for n in to {
        *n = match *n - 1 {
            i if i == at => 1,
            i if i < at => *n + 1,
            _ => *n,
        };
    }
}

fn each_set(p: &Project, mut f: impl FnMut(&Tracks)) {
    f(&p.tracks);
    p.timelines.iter().for_each(|t| f(&t.tracks));
    p.compounds.iter().for_each(|k| f(&k.tracks));
}

fn each_set_mut(p: &mut Project, mut f: impl FnMut(&mut Tracks)) {
    f(&mut p.tracks);
    for i in 0..p.timelines.len() {
        f(&mut p.timelines[i].tracks);
    }
    for i in 0..p.compounds.len() {
        f(&mut p.compounds[i].tracks);
    }
}

pub fn to_local(p: &mut Project, clips: &[String], n: Option<usize>) -> Result<()> {
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        let i = match n {
            Some(n) => index(p, id, &v, VersionKind::Remote, n)?,
            None if v.remote => v.current - 1,
            None => return Err(Error::invalid(format!("{id} uses a local version"))),
        };
        stash(p, id, &mut v)?;
        let m = source(p, id)?;
        let grade = p.media[m].remote_versions[i].grade.clone();
        overwrite_last(p, id, &mut v, grade)?;
        put(p, id, v)?;
    }
    Ok(())
}

fn overwrite_last(
    p: &mut Project,
    id: &str,
    v: &mut GradeVersions,
    grade: Option<Grade>,
) -> Result<()> {
    if v.local.is_empty() {
        v.local.push(GradeVersion::default());
    }
    let last = v.local.len() - 1;
    v.local[last].grade = grade;
    v.remote = false;
    v.current = last + 1;
    let grade = v.local[last].grade.take();
    put_whole(p, id, grade.unwrap_or_else(|| Grade::usual(p.frame_size())))
}

pub fn step(p: &mut Project, clips: &[String], forward: bool) -> Result<()> {
    for id in unique(clips)? {
        let mut v = listed(p, id)?;
        let kind = kind_of(&v);
        let len = count(p, id, &v, kind)?;
        let to = match forward {
            true => v.current % len,
            false => (v.current + len - 2) % len,
        };
        switched(p, id, &mut v, kind, to)?;
        put(p, id, v)?;
    }
    Ok(())
}

fn graded(p: &Project, remote: bool) -> Vec<String> {
    let mut out: Vec<(i64, usize, String)> = Vec::new();
    for (ti, t) in p.tracks.iter().enumerate() {
        for c in &t.clips {
            let fits = whole(p, &c.id).is_ok() && (!remote || p.media(&c.media).is_some());
            if fits {
                out.push((c.start, ti, c.id.clone()));
            }
        }
    }
    out.sort();
    out.into_iter().map(|(_, _, id)| id).collect()
}

fn first_remote(p: &mut Project, id: &str) -> Result<MediaNo> {
    let m = source(p, id)?;
    if p.media[m].remote_versions.is_empty() {
        p.media[m].remote_versions.push(GradeVersion::default());
    }
    Ok(m)
}

pub fn use_kind(p: &mut Project, kind: VersionKind) -> Result<()> {
    let clips = graded(p, kind == VersionKind::Remote);
    if clips.is_empty() {
        return Err(Error::invalid(
            "the timeline has no clips that take a grade",
        ));
    }
    for id in &clips {
        let mut v = listed(p, id)?;
        match kind {
            VersionKind::Local if v.local.is_empty() => v.local.push(GradeVersion::default()),
            VersionKind::Local => {}
            VersionKind::Remote => {
                first_remote(p, id)?;
            }
        }
        switched(p, id, &mut v, kind, 0)?;
        put(p, id, v)?;
    }
    Ok(())
}

pub fn copy_all(p: &mut Project, to: VersionKind) -> Result<()> {
    let clips = graded(p, true);
    if clips.is_empty() {
        return Err(Error::invalid(
            "the timeline has no clips with media to grade",
        ));
    }
    let mut done = Vec::new();
    for id in &clips {
        let mut v = listed(p, id)?;
        let m = source(p, id)?;
        match to {
            VersionKind::Local => {
                let grade = match v.remote {
                    true => whole(p, id)?,
                    false => match p.media[m].remote_versions.first() {
                        Some(r) => r.grade.clone(),
                        None => continue,
                    },
                };
                stash(p, id, &mut v)?;
                overwrite_last(p, id, &mut v, grade)?;
            }
            VersionKind::Remote => {
                let grade = match v.remote {
                    false => whole(p, id)?,
                    true => match v.local.first() {
                        Some(l) => l.grade.clone(),
                        None => continue,
                    },
                };
                stash(p, id, &mut v)?;
                first_remote(p, id)?;
                let last = p.media[m].remote_versions.len() - 1;
                p.media[m].remote_versions[last].grade = grade;
                v.remote = true;
                v.current = last + 1;
                done.push((id, m));
            }
        }
        put(p, id, v)?;
    }
    for (id, m) in done {
        let grade = (p.media[m].remote_versions.last()).and_then(|r| r.grade.clone());
        put_whole(p, id, grade.unwrap_or_else(|| Grade::usual(p.frame_size())))?;
    }
    Ok(())
}

pub fn for_new_clip(p: &Project, c: &mut Clip) {
    c.versions = new_versions(p, &c.media, c.video);
}

fn new_versions(p: &Project, media: &str, video: bool) -> Option<GradeVersions> {
    let on = p.settings.remote_versions && video && p.media(media).is_some();
    on.then(|| GradeVersions {
        remote: true,
        ..lone()
    })
}

pub fn imported(
    p: &Project,
    media: &str,
    mut v: GradeVersions,
    own: Option<&Grade>,
) -> GradeVersions {
    let store = p
        .media(media)
        .map_or(&[][..], |m| m.remote_versions.as_slice());
    let shared = store.get(v.current.wrapping_sub(1));
    if !v.remote || shared.is_some_and(|r| r.grade.as_ref() == own) {
        return v;
    }
    let name = fresh_name(&v.local);
    v.local.push(GradeVersion {
        name,
        ..Default::default()
    });
    v.current = v.local.len();
    v.remote = false;
    v
}

pub(super) fn kept(p: &Project, c: &mut Clip) {
    c.versions = (c.versions.take()).map(|v| imported(p, &c.media, v, live(c)));
}

pub fn stores_filled(p: &mut Project) {
    let mut used: Vec<String> = Vec::new();
    each_set(p, |tracks| {
        let clips = tracks.iter().flat_map(|t| t.clips.iter());
        used.extend(clips.filter_map(key).map(|(m, _)| m.to_string()));
    });
    for m in used {
        if let Some(i) = p.media.no(&m)
            && p.media[i].remote_versions.is_empty()
        {
            p.media[i].remote_versions.push(GradeVersion::default());
        }
    }
}

fn live(c: &Clip) -> Option<&Grade> {
    c.picture.as_ref().and_then(|x| x.grade.as_ref())
}

fn key(c: &Clip) -> Option<(&str, usize)> {
    let v = c.versions.as_ref().filter(|v| v.remote)?;
    Some((c.media.as_str(), v.current))
}

pub fn linked(before: &Project, p: &mut Project) {
    let remote = |e: &EditedClip<'_>| e.was.and_then(key).or_else(|| key(e.now)).is_some();
    if p.media.same(&before.media) && !edited::clips(before, p).iter().any(remote) {
        return;
    }
    let mut old: HashMap<&str, ((&str, usize), Option<&Grade>)> = HashMap::new();
    for set in std::iter::once(&before.tracks)
        .chain(before.timelines.iter().map(|t| &t.tracks))
        .chain(before.compounds.iter().map(|k| &k.tracks))
    {
        for c in set.iter().flat_map(|t| t.clips.iter()) {
            if let Some(k) = key(c) {
                old.insert(c.id.as_str(), (k, live(c)));
            }
        }
    }
    let mut edits: Vec<(String, usize, Option<Grade>)> = Vec::new();
    each_set(p, |tracks| {
        for c in tracks.iter().flat_map(|t| t.clips.iter()) {
            let Some((m, n)) = key(c) else {
                continue;
            };
            if let Some(((om, on), og)) = old.get(c.id.as_str())
                && (*om, *on) == (m, n)
                && *og != live(c)
            {
                edits.push((m.to_string(), n, live(c).cloned()));
            }
        }
    });
    stores_filled(p);
    for (m, n, g) in edits {
        if let Some(i) = p.media.no(&m)
            && n <= p.media[i].remote_versions.len()
        {
            p.media[i].remote_versions[n - 1].grade = g;
        }
    }
    let store: HashMap<String, Vec<Option<Grade>>> = (p.media.iter())
        .filter(|m| !m.remote_versions.is_empty())
        .map(|m| {
            let grades = m.remote_versions.iter().map(|v| v.grade.clone());
            (m.id.clone(), grades.collect())
        })
        .collect();
    let want = |c: &Clip| -> Option<Option<Grade>> {
        let (m, n) = key(c)?;
        let g = store.get(m)?.get(n - 1)?;
        (live(c) != g.as_ref()).then(|| g.clone())
    };
    each_set_mut(p, |tracks| {
        for i in 0..tracks.len() {
            if !tracks.at(i).clips.iter().any(|c| want(c).is_some()) {
                continue;
            }
            tracks.clips_mut(i).each(
                |c| want(c).is_some(),
                |c| {
                    if let Some(g) = want(c) {
                        let mut picture = c.picture.take().unwrap_or_default();
                        picture.grade = g;
                        c.picture = (!picture.is_usual()).then_some(picture);
                    }
                },
            );
        }
    });
}

pub fn problem(p: &Project, c: &Clip, v: &GradeVersions) -> Option<String> {
    if v.remote {
        let Some(m) = p.media(&c.media) else {
            return Some("it uses a remote version but has no media".into());
        };
        let Some(r) = m.remote_versions.get(v.current.wrapping_sub(1)) else {
            return Some(format!(
                "it uses remote version {} of {}",
                v.current,
                m.remote_versions.len()
            ));
        };
        if r.grade.as_ref() != live(c) {
            return Some(format!(
                "its grade is not the grade of remote version {}",
                v.current
            ));
        }
    }
    local_problem(v)
}

pub fn local_problem(v: &GradeVersions) -> Option<String> {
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

pub fn store_problem(versions: &[GradeVersion]) -> Option<String> {
    let bad = versions.iter().filter_map(|x| x.grade.as_ref());
    bad.map(super::grade::checked)
        .find_map(|r| r.err())
        .map(|e| format!("a remote version of a grade: {}", e.message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect_keys::Keyed as _;
    use crate::model::{EffectType, EffectValue};

    #[test]
    fn first_marks_truncates_node_effect_keys_and_parallel_y() {
        let mut g = Grade::usual([1920.0, 1080.0]);
        let mut fx = EffectType::Vignette.made();
        fx.put_point(EffectValue::Center, 5, [0.25, 0.35]);
        fx.put_point(EffectValue::Center, 15, [0.75, 0.65]);
        g.nodes[0].effect = Some(fx);

        let kept = first_marks(Some(g), true).unwrap();
        let ch = &kept.nodes[0].effect.as_ref().unwrap().keys[0];
        assert_eq!(ch.keys.len(), 1);
        assert_eq!(ch.keys[0].frame, 5);
        assert_eq!(ch.keys[0].value, 0.25);
        assert_eq!(ch.y, vec![0.35]);
    }
}
