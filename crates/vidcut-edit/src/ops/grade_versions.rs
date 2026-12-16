use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use vidcut_project::model::SheetId;

use vidcut_project::edited::{self, EditedClip};
use vidcut_project::error::{Error, Result};
use vidcut_project::export::FlatPass;
use vidcut_project::model::{
    Clip, ClipId, Copied, Grade, GradeVersion, GradeVersions, Media, MediaNo, Project, VersionKind,
};
use vidcut_project::time::Rational;

use super::grade::put_whole;
use vidcut_project::lookup::grade::whole;
use vidcut_project::lookup::grade_versions::{fresh_name, remote};
use vidcut_project::lookup::locate;

fn unique(clips: &[ClipId]) -> Result<Vec<ClipId>> {
    if clips.is_empty() {
        return Err(Error::usage("give the clips"));
    }
    let mut seen = HashSet::new();
    Ok(clips
        .iter()
        .copied()
        .filter(|&id| seen.insert(id))
        .collect())
}

fn lone() -> GradeVersions {
    GradeVersions {
        local: vec![GradeVersion::default()],
        current: 1,
        remote: false,
    }
}

pub(crate) fn kind_of(v: &GradeVersions) -> VersionKind {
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

fn listed(p: &Project, sheet_id: &SheetId, id: ClipId) -> Result<GradeVersions> {
    whole(p, sheet_id, id)?;
    let (ti, ci) = locate(p, sheet_id, id)?;
    Ok(p.tracks(sheet_id).at(ti).clips[ci]
        .versions
        .clone()
        .unwrap_or_else(lone))
}

fn put(p: &mut Project, sheet_id: &SheetId, id: ClipId, v: GradeVersions) -> Result<()> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let named = |x: &GradeVersion| x.name.is_empty() || x.name == "Version 1";
    let first = |x: &GradeVersion| named(x) && !x.render_disabled && !x.flat_pass;
    let alone = !v.remote && v.local.len() == 1 && first(&v.local[0]);
    p.tracks_mut(sheet_id).clip_mut(ti, ci).versions = (!alone).then_some(v);
    Ok(())
}

fn source(p: &Project, sheet_id: &SheetId, id: ClipId) -> Result<MediaNo> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    match (p.media).no(p.tracks(sheet_id).at(ti).clips[ci]
        .media()
        .unwrap_or_default())
    {
        Some(i) => Ok(i),
        None => Err(Error::invalid(format!(
            "{id} has no media in the pool, which holds remote versions"
        ))),
    }
}

fn count(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    v: &GradeVersions,
    kind: VersionKind,
) -> Result<usize> {
    match kind {
        VersionKind::Local => Ok(v.local.len()),
        VersionKind::Remote => Ok(p.media[source(p, sheet_id, id)?].remote_versions.len()),
    }
}

fn index(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    v: &GradeVersions,
    kind: VersionKind,
    n: usize,
) -> Result<usize> {
    let len = count(p, sheet_id, id, v, kind)?;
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

fn shown<'a>(
    p: &Project,
    m: &Media,
    v: &'a Copied<GradeVersion>,
    fps: Rational,
) -> Cow<'a, Option<Grade>> {
    match v.at(fps, Some(m.rate(p.settings.fps))) {
        Cow::Borrowed(v) => Cow::Borrowed(&v.grade),
        Cow::Owned(v) => {
            let mut grade = v.grade;
            if let Some(g) = &mut grade {
                vidcut_project::grade::current(p, g, fps);
            }
            Cow::Owned(grade)
        }
    }
}

fn shared_grade(p: &Project, m: MediaNo, i: usize) -> Cow<'_, Option<Grade>> {
    shown(p, &p.media[m], &p.media[m].remote_versions[i], p.fps())
}

fn share(v: &mut Copied<GradeVersion>, grade: Option<Grade>, fps: Rational) {
    let was = v.raw().clone();
    *v = Copied::new(GradeVersion { grade, ..was }, fps);
}

fn stash(p: &mut Project, sheet_id: &SheetId, id: ClipId, v: &mut GradeVersions) -> Result<()> {
    let live = whole(p, sheet_id, id)?;
    match v.remote {
        false => v.local[v.current - 1].grade = live,
        true => {
            let (m, fps) = (source(p, sheet_id, id)?, p.fps());
            if *shared_grade(p, m, v.current - 1) != live {
                share(&mut p.media[m].remote_versions[v.current - 1], live, fps);
            }
        }
    }
    Ok(())
}

fn enter(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    v: &mut GradeVersions,
    kind: VersionKind,
    i: usize,
) -> Result<()> {
    let grade = match kind {
        VersionKind::Local => v.local[i].grade.take(),
        VersionKind::Remote => shared_grade(p, source(p, sheet_id, id)?, i).into_owned(),
    };
    v.remote = kind == VersionKind::Remote;
    v.current = i + 1;
    put_whole(
        p,
        sheet_id,
        id,
        grade.unwrap_or_else(|| Grade::usual(p.frame_size())),
    )
}

fn switched(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    v: &mut GradeVersions,
    kind: VersionKind,
    i: usize,
) -> Result<()> {
    if kind_of(v) == kind && v.current == i + 1 {
        return Ok(());
    }
    stash(p, sheet_id, id, v)?;
    enter(p, sheet_id, id, v, kind, i)
}

fn fix_names<'a>(list: impl Iterator<Item = &'a mut GradeVersion>) {
    for (i, v) in list.enumerate() {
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
    sheet_id: &SheetId,
    clips: &[ClipId],
    name: Option<&str>,
    kind: Option<VersionKind>,
    first_mark_only: bool,
) -> Result<()> {
    let name = name.map(named).transpose()?;
    let mut made: HashMap<MediaNo, usize> = HashMap::new();
    for id in unique(clips)? {
        let mut v = listed(p, sheet_id, id)?;
        let kind = kind.unwrap_or(kind_of(&v));
        stash(p, sheet_id, id, &mut v)?;
        match kind {
            VersionKind::Local => {
                let number = v.local.len() + 1;
                let live = first_marks(whole(p, sheet_id, id)?, first_mark_only);
                let name = (name.clone()).unwrap_or_else(|| fresh_name(v.local.iter()));
                v.local.push(GradeVersion {
                    name,
                    grade: live,
                    ..Default::default()
                });
                enter(p, sheet_id, id, &mut v, kind, number - 1)?;
            }
            VersionKind::Remote => {
                let m = source(p, sheet_id, id)?;
                let number = match made.get(&m) {
                    Some(&n) => n,
                    None => {
                        let list = &p.media[m].remote_versions;
                        let number = list.len() + 1;
                        let fresh = fresh_name(list.iter().map(Copied::raw));
                        let grade = first_marks(whole(p, sheet_id, id)?, first_mark_only);
                        let added = GradeVersion {
                            name: (name.clone()).unwrap_or(fresh),
                            grade,
                            ..Default::default()
                        };
                        let added = Copied::new(added, p.fps());
                        p.media[m].remote_versions.push(added);
                        made.insert(m, number);
                        number
                    }
                };
                enter(p, sheet_id, id, &mut v, kind, number - 1)?;
            }
        }
        put(p, sheet_id, id, v)?;
    }
    Ok(())
}

pub fn load(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[ClipId],
    n: usize,
    kind: Option<VersionKind>,
) -> Result<()> {
    for id in unique(clips)? {
        let mut v = listed(p, sheet_id, id)?;
        let kind = kind.unwrap_or(kind_of(&v));
        let i = index(p, sheet_id, id, &v, kind, n)?;
        switched(p, sheet_id, id, &mut v, kind, i)?;
        put(p, sheet_id, id, v)?;
    }
    Ok(())
}

pub fn rename(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[ClipId],
    n: usize,
    name: &str,
    kind: Option<VersionKind>,
) -> Result<()> {
    let name = named(name)?;
    for id in unique(clips)? {
        let mut v = listed(p, sheet_id, id)?;
        let kind = kind.unwrap_or(kind_of(&v));
        let i = index(p, sheet_id, id, &v, kind, n)?;
        match kind {
            VersionKind::Local => v.local[i].name.clone_from(&name),
            VersionKind::Remote => {
                let m = source(p, sheet_id, id)?;
                let v = p.media[m].remote_versions[i].raw_mut();
                v.name.clone_from(&name);
            }
        }
        put(p, sheet_id, id, v)?;
    }
    Ok(())
}

pub fn flag(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[ClipId],
    (n, kind): (usize, Option<VersionKind>),
    (render_disabled, flat_pass): (Option<bool>, Option<bool>),
) -> Result<()> {
    for id in unique(clips)? {
        let mut v = listed(p, sheet_id, id)?;
        let kind = kind.unwrap_or(kind_of(&v));
        let i = index(p, sheet_id, id, &v, kind, n)?;
        let x = match kind {
            VersionKind::Local => &mut v.local[i],
            VersionKind::Remote => {
                let m = source(p, sheet_id, id)?;
                p.media[m].remote_versions[i].raw_mut()
            }
        };
        if let Some(on) = render_disabled {
            x.render_disabled = on;
        }
        if let Some(on) = flat_pass {
            x.flat_pass = on;
        }
        put(p, sheet_id, id, v)?;
    }
    Ok(())
}

pub fn in_use<'a>(p: &'a Project, c: &'a Clip) -> Option<&'a GradeVersion> {
    let v = c.versions.as_ref()?;
    let i = v.current.wrapping_sub(1);
    match v.remote {
        false => v.local.get(i),
        true => (p.clip_media(c)?.remote_versions.get(i)).map(Copied::raw),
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
    let list: Vec<&GradeVersion> = match kind {
        VersionKind::Local => v.local.iter().collect(),
        VersionKind::Remote => remote(p, c).collect(),
    };
    (list.into_iter().enumerate())
        .filter(|(_, x)| !x.render_disabled)
        .map(|(i, x)| (kind, i + 1, x.shown(i + 1)))
        .collect()
}

pub fn rendered_with(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    (kind, n): (VersionKind, usize),
) -> Result<()> {
    let c = (p.any_clip(sheet_id, id)).ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    let v = c.versions.clone().unwrap_or_else(lone);
    if kind_of(&v) == kind && v.current == n {
        return Ok(());
    }
    p.tracks_mut(sheet_id)
        .heads_mut()
        .for_each(|t| t.locked = false);
    load(p, sheet_id, &[id], n, Some(kind))
}

pub fn flat_passed(p: &mut Project, how: FlatPass) {
    if how == FlatPass::Always {
        for t in p.timelines.iter_mut() {
            t.grade = None;
        }
    }
    let mut flat: HashSet<ClipId> = HashSet::new();
    for (tracks, _) in p.sets() {
        for c in tracks.every_clip() {
            let graded =
                c.color_group.is_some() || (c.picture.as_ref()).is_some_and(|x| x.grade.is_some());
            if graded && is_flat(p, c, how) {
                flat.insert(c.id);
            }
        }
    }
    if flat.is_empty() {
        return;
    }
    p.change_clips(
        |c, _| flat.contains(&c.id),
        |c, _| {
            c.color_group = None;
            if let Some(mut picture) = c.picture.take() {
                picture.grade = None;
                c.picture = picture.into_inner().stored();
            }
        },
    );
}

pub fn remove(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[ClipId],
    n: Option<usize>,
    kind: Option<VersionKind>,
) -> Result<()> {
    let mut done = HashSet::new();
    let mut shared = Shared::of(p);
    for id in unique(clips)? {
        let mut v = listed(p, sheet_id, id)?;
        match n {
            Some(n) => {
                let kind = kind.unwrap_or(kind_of(&v));
                if kind == VersionKind::Remote && done.contains(&source(p, sheet_id, id)?) {
                    continue;
                }
                let i = index(p, sheet_id, id, &v, kind, n)?;
                if kind_of(&v) == kind && v.current == n {
                    return Err(Error::invalid(format!(
                        "version {n} of {id} is in use: load another version first"
                    )));
                }
                match kind {
                    VersionKind::Local => {
                        fix_names(v.local.iter_mut());
                        v.local.remove(i);
                        if !v.remote && i + 1 < v.current {
                            v.current -= 1;
                        }
                    }
                    VersionKind::Remote => {
                        let m = source(p, sheet_id, id)?;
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
                            let m = match (source(p, sheet_id, id), kind) {
                                (Ok(m), _) => m,
                                (Err(_), None) => continue,
                                (Err(e), Some(_)) => return Err(e),
                            };
                            if done.insert(m) {
                                remote_kept(p, sheet_id, id, m, &mut shared)?;
                            }
                        }
                    }
                }
            }
        }
        put(p, sheet_id, id, v)?;
    }
    shared.renumber(p);
    Ok(())
}

pub fn remove_unused(p: &mut Project, sheet_id: &SheetId, clips: &[ClipId]) -> Result<()> {
    let mut done = HashSet::new();
    let mut shared = Shared::of(p);
    for id in unique(clips)? {
        let mut v = listed(p, sheet_id, id)?;
        match v.remote {
            false => local_kept(&mut v),
            true => {
                let m = source(p, sheet_id, id)?;
                if done.insert(m) {
                    remote_kept(p, sheet_id, id, m, &mut shared)?;
                }
            }
        }
        put(p, sheet_id, id, v)?;
    }
    shared.renumber(p);
    Ok(())
}

fn local_kept(v: &mut GradeVersions) {
    fix_names(v.local.iter_mut());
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
    users: HashMap<String, Vec<(ClipId, usize)>>,
    moved: HashMap<String, Vec<usize>>,
}

impl Shared {
    fn of(p: &Project) -> Self {
        let mut out = Self::default();
        for (tracks, _) in p.sets() {
            for c in tracks.every_clip() {
                if let Some(v) = c.versions.as_ref().filter(|v| v.remote) {
                    let on = out
                        .users
                        .entry(c.media().unwrap_or_default().to_string())
                        .or_default();
                    on.push((c.id, v.current));
                }
            }
        }
        out
    }

    fn users(&self, media: &str) -> &[(ClipId, usize)] {
        self.users.get(media).map_or(&[], Vec::as_slice)
    }

    fn renumber(self, p: &mut Project) {
        if self.moved.is_empty() {
            return;
        }
        let to = |c: &Clip| {
            let v = c.versions.as_ref().filter(|v| v.remote)?;
            let to = *self.moved.get(c.media()?)?.get(v.current.checked_sub(1)?)?;
            (to != v.current).then_some(to)
        };
        p.change_clips(
            |c, _| to(c).is_some(),
            |c, _| {
                if let (Some(n), Some(v)) = (to(c), c.versions.as_mut()) {
                    v.current = n;
                }
            },
        );
    }
}

fn remote_kept(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    m: MediaNo,
    shared: &mut Shared,
) -> Result<()> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let own = (p.tracks(sheet_id).at(ti).clips[ci].versions.as_ref())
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
    fix_names((p.media[m].remote_versions.iter_mut()).map(Copied::raw_mut));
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
    fix_names(list.iter_mut().map(Copied::raw_mut));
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

pub fn to_local(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[ClipId],
    n: Option<usize>,
) -> Result<()> {
    for id in unique(clips)? {
        let mut v = listed(p, sheet_id, id)?;
        let i = match n {
            Some(n) => index(p, sheet_id, id, &v, VersionKind::Remote, n)?,
            None if v.remote => v.current - 1,
            None => return Err(Error::invalid(format!("{id} uses a local version"))),
        };
        stash(p, sheet_id, id, &mut v)?;
        let m = source(p, sheet_id, id)?;
        let grade = shared_grade(p, m, i).into_owned();
        overwrite_last(p, sheet_id, id, &mut v, grade)?;
        put(p, sheet_id, id, v)?;
    }
    Ok(())
}

fn overwrite_last(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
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
    put_whole(
        p,
        sheet_id,
        id,
        grade.unwrap_or_else(|| Grade::usual(p.frame_size())),
    )
}

pub fn step(p: &mut Project, sheet_id: &SheetId, clips: &[ClipId], forward: bool) -> Result<()> {
    for id in unique(clips)? {
        let mut v = listed(p, sheet_id, id)?;
        let kind = kind_of(&v);
        let len = count(p, sheet_id, id, &v, kind)?;
        let to = match forward {
            true => v.current % len,
            false => (v.current + len - 2) % len,
        };
        switched(p, sheet_id, id, &mut v, kind, to)?;
        put(p, sheet_id, id, v)?;
    }
    Ok(())
}

fn graded(p: &Project, sheet_id: &SheetId, remote: bool) -> Vec<ClipId> {
    let mut out: Vec<(i64, usize, ClipId)> = Vec::new();
    for (ti, t) in p.tracks(sheet_id).iter().enumerate() {
        for c in &t.clips {
            let fits = whole(p, sheet_id, c.id).is_ok() && (!remote || p.clip_media(c).is_some());
            if fits {
                out.push((c.start, ti, c.id));
            }
        }
    }
    out.sort();
    out.into_iter().map(|(_, _, id)| id).collect()
}

fn first_remote(p: &mut Project, sheet_id: &SheetId, id: ClipId) -> Result<MediaNo> {
    let m = source(p, sheet_id, id)?;
    if p.media[m].remote_versions.is_empty() {
        let first = Copied::new(GradeVersion::default(), p.fps());
        p.media[m].remote_versions.push(first);
    }
    Ok(m)
}

pub fn use_kind(p: &mut Project, sheet_id: &SheetId, kind: VersionKind) -> Result<()> {
    let clips = graded(p, sheet_id, kind == VersionKind::Remote);
    if clips.is_empty() {
        return Err(Error::invalid(
            "the timeline has no clips that take a grade",
        ));
    }
    for &id in &clips {
        let mut v = listed(p, sheet_id, id)?;
        match kind {
            VersionKind::Local if v.local.is_empty() => v.local.push(GradeVersion::default()),
            VersionKind::Local => {}
            VersionKind::Remote => {
                first_remote(p, sheet_id, id)?;
            }
        }
        switched(p, sheet_id, id, &mut v, kind, 0)?;
        put(p, sheet_id, id, v)?;
    }
    Ok(())
}

pub fn copy_all(p: &mut Project, sheet_id: &SheetId, to: VersionKind) -> Result<()> {
    let clips = graded(p, sheet_id, true);
    if clips.is_empty() {
        return Err(Error::invalid(
            "the timeline has no clips with media to grade",
        ));
    }
    let mut done = Vec::new();
    for &id in &clips {
        let mut v = listed(p, sheet_id, id)?;
        let m = source(p, sheet_id, id)?;
        match to {
            VersionKind::Local => {
                let grade = match v.remote {
                    true => whole(p, sheet_id, id)?,
                    false if p.media[m].remote_versions.is_empty() => continue,
                    false => shared_grade(p, m, 0).into_owned(),
                };
                stash(p, sheet_id, id, &mut v)?;
                overwrite_last(p, sheet_id, id, &mut v, grade)?;
            }
            VersionKind::Remote => {
                let grade = match v.remote {
                    false => whole(p, sheet_id, id)?,
                    true => match v.local.first() {
                        Some(l) => l.grade.clone(),
                        None => continue,
                    },
                };
                stash(p, sheet_id, id, &mut v)?;
                first_remote(p, sheet_id, id)?;
                let last = p.media[m].remote_versions.len() - 1;
                let fps = p.fps();
                share(&mut p.media[m].remote_versions[last], grade, fps);
                v.remote = true;
                v.current = last + 1;
                done.push((id, m));
            }
        }
        put(p, sheet_id, id, v)?;
    }
    for (id, m) in done {
        let last = p.media[m].remote_versions.len() - 1;
        let grade = shared_grade(p, m, last).into_owned();
        put_whole(
            p,
            sheet_id,
            id,
            grade.unwrap_or_else(|| Grade::usual(p.frame_size())),
        )?;
    }
    Ok(())
}

pub(crate) fn for_new_clip(p: &Project, c: &mut Clip) {
    c.versions = new_versions(p, c.media().unwrap_or_default(), c.video);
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
    let shared = p.media(media).and_then(|m| {
        let r = m.remote_versions.get(v.current.wrapping_sub(1))?;
        Some(shown(p, m, r, p.fps()))
    });
    if !v.remote || shared.is_some_and(|g| (*g).as_ref() == own) {
        return v;
    }
    let name = fresh_name(v.local.iter());
    v.local.push(GradeVersion {
        name,
        ..Default::default()
    });
    v.current = v.local.len();
    v.remote = false;
    v
}

pub(super) fn kept(p: &Project, c: &mut Clip) {
    let media = c.media().unwrap_or_default().to_string();
    let versions = c.versions.take();
    c.versions = versions.map(|v| imported(p, &media, v, live(c)));
}

pub fn stores_filled(p: &mut Project) {
    let mut used: Vec<String> = Vec::new();
    for (tracks, _) in p.sets() {
        used.extend(
            tracks
                .every_clip()
                .filter_map(key)
                .map(|(m, _)| m.to_string()),
        );
    }
    for m in used {
        if let Some(i) = p.media.no(&m)
            && p.media[i].remote_versions.is_empty()
        {
            let first = Copied::new(GradeVersion::default(), p.fps());
            p.media[i].remote_versions.push(first);
        }
    }
}

fn same(p: &Project, (a, from): (&Clip, Rational), (b, to): (&Clip, Rational)) -> bool {
    match from == to {
        true => live(a) == live(b),
        false => {
            let file = vidcut_project::conform::file_of(p, b);
            let was = live(a).map(|g| Copied::new(g.clone(), from));
            was.as_ref().map(|g| g.at(to, file)).as_deref() == live(b)
        }
    }
}

fn live(c: &Clip) -> Option<&Grade> {
    c.picture.as_ref().and_then(|x| x.grade.as_ref())
}

fn key(c: &Clip) -> Option<(&str, usize)> {
    let v = c.versions.as_ref().filter(|v| v.remote)?;
    Some((c.media().unwrap_or_default(), v.current))
}

pub fn linked(before: &Project, p: &mut Project) {
    let remote = |e: &EditedClip<'_>| e.was.and_then(key).or_else(|| key(e.now)).is_some();
    if p.media.same(&before.media) && !edited::clips(before, p).iter().any(remote) {
        return;
    }
    let mut old: HashMap<ClipId, ((&str, usize), &Clip, Rational)> = HashMap::new();
    for (tracks, fps) in before.sets() {
        for c in tracks.every_clip() {
            if let Some(k) = key(c) {
                old.insert(c.id, (k, c, fps));
            }
        }
    }
    let mut edits: Vec<(String, usize, Copied<Option<Grade>>)> = Vec::new();
    for (tracks, fps) in p.sets() {
        for c in tracks.every_clip() {
            let Some((m, n)) = key(c) else {
                continue;
            };
            if let Some((k, was, rate)) = old.get(&c.id)
                && *k == (m, n)
                && !same(p, (was, *rate), (c, fps))
            {
                edits.push((m.to_string(), n, Copied::new(live(c).cloned(), fps)));
            }
        }
    }
    stores_filled(p);
    for (m, n, g) in edits {
        if let Some(i) = p.media.no(&m)
            && let Some(v) = p.media[i].remote_versions.get(n - 1)
        {
            let fps = g.fps();
            if *shown(p, &p.media[i], v, fps) != *g.raw() {
                share(&mut p.media[i].remote_versions[n - 1], g.raw().clone(), fps);
            }
        }
    }
    let mut store: HashMap<String, Vec<(usize, Rational, Option<Grade>)>> = HashMap::new();
    for (tracks, fps) in p.sets() {
        for (m, n) in tracks.every_clip().filter_map(key) {
            let made = |list: &Vec<_>| list.iter().any(|(k, r, _)| (*k, *r) == (n, fps));
            if !store.get(m).is_some_and(made)
                && let Some(media) = p.media(m)
                && let Some(v) = media.remote_versions.get(n - 1)
            {
                let grade = shown(p, media, v, fps).into_owned();
                (store.entry(m.to_string()).or_default()).push((n, fps, grade));
            }
        }
    }
    let want = |c: &Clip, fps: Rational| -> Option<&Option<Grade>> {
        let (m, n) = key(c)?;
        let (_, _, g) = (store.get(m)?.iter()).find(|(k, r, _)| (*k, *r) == (n, fps))?;
        (live(c) != g.as_ref()).then_some(g)
    };
    p.change_clips(
        |c, fps| want(c, fps).is_some(),
        |c, fps| {
            if let Some(g) = want(c, fps) {
                let mut picture = c.picture.take().unwrap_or_default();
                picture.grade = g.clone();
                c.picture = picture.into_inner().stored();
            }
        },
    );
}

pub(crate) fn problem(
    p: &Project,
    (c, fps): (&Clip, Rational),
    v: &GradeVersions,
) -> Option<String> {
    if v.remote {
        let Some(m) = p.clip_media(c) else {
            return Some("it uses a remote version but has no media".into());
        };
        let Some(r) = m.remote_versions.get(v.current.wrapping_sub(1)) else {
            return Some(format!(
                "it uses remote version {} of {}",
                v.current,
                m.remote_versions.len()
            ));
        };
        if (*shown(p, m, r, fps)).as_ref() != live(c) {
            return Some(format!(
                "its grade is not the grade of remote version {}",
                v.current
            ));
        }
    }
    local_problem(v)
}

pub(crate) fn local_problem(v: &GradeVersions) -> Option<String> {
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

pub(crate) fn store_problem(versions: &[Copied<GradeVersion>]) -> Option<String> {
    let bad = versions.iter().filter_map(|x| x.raw().grade.as_ref());
    bad.map(super::grade::checked)
        .find_map(|r| r.err())
        .map(|e| format!("a remote version of a grade: {}", e.message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::effect_keys::Keyed as _;
    use vidcut_project::model::{EffectType, EffectValue};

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
