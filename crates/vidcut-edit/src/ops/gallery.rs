use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use vidcut_project::effect_keys::Keyed as _;
use vidcut_project::error::{Error, Result};
use vidcut_project::grade::{GradeLevel, GroupGrade};
use vidcut_project::model::{
    Album, AlbumKind, ApplyKeys, Clip, Copied, Grab, Grade, GradeKey, GradeKeyKind, GradeNode,
    GradeTool, Memory, PowerGrades, Project, Still, StillFormat, StillSidecar, StillSource,
    TrackKind, TrackView,
};
use vidcut_project::renumber::Moved;
use vidcut_project::sources::Sources;

use super::grade::{self, GradeOf};
use super::locate;

pub fn color_clip(p: &Project, at: i64) -> Option<String> {
    p.tracks
        .iter()
        .rev()
        .filter(|t| t.kind == TrackKind::Video && t.video_enabled)
        .flat_map(TrackView::every_clip)
        .find(|c| c.enabled && c.start <= at && at < c.end() && super::picture::takes_effects(c))
        .map(|c| c.id.clone())
}

pub fn graded_clip(p: &Project, at: i64) -> Result<String> {
    color_clip(p, at)
        .ok_or_else(|| Error::not_found(format!("no clip at frame {at} takes a grade")))
}

pub fn keyed(g: &Grade) -> bool {
    g.is_keyed() || g.kept_layers.iter().any(Grade::is_keyed)
}

fn found<'a>(p: &'a Project, pg: &'a PowerGrades, id: &str) -> Result<(&'a Still, bool)> {
    if let Some(s) = p.still(id) {
        return Ok((s, false));
    }
    if let Some(s) = pg.still(id) {
        return Ok((s, true));
    }
    Err(Error::not_found(format!("no still {id}")))
}

pub fn is_powergrade_album(id: &str) -> bool {
    id.starts_with('p')
}

pub fn open_timeline(p: &Project) -> Result<String> {
    p.checked_out_timeline()
        .map(str::to_string)
        .ok_or_else(|| Error::invalid("a still is of a timeline: close the compound clip first"))
}

fn origin(p: &Project, c: &Clip) -> f64 {
    let fps = p.fps();
    let frames = match p.clip_compound(c) {
        Some(k) => k.timecode_at(fps),
        None => p.media(&c.media).map_or(0.0, |m| m.timecode_at(fps)),
    };
    frames / fps.as_f64()
}

fn source_of(p: &Project, clip: &str, frame: Option<i64>) -> Result<StillSource> {
    let (ti, ci) = locate(p, clip)?;
    let c = &p.tracks.at(ti).clips[ci];
    let (a, b) = (c.content_at(c.start), c.content_at(c.end() - 1));
    Ok(StillSource {
        first: a.min(b),
        last: a.max(b),
        at: c.content_at(frame.unwrap_or(c.start)),
        origin: origin(p, c),
    })
}

fn album_found<'a>(p: &'a Project, pg: &'a PowerGrades, id: &str) -> Result<(&'a Album, bool)> {
    if let Some(a) = p.album(id) {
        return Ok((a, false));
    }
    if let Some(a) = pg.album(id) {
        return Ok((a, true));
    }
    Err(Error::not_found(format!("no album {id}")))
}

pub fn album_of(p: &Project, pg: &PowerGrades, album: Option<&str>) -> Result<(String, bool)> {
    match album {
        Some(id) => {
            let (a, is_pg) = album_found(p, pg, id)?;
            Ok((a.id.clone(), is_pg))
        }
        None => (p.albums.first())
            .map(|a| (a.id.clone(), false))
            .ok_or_else(|| Error::internal("the Gallery has no album")),
    }
}

fn named(name: &str) -> Result<String> {
    match name.trim() {
        "" => Err(Error::usage("give the album a name")),
        name => Ok(name.to_string()),
    }
}

pub fn add_album(
    p: &mut Project,
    pg: &mut PowerGrades,
    kind: AlbumKind,
    name: Option<&str>,
) -> Result<String> {
    match kind {
        AlbumKind::Still => {
            let number = p.next_id.album;
            let name = match name {
                Some(n) => named(n)?,
                None => format!("Stills {number}"),
            };
            let id = p.alloc_album_id();
            p.albums.push(Album {
                id: id.clone(),
                name,
            });
            Ok(id)
        }
        AlbumKind::Powergrade => {
            let number = pg.next_album;
            let name = match name {
                Some(n) => named(n)?,
                None => format!("PowerGrade {number}"),
            };
            let id = pg.alloc_album_id();
            pg.albums.push(Album {
                id: id.clone(),
                name,
            });
            Ok(id)
        }
    }
}

pub fn rename_album(p: &mut Project, pg: &mut PowerGrades, id: &str, name: &str) -> Result<()> {
    let name = named(name)?;
    let (_, is_pg) = album_found(p, pg, id)?;
    let list = match is_pg {
        true => &mut pg.albums,
        false => &mut p.albums,
    };
    if let Some(a) = list.iter_mut().find(|a| a.id == id) {
        a.name = name;
    }
    Ok(())
}

pub fn remove_album(p: &mut Project, pg: &mut PowerGrades, id: &str) -> Result<()> {
    let (_, is_pg) = album_found(p, pg, id)?;
    match is_pg {
        true => {
            if pg.albums.len() == 1 {
                return Err(Error::invalid(
                    "the Gallery keeps one PowerGrade album at least",
                ));
            }
            pg.albums.retain(|a| a.id != id);
            pg.stills.retain(|s| s.album != id);
        }
        false => {
            if p.albums.len() == 1 {
                return Err(Error::invalid("the Gallery keeps one album at least"));
            }
            p.albums.retain(|a| a.id != id);
            p.stills.retain(|s| s.album != id);
        }
    }
    Ok(())
}

pub type MovedStills = (
    Vec<(bool, String)>,
    std::collections::BTreeMap<String, String>,
);

pub fn move_stills(
    p: &mut Project,
    pg: &mut PowerGrades,
    ids: &[String],
    album: &str,
) -> Result<MovedStills> {
    if ids.is_empty() {
        return Err(Error::usage("give the stills to move"));
    }
    let (_, to_pg) = album_found(p, pg, album)?;
    for id in ids {
        found(p, pg, id)?;
    }
    let mut copied = Vec::new();
    let mut moved = std::collections::BTreeMap::new();
    for id in ids {
        let (_, from_pg) = found(p, pg, id)?;
        match (from_pg, to_pg) {
            (false, false) => {
                if let Some(s) = p.stills.iter_mut().find(|s| s.id == *id) {
                    s.album = album.to_string();
                }
            }
            (true, true) => {
                if let Some(s) = pg.stills.iter_mut().find(|s| s.id == *id) {
                    s.album = album.to_string();
                }
            }
            (false, true) => {
                let pos = p.stills.iter().position(|s| s.id == *id).expect("checked");
                let mut s = p.stills.remove(pos);
                copied.push((true, s.picture.clone()));
                s.id = pg.alloc_still_id();
                moved.insert(id.clone(), s.id.clone());
                s.album = album.to_string();
                pg.stills.push(s);
            }
            (true, false) => {
                let pos = pg.stills.iter().position(|s| s.id == *id).expect("checked");
                let mut s = pg.stills.remove(pos);
                copied.push((false, s.picture.clone()));
                s.id = p.alloc_still_id();
                moved.insert(id.clone(), s.id.clone());
                s.album = album.to_string();
                p.stills.push(s);
            }
        }
    }
    Ok((copied, moved))
}

pub fn albums(p: &Project, pg: &PowerGrades) -> Value {
    let mut list: Vec<Value> = (p.albums.iter())
        .map(|a| {
            let stills = p.stills.iter().filter(|s| s.album == a.id).count();
            json!({ "id": a.id, "name": a.name, "kind": AlbumKind::Still, "stills": stills })
        })
        .collect();
    list.extend(pg.albums.iter().map(|a| {
        let stills = pg.stills.iter().filter(|s| s.album == a.id).count();
        json!({ "id": a.id, "name": a.name, "kind": AlbumKind::Powergrade, "stills": stills })
    }));
    json!(list)
}

pub enum Holder {
    Album(String),
    Memory(char),
}

pub fn memory_slot(slot: char) -> Result<char> {
    match slot {
        'A'..='Z' => Ok(slot),
        _ => Err(Error::usage(format!(
            "memory {slot} is not a letter from A to Z"
        ))),
    }
}

fn place(p: &Project, clip: &str) -> Result<(usize, usize)> {
    let (ti, ci) = super::locate(p, clip)?;
    let t = &p.tracks.at(ti);
    let c = &t.clips[ci];
    let before = (t.clips.iter())
        .filter(|o| !o.is_generator() && o.start < c.start)
        .count();
    Ok((t.number(), before + 1))
}

pub fn grab(
    p: &mut Project,
    pg: &mut PowerGrades,
    (clip, frame, level): (&str, i64, GradeLevel),
    (to, picture): (Holder, String),
) -> Result<Value> {
    let timeline = open_timeline(p)?;
    let (grade, timeline_grade, layers) = match level.group() {
        Some(side) => {
            grade::whole(p, clip)?;
            let g = super::color_groups::side_of(p, clip, side)?;
            (g.map(Cow::into_owned), None, 1)
        }
        None => (
            grade::whole(p, clip)?,
            p.timeline_grade().cloned(),
            p.settings.node_stack_layers.len(),
        ),
    };
    let grab = Grab {
        frame,
        layers,
        source: source_of(p, clip, Some(frame))?,
        grade,
        timeline_grade,
        timeline_mode: matches!(level, GradeLevel::Timeline),
    };
    let grab = Copied::new(grab, p.fps());
    match to {
        Holder::Album(album) => {
            let (album, is_pg) = {
                let (a, is_pg) = album_found(p, pg, &album)?;
                (a.id.clone(), is_pg)
            };
            let (track, shot) = place(p, clip)?;
            let id = match is_pg {
                true => pg.alloc_still_id(),
                false => p.alloc_still_id(),
            };
            let still = Still {
                id: id.clone(),
                album,
                clip: clip.to_string(),
                timeline,
                track,
                shot,
                grab,
                label: String::new(),
                picture,
                imported: false,
            };
            match is_pg {
                true => pg.stills.push(still),
                false => p.stills.push(still),
            }
            Ok(json!({ "still": id }))
        }
        Holder::Memory(slot) => {
            let slot = memory_slot(slot)?;
            remember(
                p,
                Memory {
                    slot,
                    clip: clip.to_string(),
                    timeline,
                    grab,
                    picture,
                },
            );
            Ok(json!({ "memory": slot }))
        }
    }
}

fn remember(p: &mut Project, m: Memory) {
    p.memories.retain(|o| o.slot != m.slot);
    p.memories.push(m);
    p.memories.sort_by_key(|o| o.slot);
}

pub fn number_in(stills: &[Still], s: &Still) -> String {
    if s.imported {
        return "1.Still".to_string();
    }
    let at = |id: &str| stills.iter().position(|o| o.id == id);
    let key = |o: &Still| {
        let secs = o.grab.raw().frame as f64 / o.grab.fps().as_f64();
        (secs, at(&o.id))
    };
    let same = |o: &&Still| {
        !o.imported
            && (o.album == s.album && o.timeline == s.timeline)
            && (o.track, o.shot) == (s.track, s.shot)
            && key(o) < key(s)
    };
    let n = stills.iter().filter(same).count() + 1;
    match s.grab.raw().timeline_mode {
        true => format!("{}.{}.{}.T", s.track, s.shot, n),
        false => format!("{}.{}.{}", s.track, s.shot, n),
    }
}

pub fn number(p: &Project, s: &Still) -> String {
    number_in(&p.stills, s)
}

pub fn numbered_in<'a>(stills: &'a [Still], album: &str) -> Vec<(&'a Still, String)> {
    (stills.iter())
        .filter(|s| s.album == album)
        .map(|s| (s, number_in(stills, s)))
        .collect()
}

pub fn numbered<'a>(p: &'a Project, album: &str) -> Vec<(&'a Still, String)> {
    numbered_in(&p.stills, album)
}

pub fn label(p: &mut Project, pg: &mut PowerGrades, id: &str, text: &str) -> Result<()> {
    let (_, is_pg) = found(p, pg, id)?;
    let list = match is_pg {
        true => &mut pg.stills,
        false => &mut p.stills,
    };
    if let Some(s) = list.iter_mut().find(|s| s.id == id) {
        s.label = text.to_string();
    }
    Ok(())
}

fn memory_found(p: &Project, slot: char) -> Result<&Memory> {
    let slot = memory_slot(slot)?;
    p.memory(slot)
        .ok_or_else(|| Error::not_found(format!("memory {slot} is empty")))
}

pub fn copy_to_memory(
    p: &mut Project,
    pg: &PowerGrades,
    id: &str,
    slot: char,
) -> Result<Option<String>> {
    let slot = memory_slot(slot)?;
    let (s, is_pg) = found(p, pg, id)?;
    let s = s.clone();
    let copy_pic = is_pg.then(|| s.picture.clone());
    remember(
        p,
        Memory {
            slot,
            clip: s.clip,
            timeline: s.timeline,
            grab: s.grab,
            picture: s.picture,
        },
    );
    Ok(copy_pic)
}

pub fn copy_from_memory(
    p: &mut Project,
    pg: &mut PowerGrades,
    slot: char,
    album: Option<&str>,
) -> Result<(Value, Option<String>)> {
    let m = memory_found(p, slot)?.clone();
    let (album, is_pg) = album_of(p, pg, album)?;
    let (track, shot) = place(p, &m.clip).unwrap_or((1, 1));
    let id = match is_pg {
        true => pg.alloc_still_id(),
        false => p.alloc_still_id(),
    };
    let copy_pic = is_pg.then(|| m.picture.clone());
    let still = Still {
        id: id.clone(),
        album,
        clip: m.clip,
        timeline: m.timeline,
        track,
        shot,
        grab: m.grab,
        label: String::new(),
        picture: m.picture,
        imported: false,
    };
    match is_pg {
        true => pg.stills.push(still),
        false => p.stills.push(still),
    }
    Ok((json!({ "still": id }), copy_pic))
}

pub fn clear_memory(p: &mut Project, slot: char) -> Result<()> {
    let slot = memory_found(p, slot)?.slot;
    p.memories.retain(|m| m.slot != slot);
    Ok(())
}

pub fn load_memory(
    p: &mut Project,
    slot: char,
    (level, layer): (GradeLevel, usize),
    clips: &[String],
) -> Result<()> {
    let Memory { slot, grab, .. } = memory_found(p, slot)?.clone();
    let name = format!("memory {slot}");
    let size = p.frame_size();
    match (level, level.group()) {
        (GradeLevel::Timeline, _) => {
            if !clips.is_empty() {
                return Err(Error::usage(
                    "the timeline grade goes to the open timeline: leave out `clips`",
                ));
            }
            let g = grab.map(|g| g.timeline_grade.unwrap_or_else(|| Grade::usual(size)));
            if keyed(g.raw()) {
                return Err(refused(&name, "timeline grade", "Load Memory"));
            }
            let g = g.onto(p, None);
            grade::store(p, &GradeOf::Timeline, &g)?;
            Ok(())
        }
        (_, Some(side)) => {
            if clips.is_empty() {
                return Err(Error::usage("give the clips that get the grade"));
            }
            let g = grab.map(|g| g.clip_layer(1, size));
            if keyed(g.raw()) {
                return Err(refused(&name, "clip grade", "Load Memory"));
            }
            let g = g.onto(p, None);
            for of in super::color_groups::grades_of(p, clips, side)? {
                grade::store(p, &of, &g)?;
            }
            Ok(())
        }
        _ => {
            if clips.is_empty() {
                return Err(Error::usage("give the clips that get the grade"));
            }
            let from = if grab.raw().layers > 1 { layer } else { 1 };
            let g = grab.map(|g| g.clip_layer(from, size));
            if keyed(g.raw()) {
                return Err(refused(&name, "clip grade", "Load Memory"));
            }
            for id in clips {
                let g = g.onto(p, grade::file_of(p, id));
                grade::store(p, &GradeOf::Clip(id.clone(), layer), &g)?;
            }
            Ok(())
        }
    }
}

pub fn apply_memory(
    p: &mut Project,
    slot: char,
    (level, clips, layer): (GradeLevel, &[String], Option<usize>),
    (keys, at): (ApplyKeys, Option<i64>),
) -> Result<()> {
    let grab = memory_found(p, slot)?.grab.clone();
    given(p, grab, (level, clips, layer), (keys, at))
}

pub fn memories(p: &Project, dir: &Path) -> Value {
    let memories: Vec<Value> = (p.memories.iter())
        .map(|m| {
            json!({
                "slot": m.slot,
                "clip": m.clip,
                "timeline": m.timeline,
                "frame": m.grab.raw().frame,
                "fps": m.grab.fps(),
                "picture": dir.join(&m.picture),
                "keyframes": m.grab.raw().grade.as_ref().is_some_and(keyed),
                "timeline_keyframes": m.grab.raw().timeline_grade.as_ref().is_some_and(keyed),
            })
        })
        .collect();
    json!(memories)
}

pub fn remove(p: &mut Project, pg: &mut PowerGrades, ids: &[String]) -> Result<()> {
    if ids.is_empty() {
        return Err(Error::usage("give the stills to delete"));
    }
    for id in ids {
        found(p, pg, id)?;
    }
    p.stills.retain(|s| !ids.contains(&s.id));
    pg.stills.retain(|s| !ids.contains(&s.id));
    Ok(())
}

fn refused(id: &str, which: &str, what: &str) -> Error {
    Error::invalid(format!(
        "the {which} of {id} has keyframes: {what} takes a grade with none"
    ))
}

fn frozen(p: &Project, mut g: Grade, frame: i64) -> Grade {
    let profile = p.settings.dynamics_profile;
    g.visit_nodes_mut(&mut |d| {
        if d.shared.is_none() && !d.key_frames().is_empty() {
            let k = d.key_here(frame, GradeKeyKind::Static, profile);
            for w in &mut d.windows {
                *w = w.frozen_at(frame);
            }
            if let Some(e) = &mut d.effect {
                *e = e.sampled(frame as f64);
            }
            fixed(d, Some(k));
        }
    });
    g
}

fn fixed(d: &mut GradeNode, k: Option<GradeKey>) {
    if let Some(k) = k {
        d.key = k.key;
        match &mut d.tool {
            GradeTool::Corrector(c) => {
                **c = k.values;
                d.key_input = k.key_input;
                d.qualifier = k.qualifier;
            }
            GradeTool::KeyMixer { mix } => *mix = k.mix,
            _ => {}
        }
    }
    if let Some(e) = &mut d.effect {
        e.keys.clear();
    }
    d.keys.clear();
    d.animated = false;
}

fn shift(keys: ApplyKeys, from: &StillSource, to: &StillSource, fps: f64) -> Option<i64> {
    let starts = to.first - from.first;
    match keys {
        ApplyKeys::None => None,
        ApplyKeys::StartFrames => Some(starts),
        ApplyKeys::CurrentFrame => Some(to.at - from.at),
        ApplyKeys::SourceTimecode => {
            let (a, b) = (from.origin * fps, to.origin * fps);
            let span = |o: f64, s: &StillSource| (o + s.first as f64, o + s.last as f64);
            let ((a0, a1), (b0, b1)) = (span(a, from), span(b, to));
            Some(match a0 <= b1 && b0 <= a1 {
                true => (a - b).round() as i64,
                false => starts,
            })
        }
    }
}

fn at_keys(g: Grade, keys: ApplyKeys, at: i64) -> Grade {
    match keys {
        ApplyKeys::None => stopped(g, at),
        ApplyKeys::StartFrames | ApplyKeys::SourceTimecode | ApplyKeys::CurrentFrame => g,
    }
}

fn held(d: &mut GradeNode, frame: i64) {
    let k = d.changed_key(frame).map(|i| d.keys[i].clone());
    for w in &mut d.windows {
        *w = w.held_at(frame);
    }
    if let Some(e) = &mut d.effect {
        *e = e.sampled(frame as f64);
    }
    fixed(d, k);
}

fn moved(mut g: Grade, by: i64, to: &StillSource) -> Grade {
    g.renumber(&Moved(by));
    g.visit_nodes_mut(&mut |d| {
        let frames = d.key_frames();
        if !frames.is_empty() && !(frames.iter()).any(|f| (to.first..=to.last).contains(f)) {
            held(d, to.first);
        }
    });
    g
}

fn stopped(mut g: Grade, at: i64) -> Grade {
    g.visit_nodes_mut(&mut |d| {
        for i in 0..d.windows.len() {
            d.fold_moves(i, at as f64);
            let w = &mut d.windows[i];
            w.track = w.track.as_ref().and_then(|t| t.held(at));
        }
        if !d.key_frames().is_empty() {
            held(d, at);
        }
    });
    g
}

fn target(p: &Project, clip: &str, keys: ApplyKeys, at: Option<i64>) -> Result<StillSource> {
    if keys != ApplyKeys::CurrentFrame {
        return source_of(p, clip, None);
    }
    let at = at.ok_or_else(|| Error::usage("give `at`: the frame for the grabbed frame"))?;
    let (ti, ci) = locate(p, clip)?;
    let c = &p.tracks.at(ti).clips[ci];
    if !(c.start <= at && at < c.end()) {
        return Err(Error::invalid(format!(
            "clip {clip} is not at frame {at}: the keyframes align on a frame of the clip"
        )));
    }
    source_of(p, clip, Some(at))
}

pub fn apply(
    p: &mut Project,
    pg: &PowerGrades,
    id: &str,
    (level, clips, layer): (GradeLevel, &[String], Option<usize>),
    (keys, at): (ApplyKeys, Option<i64>),
) -> Result<()> {
    let grab = found(p, pg, id)?.0.grab.clone();
    given(p, grab, (level, clips, layer), (keys, at))
}

fn given(
    p: &mut Project,
    grab: Copied<Grab>,
    (level, clips, layer): (GradeLevel, &[String], Option<usize>),
    (keys, at): (ApplyKeys, Option<i64>),
) -> Result<()> {
    if matches!(level, GradeLevel::Timeline) {
        if layer.is_some() {
            return Err(Error::usage(
                "the timeline grade has no node stack layers: leave out `layer`",
            ));
        }
        return to_timeline(p, grab, clips, (keys, at));
    }
    if clips.is_empty() {
        return Err(Error::usage("give the clips that get the grade"));
    }
    if let Some(side) = level.group() {
        if layer.is_some() {
            return Err(Error::usage(
                "a group grade has no node stack layers: leave out `layer`",
            ));
        }
        return to_group(p, grab, (side, clips));
    }
    let size = p.frame_size();
    if let Some(l) = layer {
        grade::layer_checked(p, l)?;
    }
    let picked = grab.map(|g| {
        let grade = match layer {
            Some(l) => g.clip_layer(l, size),
            None => g.grade.unwrap_or_else(|| Grade::usual(size)),
        };
        (g.source, at_keys(grade, keys, g.source.at))
    });
    let fps = p.fps().as_f64();
    for clip in clips {
        let to = target(p, clip, keys, at)?;
        let (source, g) = picked.onto(p, grade::file_of(p, clip)).into_owned();
        let g = match shift(keys, &source, &to, fps) {
            Some(by) => moved(g, by, &to),
            None => g,
        };
        match layer {
            Some(l) => grade::apply_layer(p, &g, l, std::slice::from_ref(clip))?,
            None => grade::apply(p, &Copied::new(g, p.fps()), std::slice::from_ref(clip))?,
        }
    }
    Ok(())
}

fn to_group(
    p: &mut Project,
    grab: Copied<Grab>,
    (side, clips): (GroupGrade, &[String]),
) -> Result<()> {
    let size = p.frame_size();
    let g = grab.map(|g| frozen(p, g.clip_layer(1, size), g.source.at));
    let g = g.onto(p, None).into_owned();
    let n = usize::from(p.settings.preserve_nodes);
    for of in super::color_groups::grades_of(p, clips, side)? {
        let kept = match n {
            0 => g.clone(),
            n => grade::preserved(&g, &grade::stored(p, &of)?, (n, 1), size)?,
        };
        grade::store(p, &of, &kept)?;
    }
    Ok(())
}

fn to_timeline(
    p: &mut Project,
    grab: Copied<Grab>,
    clips: &[String],
    (keys, at): (ApplyKeys, Option<i64>),
) -> Result<()> {
    if !clips.is_empty() {
        return Err(Error::usage(
            "the timeline grade goes to the open timeline: leave out `clips`",
        ));
    }
    let size = p.frame_size();
    let picked = grab.map(|g| {
        let grade = g.timeline_grade.unwrap_or_else(|| Grade::usual(size));
        (StillSource::frame(g.frame), at_keys(grade, keys, g.frame))
    });
    let (source, mut g) = picked.onto(p, None).into_owned();
    if keyed(&g) || g.is_tracked() {
        let to_at = match keys {
            ApplyKeys::CurrentFrame => {
                at.ok_or_else(|| Error::usage("give `at`: the frame for the grabbed frame"))?
            }
            _ => source.at,
        };
        let last = p.end().saturating_sub(1).max(to_at);
        let to = StillSource {
            last,
            ..StillSource::frame(to_at)
        };
        g = moved(g, to_at - source.at, &to);
    }
    grade::store(p, &GradeOf::Timeline, &g)?;
    Ok(())
}

pub fn append(
    p: &mut Project,
    pg: &PowerGrades,
    id: &str,
    to: &[GradeOf],
    target: Option<(u32, usize)>,
    compound: bool,
) -> Result<()> {
    let (still, _) = found(p, pg, id)?;
    let still = still.clone();
    let size = p.frame_size();
    if to.is_empty() {
        return Err(Error::usage("give the clips that get the nodes"));
    }
    let label = compound.then(|| still.label.clone());
    for of in to {
        if matches!(of, GradeOf::Timeline) && still.grab.raw().timeline_grade.is_none() {
            continue;
        }
        let graph = still.grab.clone().map(|g| match of {
            GradeOf::Clip(_, layer) => g.clip_layer(*layer, size),
            GradeOf::Group(..) => frozen(p, g.clip_layer(1, size), g.source.at),
            GradeOf::Timeline => g.timeline_grade.unwrap_or_else(|| Grade::usual(size)),
        });
        let graph = graph.onto(p, grade::shown_file(p, of)).into_owned();
        grade::insert_graph(p, of, &graph, target, label.clone())?;
    }
    Ok(())
}

pub fn get(p: &Project, pg: &PowerGrades, stills_dir: &Path, pg_dir: &Path) -> Value {
    let mut stills: Vec<Value> = (p.stills.iter())
        .map(|s| {
            json!({
                "id": s.id,
                "album": s.album,
                "kind": AlbumKind::Still,
                "clip": s.clip,
                "timeline": s.timeline,
                "frame": s.grab.raw().frame,
                "fps": s.grab.fps(),
                "number": number_in(&p.stills, s),
                "label": s.label,
                "picture": stills_dir.join(&s.picture),
                "keyframes": s.grab.raw().grade.as_ref().is_some_and(keyed),
                "timeline_keyframes": s.grab.raw().timeline_grade.as_ref().is_some_and(keyed),
            })
        })
        .collect();
    stills.extend(pg.stills.iter().map(|s| {
        json!({
            "id": s.id,
            "album": s.album,
            "kind": AlbumKind::Powergrade,
            "clip": s.clip,
            "timeline": s.timeline,
            "frame": s.grab.raw().frame,
            "fps": s.grab.fps(),
            "number": number_in(&pg.stills, s),
            "label": s.label,
            "picture": pg_dir.join(&s.picture),
            "keyframes": s.grab.raw().grade.as_ref().is_some_and(keyed),
            "timeline_keyframes": s.grab.raw().timeline_grade.as_ref().is_some_and(keyed),
        })
    }));
    json!(stills)
}

fn clean_stem(raw: &str) -> String {
    let s: String = raw
        .chars()
        .map(|c| {
            if matches!(
                c,
                '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*' | '\0'
            ) || c.is_control()
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let s = s
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string();
    if s.is_empty() { "still".into() } else { s }
}

pub struct StillExportParams<'a> {
    pub stills: &'a [String],
    pub album: Option<&'a str>,
    pub path: &'a Path,
    pub format: Option<StillFormat>,
    pub prefix: Option<&'a str>,
    pub use_labels: Option<bool>,
    pub with_display_lut: bool,
}

pub fn export_stills(
    p: &Project,
    pg: &PowerGrades,
    env: &dyn Sources,
    params: StillExportParams<'_>,
    dry_run: bool,
) -> Result<Value> {
    let targets: Vec<(&Still, bool, String)> = if !params.stills.is_empty() {
        let mut out = Vec::with_capacity(params.stills.len());
        for id in params.stills {
            let (s, is_pg) = found(p, pg, id)?;
            let num = match is_pg {
                true => number_in(&pg.stills, s),
                false => number_in(&p.stills, s),
            };
            out.push((s, is_pg, num));
        }
        out
    } else {
        let (album_id, is_pg) = album_of(p, pg, params.album)?;
        let list = match is_pg {
            true => &pg.stills,
            false => &p.stills,
        };
        numbered_in(list, &album_id)
            .into_iter()
            .map(|(s, num)| (s, is_pg, num))
            .collect()
    };
    if targets.is_empty() {
        return Err(Error::invalid("no stills to export"));
    }
    let path_fmt = StillFormat::from_path(params.path);
    let single_file = targets.len() == 1 && path_fmt.is_some() && !params.path.is_dir();
    let format = params.format.or(path_fmt).unwrap_or(StillFormat::Dpx);
    let use_labels = params
        .use_labels
        .unwrap_or(p.settings.use_labels_on_still_export);
    let display_lut = params
        .with_display_lut
        .then(|| p.settings.viewer_lut_file())
        .flatten();
    let (still_dir, pg_dir) = (env.stills_dir(), env.powergrades_dir());
    let out_dir = match single_file {
        true => params
            .path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new(".")),
        false => params.path,
    };
    let mut used_stems: HashSet<String> = HashSet::new();
    let mut exported = Vec::with_capacity(targets.len());
    for (s, is_pg, number) in targets {
        let base_stem = if single_file {
            params
                .path
                .file_stem()
                .map(|x| x.to_string_lossy().into_owned())
                .filter(|x| !x.is_empty())
                .unwrap_or_else(|| clean_stem(&number))
        } else {
            let label = s.label.trim();
            let prefix = params.prefix.map(str::trim).unwrap_or("");
            if use_labels && !label.is_empty() {
                format!("{}_{}", clean_stem(label), clean_stem(&number))
            } else if !prefix.is_empty() {
                format!("{}_{}", clean_stem(prefix), clean_stem(&number))
            } else {
                clean_stem(&number)
            }
        };
        let mut stem = base_stem.clone();
        let mut suffix = 2usize;
        while !used_stems.insert(stem.to_ascii_lowercase()) {
            stem = format!("{base_stem}_{suffix}");
            suffix += 1;
        }
        let drx_path = out_dir.join(format!("{stem}.drx"));
        let image_path = format
            .is_image()
            .then(|| out_dir.join(format!("{stem}.{}", format.ext())));
        if !dry_run {
            let sidecar = StillSidecar::of_still(s);
            let bytes = serde_json::to_vec_pretty(&sidecar)
                .map_err(|e| Error::internal(format!("serializing .drx: {e}")))?;
            if let Some(img) = &image_path {
                let src_dir = if is_pg { &pg_dir } else { &still_dir };
                let src_exr = src_dir.join(&s.picture);
                env.export_still_image(&src_exr, format, display_lut, img)?;
            }
            env.write_file(&drx_path, &bytes)?;
        }
        exported.push(json!({
            "still": s.id,
            "image": image_path,
            "drx": drx_path,
        }));
    }
    Ok(json!({ "exported": exported }))
}

struct ImportGroup {
    stem: String,
    dir: PathBuf,
    image: Option<PathBuf>,
    drx: Option<PathBuf>,
}

fn find_sibling_image(env: &dyn Sources, dir: &Path, stem: &str) -> Option<PathBuf> {
    for ext in StillFormat::IMAGE_EXTENSIONS {
        let cand = dir.join(format!("{stem}.{ext}"));
        if env.exists(&cand) {
            return Some(cand);
        }
        let upper = dir.join(format!("{stem}.{}", ext.to_ascii_uppercase()));
        if env.exists(&upper) {
            return Some(upper);
        }
    }
    None
}

fn find_sibling_lut(env: &dyn Sources, dir: &Path, stem: &str) -> Option<PathBuf> {
    for ext in vidcut_project::cube::EXTENSIONS {
        let cand = dir.join(format!("{stem}.{ext}"));
        if env.exists(&cand) {
            return Some(cand);
        }
        let upper = dir.join(format!("{stem}.{}", ext.to_ascii_uppercase()));
        if env.exists(&upper) {
            return Some(upper);
        }
    }
    None
}

fn validate_sidecar(sc: &mut StillSidecar, path: &Path) -> Result<()> {
    let g = sc.grab.raw_mut();
    g.unshare();
    if g.layers == 0 {
        return Err(Error::invalid(format!(
            "{}: still has 0 node stack layers",
            path.display()
        )));
    }
    let f = &g.source;
    if !(f.first <= f.at && f.at <= f.last && f.origin.is_finite()) {
        return Err(Error::invalid(format!(
            "{}: still frame {} is outside {}..={}",
            path.display(),
            f.at,
            f.first,
            f.last
        )));
    }
    if let Some(g) = &g.grade {
        grade::checked(g).map_err(|e| {
            Error::invalid(format!("{}: clip grade: {}", path.display(), e.message))
        })?;
    }
    if let Some(g) = &g.timeline_grade {
        grade::checked(g).map_err(|e| {
            Error::invalid(format!("{}: timeline grade: {}", path.display(), e.message))
        })?;
        if g.is_masked() || !g.layers.is_empty() || !g.kept_layers.is_empty() {
            return Err(Error::invalid(format!(
                "{}: timeline grade cannot have layers or a Magic Mask",
                path.display()
            )));
        }
        if g.alpha.is_some() {
            return Err(Error::invalid(format!(
                "{}: timeline grade cannot have an Alpha Output",
                path.display()
            )));
        }
    }
    Ok(())
}

pub struct StillImportParams<'a> {
    pub paths: &'a [PathBuf],
    pub album: Option<&'a str>,
    pub with_output_lut: bool,
    pub output_lut: Option<&'a Path>,
}

pub fn import_stills(
    p: &mut Project,
    pg: &mut PowerGrades,
    env: &dyn Sources,
    params: StillImportParams<'_>,
    dry_run: bool,
) -> Result<Value> {
    let StillImportParams {
        paths,
        album,
        with_output_lut,
        output_lut,
    } = params;
    if paths.is_empty() {
        return Err(Error::usage("give at least one file to import"));
    }
    let (album_id, is_pg) = album_of(p, pg, album)?;
    if let Some(lut) = output_lut
        && !env.exists(lut)
    {
        return Err(Error::not_found(format!(
            "output LUT not found: {}",
            lut.display()
        )));
    }
    let mut groups: Vec<ImportGroup> = Vec::new();
    let mut index: HashMap<(PathBuf, String), usize> = HashMap::new();
    for path in paths {
        let Some(fmt) = StillFormat::from_path(path) else {
            return Err(Error::usage(format!(
                "{}: unsupported still file format",
                path.display()
            )));
        };
        if !env.exists(path) {
            return Err(Error::not_found(format!("{}: not found", path.display())));
        }
        let dir = path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::usage(format!("{}: missing filename", path.display())))?;
        let key = (dir.clone(), stem.to_ascii_lowercase());
        let slot = match index.get(&key) {
            Some(&i) => i,
            None => {
                let i = groups.len();
                index.insert(key, i);
                groups.push(ImportGroup {
                    stem,
                    dir,
                    image: None,
                    drx: None,
                });
                i
            }
        };
        if fmt == StillFormat::Drx {
            groups[slot].drx = Some(path.clone());
        } else {
            groups[slot].image = Some(path.clone());
        }
    }
    let dest_dir = match is_pg {
        true => env.powergrades_dir(),
        false => env.stills_dir(),
    };
    let timeline = p.checked_out_timeline().unwrap_or_default().to_string();
    let mut prepared = Vec::with_capacity(groups.len());
    for g in groups {
        let drx = g.drx.or_else(|| {
            let sib = g.dir.join(format!("{}.drx", g.stem));
            env.exists(&sib).then_some(sib)
        });
        let image = g.image.or_else(|| find_sibling_image(env, &g.dir, &g.stem));
        let sidecar = match &drx {
            Some(path) => {
                let bytes = env.read_file(path)?;
                let mut sc = StillSidecar::parse(&bytes, p.fps())
                    .map_err(|e| Error::invalid(format!("{}: {e}", path.display())))?;
                validate_sidecar(&mut sc, path)?;
                Some(sc)
            }
            None => None,
        };
        let lut = output_lut.map(Path::to_path_buf).or_else(|| {
            with_output_lut
                .then(|| find_sibling_lut(env, &g.dir, &g.stem))
                .flatten()
        });
        prepared.push((g.stem, image, lut, sidecar));
    }
    let mut ids = Vec::with_capacity(prepared.len());
    for (stem, image, lut, sidecar) in prepared {
        let picture = match dry_run {
            true => "dry-run.exr".to_string(),
            false => env.import_still_image(image.as_deref(), lut.as_deref(), &dest_dir)?,
        };
        let id = match is_pg {
            true => pg.alloc_still_id(),
            false => p.alloc_still_id(),
        };
        let (label, grab) = match sidecar {
            Some(sc) if sc.label.is_empty() => (stem, sc.grab),
            Some(sc) => (sc.label, sc.grab),
            None => (stem, Copied::new(Grab::default(), p.fps())),
        };
        let still = Still {
            id: id.clone(),
            album: album_id.clone(),
            clip: String::new(),
            timeline: timeline.clone(),
            track: 1,
            shot: 1,
            grab,
            label,
            picture,
            imported: true,
        };
        match is_pg {
            true => pg.stills.push(still),
            false => p.stills.push(still),
        }
        ids.push(id);
    }
    Ok(json!({ "stills": ids }))
}

#[cfg(test)]
mod tests {

    use vidcut_project::model::{Album, AlbumSort, SortOrder, sorted_albums};

    #[test]
    fn album_sort_orders_by_date_created_and_name() {
        let list = vec![
            Album {
                id: "a1".into(),
                name: "Stills 1".into(),
            },
            Album {
                id: "a2".into(),
                name: "beta".into(),
            },
            Album {
                id: "a3".into(),
                name: "Alpha".into(),
            },
        ];
        let ids = |s, o| -> Vec<&str> {
            sorted_albums(&list, s, o)
                .into_iter()
                .map(|a| a.id.as_str())
                .collect()
        };
        assert_eq!(
            ids(AlbumSort::DateCreated, SortOrder::Ascending),
            ["a1", "a2", "a3"]
        );
        assert_eq!(
            ids(AlbumSort::DateCreated, SortOrder::Descending),
            ["a3", "a2", "a1"]
        );
        assert_eq!(
            ids(AlbumSort::Name, SortOrder::Ascending),
            ["a3", "a2", "a1"]
        );
        assert_eq!(
            ids(AlbumSort::Name, SortOrder::Descending),
            ["a1", "a2", "a3"]
        );
    }
}
