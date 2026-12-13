use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::effect_keys::Keyed as _;
use crate::error::{Error, Result};
use crate::model::{
    Album, AlbumKind, ApplyKeys, Clip, Grade, GradeKey, GradeKeyKind, GradeNode, GradeTool, Memory,
    PowerGrades, Project, Still, StillFormat, StillSidecar, StillSource, TrackKind,
};
use crate::request::{GradeLevel, GroupGrade};
use crate::sources::Sources;

use super::grade::{self, GradeOf};
use super::locate;

pub fn color_clip(p: &Project, at: i64) -> Option<String> {
    p.tracks
        .iter()
        .rev()
        .filter(|t| t.kind == TrackKind::Video && t.video_enabled)
        .flat_map(|t| t.clips.iter())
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
            let g = super::color_groups::of_clip(p, clip)?;
            (g.grade(side).cloned(), None, 1)
        }
        None => (
            grade::whole(p, clip)?,
            p.timeline_grade().cloned(),
            p.settings.node_stack_layers.len(),
        ),
    };
    let source = source_of(p, clip, Some(frame))?;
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
                frame,
                track,
                shot,
                layers,
                source,
                grade,
                timeline_grade,
                label: String::new(),
                picture,
                timeline_mode: matches!(level, GradeLevel::Timeline),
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
                    frame,
                    source,
                    layers,
                    grade,
                    timeline_grade,
                    picture,
                    timeline_mode: matches!(level, GradeLevel::Timeline),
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
    let key = |o: &Still| (o.frame, at(&o.id));
    let same = |o: &&Still| {
        !o.imported
            && (o.album == s.album && o.timeline == s.timeline)
            && (o.track, o.shot) == (s.track, s.shot)
            && key(o) < key(s)
    };
    let n = stills.iter().filter(same).count() + 1;
    match s.timeline_mode {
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
            frame: s.frame,
            source: s.source,
            layers: s.layers,
            grade: s.grade,
            timeline_grade: s.timeline_grade,
            picture: s.picture,
            timeline_mode: s.timeline_mode,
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
        frame: m.frame,
        track,
        shot,
        layers: m.layers,
        source: m.source,
        grade: m.grade,
        timeline_grade: m.timeline_grade,
        label: String::new(),
        picture: m.picture,
        timeline_mode: m.timeline_mode,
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
    let m = memory_found(p, slot)?.clone();
    let name = format!("memory {}", m.slot);
    let size = p.frame_size();
    match (level, level.group()) {
        (GradeLevel::Timeline, _) => {
            if !clips.is_empty() {
                return Err(Error::usage(
                    "the timeline grade goes to the open timeline: leave out `clips`",
                ));
            }
            if m.timeline_grade.as_ref().is_some_and(keyed) {
                return Err(refused(&name, "timeline grade", "Load Memory"));
            }
            let g = m
                .timeline_grade
                .unwrap_or_else(|| Grade::usual(p.frame_size()));
            grade::store(p, &GradeOf::Timeline, &g)?;
            Ok(())
        }
        (_, Some(side)) => {
            if clips.is_empty() {
                return Err(Error::usage("give the clips that get the grade"));
            }
            let g = (m.grade.as_ref()).map_or_else(|| Grade::usual(size), |g| g.layer(1, size));
            if keyed(&g) {
                return Err(refused(&name, "clip grade", "Load Memory"));
            }
            for of in super::color_groups::grades_of(p, clips, side)? {
                grade::store(p, &of, &g)?;
            }
            Ok(())
        }
        _ => {
            if clips.is_empty() {
                return Err(Error::usage("give the clips that get the grade"));
            }
            let from = if m.layers > 1 { layer } else { 1 };
            let g = (m.grade.as_ref()).map_or_else(|| Grade::usual(size), |g| g.layer(from, size));
            if keyed(&g) {
                return Err(refused(&name, "clip grade", "Load Memory"));
            }
            for id in clips {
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
    let m = memory_found(p, slot)?.clone();
    let held = (m.grade, m.timeline_grade, m.source, m.frame);
    given(p, held, (level, clips, layer), (keys, at))
}

pub fn memories(p: &Project, dir: &Path) -> Value {
    let memories: Vec<Value> = (p.memories.iter())
        .map(|m| {
            json!({
                "slot": m.slot,
                "clip": m.clip,
                "timeline": m.timeline,
                "frame": m.frame,
                "picture": dir.join(&m.picture),
                "keyframes": m.grade.as_ref().is_some_and(keyed),
                "timeline_keyframes": m.timeline_grade.as_ref().is_some_and(keyed),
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

fn placed(g: &mut Grade, from: &StillSource, to: &StillSource, by: Option<i64>) {
    match by {
        Some(by) => g.visit_nodes_mut(&mut |d| {
            grade::shift_tracks(d.windows.iter_mut(), by);
        }),
        None => {
            g.visit_nodes_mut(&mut |d| {
                for i in 0..d.windows.len() {
                    d.fold_moves(i, from.at as f64);
                    let w = &mut d.windows[i];
                    w.track = w.track.as_ref().and_then(|t| t.held(from.at));
                }
            });
        }
    }
    g.visit_nodes_mut(&mut |d| {
        if d.key_frames().is_empty() {
            return;
        }
        let Some(by) = by else {
            held(d, from.at);
            return;
        };
        for k in &mut d.keys {
            k.frame += by;
        }
        if let Some(e) = &mut d.effect {
            for c in &mut e.keys {
                for k in &mut c.keys {
                    k.frame += by;
                }
            }
        }
        if !(d.key_frames().iter()).any(|f| (to.first..=to.last).contains(f)) {
            held(d, to.first);
        }
    });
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
    let (still, _) = found(p, pg, id)?;
    let still = still.clone();
    let held = (still.grade, still.timeline_grade, still.source, still.frame);
    given(p, held, (level, clips, layer), (keys, at))
}

fn given(
    p: &mut Project,
    (clip_grade, timeline_grade, source, frame): (Option<Grade>, Option<Grade>, StillSource, i64),
    (level, clips, layer): (GradeLevel, &[String], Option<usize>),
    (keys, at): (ApplyKeys, Option<i64>),
) -> Result<()> {
    if matches!(level, GradeLevel::Timeline) {
        if layer.is_some() {
            return Err(Error::usage(
                "the timeline grade has no node stack layers: leave out `layer`",
            ));
        }
        return to_timeline(p, timeline_grade, clips, (frame, keys, at));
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
        return to_group(p, (clip_grade, source), (side, clips));
    }
    let size = p.frame_size();
    let g = match layer {
        Some(l) => {
            grade::layer_checked(p, l)?;
            clip_grade
                .as_ref()
                .map_or_else(|| Grade::usual(size), |g| g.layer(l, size))
        }
        None => clip_grade.unwrap_or_else(|| Grade::usual(size)),
    };
    let fps = p.fps().as_f64();
    for clip in clips {
        let to = target(p, clip, keys, at)?;
        let mut placed_grade = g.clone();
        let by = shift(keys, &source, &to, fps);
        placed(&mut placed_grade, &source, &to, by);
        match layer {
            Some(l) => grade::apply_layer(p, &placed_grade, l, std::slice::from_ref(clip))?,
            None => grade::apply(p, &placed_grade, std::slice::from_ref(clip))?,
        }
    }
    Ok(())
}

fn to_group(
    p: &mut Project,
    (clip_grade, source): (Option<Grade>, StillSource),
    (side, clips): (GroupGrade, &[String]),
) -> Result<()> {
    let size = p.frame_size();
    let g = (clip_grade.as_ref()).map_or_else(|| Grade::usual(size), |g| g.layer(1, size));
    let g = frozen(p, g, source.at);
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
    timeline_grade: Option<Grade>,
    clips: &[String],
    (grab_frame, keys, at): (i64, ApplyKeys, Option<i64>),
) -> Result<()> {
    if !clips.is_empty() {
        return Err(Error::usage(
            "the timeline grade goes to the open timeline: leave out `clips`",
        ));
    }
    let Some(mut g) = timeline_grade else {
        let g = Grade::usual(p.frame_size());
        grade::store(p, &GradeOf::Timeline, &g)?;
        return Ok(());
    };
    if keyed(&g) || g.is_tracked() {
        let last = p.end().saturating_sub(1).max(0);
        let from = StillSource {
            first: 0,
            last: last.max(grab_frame),
            at: grab_frame,
            origin: 0.0,
        };
        let to_at = match keys {
            ApplyKeys::CurrentFrame => {
                at.ok_or_else(|| Error::usage("give `at`: the frame for the grabbed frame"))?
            }
            _ => grab_frame,
        };
        let to = StillSource {
            first: 0,
            last: last.max(to_at),
            at: to_at,
            origin: 0.0,
        };
        let by = match keys {
            ApplyKeys::None => None,
            ApplyKeys::StartFrames | ApplyKeys::SourceTimecode => Some(0),
            ApplyKeys::CurrentFrame => Some(to_at - grab_frame),
        };
        placed(&mut g, &from, &to, by);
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
        let graph = match of {
            GradeOf::Clip(_, layer) => {
                let g = still.grade.as_ref();
                g.map_or_else(|| Grade::usual(size), |g| g.layer(*layer, size))
            }
            GradeOf::Group(..) => {
                let g = still.grade.as_ref();
                let g = g.map_or_else(|| Grade::usual(size), |g| g.layer(1, size));
                frozen(p, g, still.source.at)
            }
            GradeOf::Timeline => {
                let Some(g) = still.timeline_grade.clone() else {
                    continue;
                };
                g
            }
        };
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
                "frame": s.frame,
                "number": number_in(&p.stills, s),
                "label": s.label,
                "picture": stills_dir.join(&s.picture),
                "keyframes": s.grade.as_ref().is_some_and(keyed),
                "timeline_keyframes": s.timeline_grade.as_ref().is_some_and(keyed),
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
            "frame": s.frame,
            "number": number_in(&pg.stills, s),
            "label": s.label,
            "picture": pg_dir.join(&s.picture),
            "keyframes": s.grade.as_ref().is_some_and(keyed),
            "timeline_keyframes": s.timeline_grade.as_ref().is_some_and(keyed),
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
    for ext in crate::cube::EXTENSIONS {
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
    if sc.layers == 0 {
        return Err(Error::invalid(format!(
            "{}: still has 0 node stack layers",
            path.display()
        )));
    }
    let f = &sc.source;
    if !(f.first <= f.at && f.at <= f.last && f.origin.is_finite()) {
        return Err(Error::invalid(format!(
            "{}: still frame {} is outside {}..={}",
            path.display(),
            f.at,
            f.first,
            f.last
        )));
    }
    if let Some(g) = sc.grade.as_mut() {
        g.visit_nodes_mut(&mut |d| d.shared = None);
        grade::checked(g).map_err(|e| {
            Error::invalid(format!("{}: clip grade: {}", path.display(), e.message))
        })?;
    }
    if let Some(g) = sc.timeline_grade.as_mut() {
        g.visit_nodes_mut(&mut |d| d.shared = None);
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
                let mut sc = StillSidecar::parse(&bytes)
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
        let (label, frame, layers, source, grade, timeline_grade, timeline_mode) = match sidecar {
            Some(sc) => {
                let label = if sc.label.is_empty() { stem } else { sc.label };
                (
                    label,
                    sc.frame,
                    sc.layers,
                    sc.source,
                    sc.grade,
                    sc.timeline_grade,
                    sc.timeline_mode,
                )
            }
            None => (stem, 0, 1, StillSource::default(), None, None, false),
        };
        let still = Still {
            id: id.clone(),
            album: album_id.clone(),
            clip: String::new(),
            timeline: timeline.clone(),
            frame,
            track: 1,
            shot: 1,
            layers,
            source,
            grade,
            timeline_grade,
            label,
            picture,
            timeline_mode,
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
    use serde_json::json;

    use crate::model::{Album, AlbumSort, SortOrder, sorted_albums};
    use crate::test_support::Fixture;

    #[test]
    fn powergrade_album_add_and_rename() {
        let mut f = Fixture::new(&[(4.0, false)]);
        let added = f.ok(json!({
            "method": "gallery.album.add",
            "params": { "kind": "powergrade" }
        }));
        assert_eq!(added.result["album"], "p2");
        f.ok(json!({
            "method": "gallery.album.rename",
            "params": { "album": "p2", "name": "Looks" }
        }));
        let list = f.ok(json!({ "method": "gallery.album.list", "params": {} }));
        let names: Vec<(&str, &str)> = list
            .result
            .as_array()
            .unwrap()
            .iter()
            .map(|a| (a["id"].as_str().unwrap(), a["name"].as_str().unwrap()))
            .collect();
        assert_eq!(
            names,
            vec![("a1", "Stills 1"), ("p1", "PowerGrade 1"), ("p2", "Looks")]
        );
    }

    #[test]
    fn last_powergrade_album_cannot_be_removed() {
        let mut f = Fixture::new(&[(4.0, false)]);
        assert_eq!(
            f.err(json!({ "method": "gallery.album.remove", "params": { "album": "p1" } }))
                .message,
            "the Gallery keeps one PowerGrade album at least"
        );
    }

    #[test]
    fn moving_still_to_powergrade_returns_new_id_and_undoes() {
        let mut f = Fixture::new(&[(6.0, false)]);
        let a = f.append("m1", 0, 50);
        f.ok(json!({ "method": "grade.set", "params": { "clips": a, "contrast": 1.4 } }));
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "10f" } }));
        let moved = f.ok(json!({
            "method": "gallery.move",
            "params": { "stills": "s1", "album": "p1" }
        }));
        assert_eq!(moved.result["moved"]["s1"], "pg1");
        let all = f.ok(json!({ "method": "gallery.get", "params": {} }));
        assert_eq!(all.result[0]["id"], "pg1");
        f.ok(json!({ "method": "history.undo", "params": { "steps": 1 } }));
        let after = f.ok(json!({ "method": "gallery.get", "params": {} }));
        assert_eq!(after.result[0]["id"], "s1");
    }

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

    #[test]
    fn memory_to_still_copies_into_powergrade_and_undoes() {
        let mut f = Fixture::new(&[(4.0, false)]);
        let a = f.append("m1", 0, 50);
        f.ok(json!({ "method": "grade.set", "params": { "clips": a, "saturation": 75.0 } }));
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f", "memory": "A" } }));
        let pg = f.ok(json!({
            "method": "gallery.memory.to_still",
            "params": { "memory": "A", "album": "p1" }
        }));
        assert_eq!(pg.result["still"], "pg1");
        let mems = f.ok(json!({ "method": "gallery.memory.list", "params": {} }));
        assert_eq!(mems.result[0]["slot"], "A");
        f.ok(json!({ "method": "history.undo", "params": { "steps": 1 } }));
        assert!(
            crate::Env::load_powergrades(&f.env)
                .unwrap()
                .stills
                .is_empty()
        );
    }

    #[test]
    fn grade_apply_exact_restores_timeline_and_validates_args() {
        let mut f = Fixture::new(&[(4.0, false)]);
        f.append("m1", 0, 50);
        let orig = crate::model::Grade::usual(f.editor.project().frame_size());
        f.ok(json!({ "method": "grade.set", "params": { "timeline": true, "contrast": 1.6 } }));
        f.ok(json!({
            "method": "grade.apply",
            "params": { "grade": orig, "level": "timeline", "exact": true }
        }));
        assert!(f.editor.project().timeline_grade().is_none());
        assert_eq!(
            f.err(json!({
                "method": "grade.apply",
                "params": { "grade": orig, "level": "timeline" }
            }))
            .message,
            "`level` requires `exact`"
        );
    }

    #[test]
    fn disk_backed_history_undoes_powergrade_move_without_clobbering_other_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.vidcut");
        let f = Fixture::new(&[(4.0, false)]);
        let store = crate::store::Store::create(&path, f.editor.project()).unwrap();
        let run = |ed: &mut crate::Editor, req: serde_json::Value| {
            ed.apply(crate::Envelope::from_json(req).unwrap(), &f.env, None)
                .unwrap()
        };
        let mut ed = store.load().unwrap();
        run(
            &mut ed,
            json!({ "method": "edit.append", "params": { "media": "m1", "range": "0f..50f" } }),
        );
        run(
            &mut ed,
            json!({ "method": "gallery.grab", "params": { "at": "5f" } }),
        );
        run(
            &mut ed,
            json!({ "method": "gallery.move", "params": { "stills": "s1", "album": "p1" } }),
        );
        store.save(&mut ed).unwrap();

        let mut other = crate::Env::load_powergrades(&f.env).unwrap();
        other.albums.push(Album {
            id: "p9".into(),
            name: "Other Project".into(),
        });
        crate::Env::save_powergrades(&f.env, &other).unwrap();

        let mut ed = crate::store::Store::open(&path).unwrap().load().unwrap();
        run(
            &mut ed,
            json!({ "method": "history.undo", "params": { "steps": 1 } }),
        );
        let pg = crate::Env::load_powergrades(&f.env).unwrap();
        assert!(pg.stills.is_empty());
        assert!(pg.album("p9").is_some());
        assert_eq!(
            run(&mut ed, json!({ "method": "gallery.get", "params": {} })).result[0]["id"],
            "s1"
        );
    }

    #[test]
    fn disk_backed_history_restores_powergrade_branch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.vidcut");
        let f = Fixture::new(&[(4.0, false)]);
        let store = crate::store::Store::create(&path, f.editor.project()).unwrap();
        let run = |ed: &mut crate::Editor, req: serde_json::Value| {
            ed.apply(crate::Envelope::from_json(req).unwrap(), &f.env, None)
                .unwrap()
        };
        let mut ed = store.load().unwrap();
        run(
            &mut ed,
            json!({ "method": "edit.append", "params": { "media": "m1", "range": "0f..50f" } }),
        );
        run(
            &mut ed,
            json!({ "method": "gallery.grab", "params": { "at": "5f" } }),
        );
        run(
            &mut ed,
            json!({ "method": "gallery.move", "params": { "stills": "s1", "album": "p1" } }),
        );
        run(
            &mut ed,
            json!({ "method": "history.undo", "params": { "steps": 1 } }),
        );
        run(
            &mut ed,
            json!({ "method": "gallery.album.add", "params": { "name": "Extra" } }),
        );
        store.save(&mut ed).unwrap();

        let mut ed = crate::store::Store::open(&path).unwrap().load().unwrap();
        let h = run(&mut ed, json!({ "method": "history.get", "params": {} })).result;
        let branch = h["branches"][0]["steps"][0]["id"].as_u64().unwrap();
        run(
            &mut ed,
            json!({ "method": "history.restore", "params": { "branch": branch } }),
        );
        assert_eq!(
            run(&mut ed, json!({ "method": "gallery.get", "params": {} })).result[0]["id"],
            "pg1"
        );
        assert_eq!(
            crate::Env::load_powergrades(&f.env).unwrap().stills.len(),
            1
        );
    }

    #[test]
    fn timeline_mode_grab_adds_t_suffix_and_memory_preserves_it() {
        let mut f = Fixture::new(&[(4.0, false)]);
        f.append("m1", 0, 50);
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
        f.ok(json!({
            "method": "gallery.grab",
            "params": { "at": "10f", "grade": "timeline" }
        }));
        f.ok(json!({
            "method": "gallery.memory.copy",
            "params": { "still": "s2", "memory": "A" }
        }));
        f.ok(json!({
            "method": "gallery.memory.to_still",
            "params": { "memory": "A" }
        }));
        let all = f.ok(json!({ "method": "gallery.get", "params": {} }));
        let numbers: Vec<&str> = all
            .result
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["number"].as_str().unwrap())
            .collect();
        assert_eq!(numbers, vec!["1.1.1", "1.1.2.T", "1.1.3.T"]);
    }

    #[test]
    fn timeline_mode_apply_loads_body_one_and_clears_when_empty() {
        let mut f = Fixture::new(&[(4.0, false)]);
        let a = f.append("m1", 0, 50);
        f.ok(json!({ "method": "grade.set", "params": { "clips": a, "saturation": 70.0 } }));
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
        f.ok(json!({ "method": "grade.set", "params": { "timeline": true, "contrast": 1.5 } }));
        f.ok(json!({
            "method": "gallery.grab",
            "params": { "at": "10f", "grade": "timeline" }
        }));
        f.ok(json!({
            "method": "gallery.apply",
            "params": { "still": "s1", "grade": "timeline" }
        }));
        assert!(f.editor.project().timeline_grade().is_none());
        f.ok(json!({
            "method": "gallery.apply",
            "params": { "still": "s2", "grade": "timeline" }
        }));
        let tl = f.editor.project().timeline_grade().unwrap();
        assert_eq!(tl.corrector(1).unwrap().contrast, 1.5);
    }

    #[test]
    fn timeline_mode_apply_supports_keyed_timeline_grade() {
        let mut f = Fixture::new(&[(6.0, false)]);
        f.append("m1", 0, 100);
        f.ok(json!({
            "method": "grade.keys.add",
            "params": { "timeline": true, "at": "10f", "kind": "dynamic" }
        }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "timeline": true, "at": "10f", "contrast": 1.2 }
        }));
        f.ok(json!({
            "method": "grade.keys.add",
            "params": { "timeline": true, "at": "30f", "kind": "dynamic" }
        }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "timeline": true, "at": "30f", "contrast": 1.8 }
        }));
        f.ok(json!({
            "method": "gallery.grab",
            "params": { "at": "20f", "grade": "timeline" }
        }));
        f.ok(json!({ "method": "grade.clear", "params": { "timeline": true } }));
        f.ok(json!({
            "method": "gallery.apply",
            "params": { "still": "s1", "grade": "timeline", "keyframes": "none" }
        }));
        let g = f.editor.project().timeline_grade().unwrap();
        assert!(g.key_frames().is_empty());
        assert_eq!(g.corrector(1).unwrap().contrast, 1.2);
        f.ok(json!({
            "method": "gallery.apply",
            "params": { "still": "s1", "grade": "timeline", "keyframes": "start_frames" }
        }));
        assert_eq!(
            f.editor.project().timeline_grade().unwrap().key_frames(),
            vec![10, 30]
        );
        f.ok(json!({
            "method": "gallery.apply",
            "params": {
                "still": "s1",
                "grade": "timeline",
                "keyframes": "current_frame",
                "at": "40f"
            }
        }));
        assert_eq!(
            f.editor.project().timeline_grade().unwrap().key_frames(),
            vec![30, 50]
        );
    }

    #[test]
    fn apply_active_layer_replaces_only_requested_layer() {
        let mut f = Fixture::new(&[(6.0, false)]);
        let a = f.append("m1", 0, 50);
        let b = f.append("m1", 0, 50);
        f.ok(json!({
            "method": "project.set",
            "params": { "node_stack_layers": ["L1", "L2"] }
        }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": a, "layer": 1, "gain": [2.0, 2.0, 2.0, 2.0] }
        }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": a, "layer": 2, "lift": [0.1, 0.1, 0.1, 0.1] }
        }));
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": b, "layer": 1, "contrast": 1.3 }
        }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": b, "layer": 2, "contrast": 1.7 }
        }));
        f.ok(json!({
            "method": "gallery.apply",
            "params": { "still": "s1", "clips": [b], "layer": 2 }
        }));
        let size = f.editor.project().frame_size();
        let whole = crate::ops::grade::whole(f.editor.project(), &b)
            .unwrap()
            .unwrap();
        assert_eq!(whole.layer(1, size).corrector(1).unwrap().contrast, 1.3);
        assert_eq!(
            whole.layer(2, size).corrector(1).unwrap().lift,
            [0.1, 0.1, 0.1, 0.1]
        );
        assert_eq!(whole.layer(2, size).corrector(1).unwrap().contrast, 1.0);
    }

    #[test]
    fn align_keyframes_to_current_frame_shifts_all_nodes_uniformly_on_m_2n() {
        let mut f = Fixture::new(&[(20.0, false)]);
        let a = f.append("m1", 0, 60);
        let b = f.append("m1", 300, 400);
        f.ok(json!({ "method": "grade.add", "params": { "clip": a, "add": "serial", "node": 1 } }));
        for (node, frame) in [(1, 20), (1, 40), (2, 25), (2, 35)] {
            f.ok(json!({
                "method": "grade.keys.add",
                "params": { "clip": a, "node": node, "at": format!("{frame}f"), "kind": "dynamic" }
            }));
        }
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "30f" } }));
        f.ok(json!({
            "method": "gallery.apply",
            "params": {
                "still": "s1",
                "clips": [b],
                "keyframes": "current_frame",
                "at": "90f"
            }
        }));
        let g = crate::ops::grade::whole(f.editor.project(), &b)
            .unwrap()
            .unwrap();
        assert_eq!(g.node(1).unwrap().key_frames(), vec![320, 340]);
        assert_eq!(g.node(2).unwrap().key_frames(), vec![325, 335]);
    }

    #[test]
    fn align_keyframes_to_current_frame_matches_m_a10_and_m_a50() {
        let mut f = Fixture::new(&[(20.0, false)]);
        let a = f.append("m1", 0, 60);
        let b = f.append("m1", 300, 400);
        for frame in [20, 40] {
            f.ok(json!({
                "method": "grade.keys.add",
                "params": { "clip": a, "node": 1, "at": format!("{frame}f"), "kind": "dynamic" }
            }));
        }
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "10f" } }));
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "50f" } }));
        f.ok(json!({
            "method": "gallery.apply",
            "params": { "still": "s1", "clips": [b], "keyframes": "current_frame", "at": "90f" }
        }));
        let g1 = crate::ops::grade::whole(f.editor.project(), &b)
            .unwrap()
            .unwrap();
        assert_eq!(g1.node(1).unwrap().key_frames(), vec![340, 360]);
        f.ok(json!({
            "method": "gallery.apply",
            "params": { "still": "s2", "clips": [b], "keyframes": "current_frame", "at": "90f" }
        }));
        let g2 = crate::ops::grade::whole(f.editor.project(), &b)
            .unwrap()
            .unwrap();
        assert_eq!(g2.node(1).unwrap().key_frames(), vec![300, 320]);
    }

    #[test]
    fn gallery_append_splices_onto_picture_link_and_keeps_keyframes() {
        let mut f = Fixture::new(&[(6.0, false)]);
        let a = f.append("m1", 0, 50);
        let b = f.append("m1", 0, 50);
        f.ok(json!({ "method": "grade.set", "params": { "clips": a, "saturation": 75.0 } }));
        f.ok(json!({
            "method": "grade.keys.add",
            "params": { "clip": a, "node": 1, "at": "5f", "kind": "dynamic" }
        }));
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
        f.ok(json!({ "method": "grade.set", "params": { "clips": b, "contrast": 1.2 } }));
        f.ok(json!({ "method": "grade.add", "params": { "clip": b, "add": "serial", "node": 1 } }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": b, "node": 2, "contrast": 1.6 }
        }));
        f.ok(json!({
            "method": "gallery.append",
            "params": { "still": "s1", "clips": [b], "to_node": 2, "to_input": 0 }
        }));
        let g = crate::ops::grade::whole(f.editor.project(), &b)
            .unwrap()
            .unwrap();
        assert_eq!(g.nodes.len(), 3);
        assert_eq!(g.corrector(1).unwrap().contrast, 1.2);
        assert_eq!(g.corrector(2).unwrap().saturation, 75.0);
        assert_eq!(g.node(2).unwrap().key_frames(), vec![5]);
        assert_eq!(g.corrector(3).unwrap().contrast, 1.6);
        assert_eq!(
            f.err(json!({
                "method": "gallery.append",
                "params": { "still": "s1", "clips": [b], "to_input": 0 }
            }))
            .message,
            "`to_input` requires `to_node`"
        );
    }

    #[test]
    fn gallery_append_compound_wraps_still_and_stacked_flattens_or_bypasses() {
        let mut f = Fixture::new(&[(6.0, false)]);
        let a = f.append("m1", 0, 50);
        let b = f.append("m1", 0, 50);
        f.ok(json!({ "method": "grade.set", "params": { "clips": a, "contrast": 1.2 } }));
        f.ok(json!({
            "method": "grade.keys.add",
            "params": { "clip": a, "node": 1, "at": "10f", "kind": "static" }
        }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": a, "node": 1, "at": "10f", "contrast": 1.9 }
        }));
        f.ok(json!({ "method": "grade.add", "params": { "clip": a, "add": "serial", "node": 1 } }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": a, "node": 2, "saturation": 80.0 }
        }));
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
        f.ok(json!({ "method": "gallery.label", "params": { "still": "s1", "label": "Film" } }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": b, "lift": [0.05, 0.05, 0.05, 0.05] }
        }));
        f.ok(json!({
            "method": "gallery.append",
            "params": { "still": "s1", "clips": [b], "compound": true }
        }));
        let g = crate::ops::grade::whole(f.editor.project(), &b)
            .unwrap()
            .unwrap();
        assert_eq!(g.nodes.len(), 2);
        assert_eq!(g.node(2).unwrap().label, "Film");
        assert!(g.node(2).unwrap().tool.compound().is_some());
        let evaluated = g.at(10.0).stacked().into_owned();
        assert_eq!(evaluated.nodes.len(), 3);
        assert_eq!(evaluated.corrector(1).unwrap().lift, [0.05; 4]);
        assert_eq!(evaluated.corrector(2).unwrap().contrast, 1.9);
        assert_eq!(evaluated.corrector(3).unwrap().saturation, 80.0);
        f.ok(json!({ "method": "grade.set", "params": { "clips": b, "node": 2, "on": false } }));
        let bypassed = crate::ops::grade::whole(f.editor.project(), &b)
            .unwrap()
            .unwrap()
            .stacked()
            .into_owned();
        assert_eq!(bypassed.nodes.len(), 1);
        assert_eq!(bypassed.output.map(|l| l.node), Some(1));
    }

    #[test]
    fn gallery_append_timeline_grade_with_keyframes_succeeds() {
        let mut f = Fixture::new(&[(6.0, false)]);
        f.append("m1", 0, 50);
        f.ok(json!({
            "method": "grade.keys.add",
            "params": { "timeline": true, "at": "15f", "kind": "dynamic" }
        }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "timeline": true, "at": "15f", "contrast": 1.4 }
        }));
        f.ok(json!({
            "method": "gallery.grab",
            "params": { "at": "15f", "grade": "timeline" }
        }));
        f.ok(json!({
            "method": "gallery.append",
            "params": { "still": "s1", "grade": "timeline" }
        }));
        let tl = f.editor.project().timeline_grade().unwrap();
        assert_eq!(tl.nodes.len(), 2);
        assert_eq!(tl.node(2).unwrap().key_frames(), vec![15]);
    }

    #[test]
    fn grade_ripple_to_current_group_ripples_peers_and_refuses_ungrouped() {
        let mut f = Fixture::new(&[(8.0, false)]);
        let a = f.append("m1", 0, 30);
        let b = f.append("m1", 0, 30);
        let c = f.append("m1", 0, 30);
        let d = f.append("m1", 0, 30);
        f.ok(json!({ "method": "color_group.add", "params": { "clips": [a, b, c] } }));
        let before = f
            .ok(json!({ "method": "grade.copy", "params": { "clip": a, "node": 1 } }))
            .result["settings"]
            .clone();
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": a, "node": 1, "saturation": 80.0 }
        }));
        let r = f.ok(json!({
            "method": "grade.ripple",
            "params": { "clip": a, "node": 1, "before": before, "group": true }
        }));
        assert_eq!(r.result["clips"], json!([b, c]));
        let sat = |id: &str| {
            crate::ops::grade::whole(f.editor.project(), id)
                .unwrap()
                .map_or(50.0, |g| g.corrector(1).unwrap().saturation)
        };
        assert_eq!(sat(&b), 80.0);
        assert_eq!(sat(&c), 80.0);
        assert_eq!(sat(&d), 50.0);
        assert_eq!(
            f.err(json!({
                "method": "grade.ripple",
                "params": { "clip": d, "node": 1, "before": before, "group": true }
            }))
            .message,
            format!("{d} is in no color group")
        );
        assert_eq!(
            f.err(json!({
                "method": "grade.ripple",
                "params": {
                    "clip": a,
                    "node": 1,
                    "before": before,
                    "clips": [b],
                    "group": true
                }
            }))
            .message,
            "give `clips` or `group`, not both"
        );
    }

    #[test]
    fn grade_set_mixer_rejects_compound_and_matte_nodes() {
        let mut f = Fixture::new(&[(6.0, false)]);
        let a = f.append("m1", 0, 40);
        let b = f.append("m1", 0, 40);
        f.ok(json!({ "method": "grade.set", "params": { "clips": a, "contrast": 1.6 } }));
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
        f.ok(json!({
            "method": "gallery.append",
            "params": { "still": "s1", "clips": b, "compound": true }
        }));
        let matte = f.ok(json!({
            "method": "grade.add",
            "params": { "clip": b, "add": "matte", "matte": "m1" }
        }));
        let matte_node = matte.result["node"].as_u64().unwrap() as u32;
        assert_eq!(
            f.err(json!({
                "method": "grade.set",
                "params": { "clips": b, "node": 2, "mixer": "layer_mixer" }
            }))
            .message,
            "node 2 is a compound node"
        );
        assert_eq!(
            f.err(json!({
                "method": "grade.set",
                "params": { "clips": b, "node": matte_node, "mixer": "parallel_mixer" }
            }))
            .message,
            format!("node {matte_node} is a matte node")
        );
        let g = crate::ops::grade::whole(f.editor.project(), &b)
            .unwrap()
            .unwrap();
        assert!(g.node(2).unwrap().tool.compound().is_some());
        assert!(matches!(
            g.node(matte_node).unwrap().tool,
            crate::model::GradeTool::Matte(_)
        ));
    }

    #[test]
    fn compound_inner_keys_do_not_break_grade_key_frames_and_remove() {
        let mut f = Fixture::new(&[(6.0, false)]);
        let a = f.append("m1", 0, 40);
        let b = f.append("m1", 0, 40);
        f.ok(json!({
            "method": "grade.keys.add",
            "params": { "clip": a, "node": 1, "at": "25f", "kind": "static" }
        }));
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
        f.ok(json!({
            "method": "grade.keys.add",
            "params": { "clip": b, "node": 1, "at": "50f", "kind": "static" }
        }));
        f.ok(json!({
            "method": "gallery.append",
            "params": { "still": "s1", "clips": b, "compound": true }
        }));
        let g = crate::ops::grade::whole(f.editor.project(), &b)
            .unwrap()
            .unwrap();
        assert!(g.is_keyed());
        assert_eq!(g.key_frames(), vec![10]);
        f.ok(json!({
            "method": "grade.keys.remove",
            "params": { "clip": b, "frames": g.key_frames() }
        }));
        let after = crate::ops::grade::whole(f.editor.project(), &b)
            .unwrap()
            .unwrap();
        assert!(after.key_frames().is_empty());
        assert!(after.is_keyed());
    }

    #[test]
    fn clip_filter_finds_matte_and_tracked_nodes_inside_compound() {
        let mut f = Fixture::new(&[(6.0, false)]);
        let a = f.append("m1", 0, 40);
        let b = f.append("m1", 0, 40);
        f.ok(json!({
            "method": "grade.add",
            "params": { "clip": a, "add": "matte", "matte": "m1" }
        }));
        let mut g = crate::ops::grade::whole(f.editor.project(), &a)
            .unwrap()
            .unwrap();
        g.nodes[0].windows[0].track = Some(crate::model::WindowTrack {
            first: 0,
            matrices: std::sync::Arc::new(vec![Some([
                1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0,
            ])]),
        });
        f.ok(json!({
            "method": "grade.apply",
            "params": { "clips": a, "grade": g, "exact": true }
        }));
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
        f.ok(json!({
            "method": "gallery.append",
            "params": { "still": "s1", "clips": b, "compound": true }
        }));
        let p = f.editor.project();
        let clip_b = p.clip(&b).unwrap();
        assert!(crate::ops::clip_filter::admits(
            p,
            clip_b,
            &crate::model::ClipFilter::MatteNodes
        ));
        assert!(crate::ops::clip_filter::admits(
            p,
            clip_b,
            &crate::model::ClipFilter::Tracked
        ));
    }

    #[test]
    fn timeline_apply_folds_and_shifts_unkeyed_window_moves() {
        let mut f = Fixture::new(&[(6.0, false)]);
        f.append("m1", 0, 60);
        f.ok(json!({
            "method": "grade.window.set",
            "params": { "timeline": true, "node": 1, "window": 0, "on": true }
        }));
        f.ok(json!({
            "method": "grade.window.set",
            "params": {
                "timeline": true,
                "node": 1,
                "window": 0,
                "at": "10f",
                "frame_mode": true,
                "pan": 15.0
            }
        }));
        f.ok(json!({
            "method": "gallery.grab",
            "params": { "at": "10f", "grade": "timeline" }
        }));
        f.ok(json!({
            "method": "gallery.apply",
            "params": { "still": "s1", "grade": "timeline", "keyframes": "none" }
        }));
        let folded = f.editor.project().timeline_grade().unwrap();
        assert!(folded.nodes[0].windows[0].moves.is_empty());
        assert_eq!(folded.nodes[0].windows[0].pan, 15.0);
        f.ok(json!({
            "method": "gallery.apply",
            "params": {
                "still": "s1",
                "grade": "timeline",
                "keyframes": "current_frame",
                "at": "25f"
            }
        }));
        let shifted = f.editor.project().timeline_grade().unwrap();
        let frames: Vec<i64> = shifted.nodes[0].windows[0]
            .moves
            .iter()
            .map(|m| m.frame)
            .collect();
        assert_eq!(frames, vec![15, 25]);
    }

    #[test]
    fn gallery_apply_freezes_and_shifts_keyed_node_effect() {
        use crate::model::EffectKind;

        let mut f = Fixture::new(&[(6.0, false)]);
        let c1 = f.append("m1", 0, 50);
        let c2 = f.append("m1", 0, 50);
        f.ok(json!({
            "method": "grade.effect.add",
            "params": { "clip": c1, "node": 1, "kind": "gaussian_blur" }
        }));
        f.ok(json!({
            "method": "grade.effect.key",
            "params": { "clip": c1, "node": 1, "at": "0f" }
        }));
        f.ok(json!({
            "method": "grade.effect.set",
            "params": { "clip": c1, "node": 1, "at": "0f", "strength": 0.2 }
        }));
        f.ok(json!({
            "method": "grade.effect.key",
            "params": { "clip": c1, "node": 1, "at": "10f" }
        }));
        f.ok(json!({
            "method": "grade.effect.set",
            "params": { "clip": c1, "node": 1, "at": "10f", "strength": 0.8 }
        }));
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));

        f.ok(json!({
            "method": "gallery.apply",
            "params": { "still": "s1", "clips": [c2], "keyframes": "none" }
        }));
        let frozen_fx = f
            .editor
            .project()
            .clip(&c2)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .grade
            .as_ref()
            .unwrap()
            .nodes[0]
            .effect
            .as_ref()
            .unwrap();
        assert!(frozen_fx.keys.is_empty());
        let EffectKind::GaussianBlur(b) = &frozen_fx.kind else {
            panic!("expected gaussian blur");
        };
        assert!((b.strength.unwrap() - 0.5).abs() < 1e-6);

        f.ok(json!({
            "method": "gallery.apply",
            "params": {
                "still": "s1",
                "clips": [c2],
                "keyframes": "current_frame",
                "at": "65f"
            }
        }));
        let shifted_fx = f
            .editor
            .project()
            .clip(&c2)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .grade
            .as_ref()
            .unwrap()
            .nodes[0]
            .effect
            .as_ref()
            .unwrap();
        let ch = shifted_fx
            .keys
            .iter()
            .find(|c| c.value == crate::model::EffectValue::Strength)
            .unwrap();
        let frames: Vec<i64> = ch.keys.iter().map(|k| k.frame).collect();
        assert_eq!(frames, vec![10, 20]);
    }

    #[test]
    fn gallery_export_and_import_round_trip_with_labels_and_undo() {
        let mut f = Fixture::new(&[(6.0, false)]);
        let c = f.append("m1", 0, 60);
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": [c], "node": 1, "contrast": 1.35 }
        }));
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
        f.ok(json!({
            "method": "gallery.label",
            "params": { "still": "s1", "label": "Warm Look" }
        }));
        f.ok(json!({
            "method": "project.set",
            "params": { "use_labels_on_still_export": true }
        }));
        let dir =
            std::env::temp_dir().join(format!("vidcut-gallery-export-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exp = f.ok(json!({
            "method": "gallery.export",
            "params": { "stills": "s1", "path": &dir, "format": "png" }
        }));
        let img = std::path::PathBuf::from(exp.result["exported"][0]["image"].as_str().unwrap());
        let drx = std::path::PathBuf::from(exp.result["exported"][0]["drx"].as_str().unwrap());
        assert_eq!(img, dir.join("Warm Look_1.1.1.png"));
        assert_eq!(drx, dir.join("Warm Look_1.1.1.drx"));
        let imp = f.ok(json!({
            "method": "gallery.import",
            "params": { "paths": [&img, &drx], "album": "p1" }
        }));
        let _ = std::fs::remove_dir_all(&dir);
        let imported_id = imp.result["stills"][0].as_str().unwrap().to_string();
        let list = f.ok(json!({ "method": "gallery.get" }));
        let got = list
            .result
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == imported_id)
            .unwrap();
        assert_eq!(got["number"], "1.Still");
        assert_eq!(got["label"], "Warm Look");
        assert_eq!(got["album"], "p1");
        f.ok(json!({ "method": "history.undo" }));
        let after_undo = f.ok(json!({ "method": "gallery.get" }));
        assert!(
            after_undo
                .result
                .as_array()
                .unwrap()
                .iter()
                .all(|v| v["id"] != imported_id)
        );
        f.ok(json!({ "method": "history.redo" }));
        let after_redo = f.ok(json!({ "method": "gallery.get" }));
        assert!(
            after_redo
                .result
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["id"] == imported_id)
        );
    }

    #[test]
    fn gallery_import_reads_standalone_drx_and_external_xml_label() {
        let mut f = Fixture::new(&[(6.0, false)]);
        let dir =
            std::env::temp_dir().join(format!("vidcut-gallery-xml-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let xml_path = dir.join("hero_grade.drx");
        std::fs::write(
            &xml_path,
            b"<SM_Still><Label>Daylight &amp; Cool</Label></SM_Still>",
        )
        .unwrap();
        let imp = f.ok(json!({
            "method": "gallery.import",
            "params": { "paths": [&xml_path] }
        }));
        let _ = std::fs::remove_dir_all(&dir);
        let id = imp.result["stills"][0].as_str().unwrap();
        let still = f.editor.project().still(id).unwrap();
        assert_eq!(still.label, "Daylight & Cool");
        assert!(still.imported);
        assert_eq!(
            super::number_in(&f.editor.project().stills, still),
            "1.Still"
        );
    }

    #[test]
    fn gallery_export_drx_creates_parent_dir_and_strips_shared_nodes() {
        let mut f = Fixture::new(&[(6.0, false)]);
        let c = f.append("m1", 0, 60);
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": [c], "node": 1, "contrast": 1.25 }
        }));
        f.ok(json!({
            "method": "grade.share",
            "params": { "clip": c, "node": 1 }
        }));
        f.ok(json!({ "method": "gallery.grab", "params": { "at": "5f" } }));
        let root =
            std::env::temp_dir().join(format!("vidcut-gallery-drx-nested-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let nested = root.join("sub").join("look.drx");
        let exp = f.ok(json!({
            "method": "gallery.export",
            "params": { "stills": "s1", "path": &nested, "format": "drx" }
        }));
        assert_eq!(exp.result["exported"][0]["image"], serde_json::Value::Null);
        let raw = std::fs::read(&nested).unwrap();
        let sc = crate::model::StillSidecar::parse(&raw).unwrap();
        assert!(
            sc.grade
                .as_ref()
                .unwrap()
                .every_node()
                .all(|d| d.shared.is_none())
        );
        let imp = f.ok(json!({
            "method": "gallery.import",
            "params": { "paths": [&nested] }
        }));
        let _ = std::fs::remove_dir_all(&root);
        let id = imp.result["stills"][0].as_str().unwrap();
        f.ok(json!({
            "method": "gallery.apply",
            "params": { "still": id, "clips": [c] }
        }));
        assert!(crate::validate::everywhere(f.editor.project()).is_empty());
    }

    #[test]
    fn gallery_import_rejects_malformed_drx_and_paths_mut_includes_gallery_requests() {
        let mut f = Fixture::new(&[(6.0, false)]);
        let dir =
            std::env::temp_dir().join(format!("vidcut-gallery-invalid-drx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bad_source = dir.join("bad_source.drx");
        std::fs::write(
            &bad_source,
            r#"{"schema":"vidcut.still.v1","frame":0,"layers":1,"source":{"first":10,"last":5,"at":20,"origin":0.0}}"#,
        )
        .unwrap();
        f.err(json!({
            "method": "gallery.import",
            "params": { "paths": [&bad_source], "album": "p1" }
        }));
        let bad_layers = dir.join("bad_layers.drx");
        std::fs::write(
            &bad_layers,
            r#"{"schema":"vidcut.still.v1","frame":0,"layers":0,"source":{"first":0,"last":0,"at":0,"origin":0.0}}"#,
        )
        .unwrap();
        f.err(json!({
            "method": "gallery.import",
            "params": { "paths": [&bad_layers] }
        }));
        let mut bad_tl = crate::model::Grade::usual(f.editor.project().frame_size());
        bad_tl.alpha = Some(crate::model::AlphaOutput { link: None });
        let bad_tl_path = dir.join("bad_tl.drx");
        let bad_sc = crate::model::StillSidecar {
            schema: crate::model::STILL_SIDECAR_SCHEMA.into(),
            label: String::new(),
            frame: 0,
            layers: 1,
            source: crate::model::StillSource::default(),
            grade: None,
            timeline_grade: Some(bad_tl),
            timeline_mode: true,
        };
        std::fs::write(&bad_tl_path, serde_json::to_vec(&bad_sc).unwrap()).unwrap();
        f.err(json!({
            "method": "gallery.import",
            "params": { "paths": [&bad_tl_path] }
        }));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(f.editor.project().stills.is_empty());
        assert!(f.env.powergrades.lock().unwrap().stills.is_empty());
        let mut exp_req: crate::Request = serde_json::from_value(json!({
            "method": "gallery.export",
            "params": { "path": "rel/out" }
        }))
        .unwrap();
        assert_eq!(exp_req.paths_mut().len(), 1);
        let mut imp_req: crate::Request = serde_json::from_value(json!({
            "method": "gallery.import",
            "params": { "paths": ["a.drx", "b.png"], "output_lut": "c.cube" }
        }))
        .unwrap();
        assert_eq!(imp_req.paths_mut().len(), 3);
    }
}
