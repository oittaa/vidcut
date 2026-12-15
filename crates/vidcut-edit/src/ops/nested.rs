use std::collections::{BTreeMap, HashMap};

use serde_json::json;

use vidcut_project::error::Result;
use vidcut_project::lookup;
use vidcut_project::lookup::nested::shown_subtitles_in;
use vidcut_project::model::{
    Clip, Compound, Cue, Generator, Project, SubtitleStyle, Timeline, TimelineSettings, TrackKind,
    Tracks,
};
use vidcut_project::nesting::{end_of, reached, synced};

pub fn id_of(p: &Project, query: &str) -> Result<String> {
    lookup::timelines::find(p, query)
}

fn sheet_tracks<'a>(p: &'a Project, t: &'a Timeline) -> &'a Tracks {
    match p.place_timeline() == Some(t.id.as_str()) {
        true => p.tracks(),
        false => &t.sheet.tracks,
    }
}

pub fn ends_kept(p: &mut Project) {
    let reach = reached(p);
    let was: HashMap<&str, i64> = (p.nested.iter())
        .map(|k| (k.id.as_str(), k.frames))
        .collect();
    let ends: Vec<Option<i64>> = (p.timelines.iter())
        .map(|t| {
            let end = end_of(sheet_tracks(p, t));
            let before = was.get(t.id.as_str()).copied().max(t.nested_end)?;
            (reach.contains_key(&t.id) && before > end).then_some(before)
        })
        .collect();
    if (p.timelines.iter().zip(&ends)).any(|(t, e)| t.nested_end != *e) {
        for (t, e) in p.timelines.iter_mut().zip(ends) {
            t.nested_end = e;
        }
    }
}

pub(crate) fn offline(p: &mut Project, ids: &[String]) {
    let names: HashMap<String, String> = (p.timelines.iter())
        .filter(|t| ids.contains(&t.id))
        .map(|t| (t.id.clone(), t.name.clone()))
        .collect();
    let gone = |c: &Clip| c.compound_refs().any(|id| names.contains_key(id));
    let held = |tracks: &Tracks| tracks.compounds_held().any(|id| names.contains_key(id));
    if !vidcut_project::edited::tracks(p).any(|(_, t)| held(t)) {
        return;
    }
    let lost = |tracks: &mut Tracks| {
        if !held(tracks) {
            return;
        }
        tracks.each_clip(gone, |c| {
            if let Some(takes) = c.takes.as_mut() {
                let mut cur = takes.current;
                let mut kept = Vec::with_capacity(takes.list.len());
                for (i, take) in std::mem::take(&mut takes.list).into_iter().enumerate() {
                    let drop = take
                        .source
                        .as_ref()
                        .and_then(|s| s.compound.as_deref())
                        .is_some_and(|id| names.contains_key(id));
                    if drop {
                        if i + 1 < takes.current {
                            cur -= 1;
                        }
                    } else {
                        kept.push(take);
                    }
                }
                takes.list = kept;
                takes.current = cur.clamp(1, takes.list.len().max(1));
            }
            let Some(name) = c.compound.as_ref().and_then(|id| names.get(id)) else {
                return;
            };
            let mut reference = vidcut_project::otio_json::no_media();
            reference["name"] = json!(name);
            c.name.get_or_insert_with(|| name.clone());
            c.compound = None;
            c.audio = None;
            c.takes = None;
            c.generator = Some(Generator::Carried {
                reference: reference.into(),
            });
        });
    };
    for t in p.timelines.iter_mut() {
        lost(&mut t.sheet.tracks);
    }
    for k in p.compounds.iter_mut() {
        lost(&mut k.sheet.tracks);
    }
    lost(&mut p.draft.tracks);
}

fn free_name(p: &Project, name: &str) -> String {
    let used = |n: &str| p.timelines.iter().any(|t| t.name == n);
    if !used(name) {
        return name.to_string();
    }
    (2..)
        .map(|k| format!("{name} {k}"))
        .find(|n| !used(n))
        .expect("a free name")
}

pub fn adopted(p: &mut Project, bin: &str) -> BTreeMap<String, String> {
    let found: Vec<Compound> = (p.compounds.iter())
        .filter(|k| !k.sheet.tracks.is_empty())
        .filter(|k| !p.compound_path.iter().any(|oc| oc.compound == k.id))
        .filter(|k| {
            (k.kept_otio.as_deref()).is_some_and(vidcut_project::otio_json::is_timeline_stack)
        })
        .cloned()
        .collect();
    let mut ids: BTreeMap<String, String> = BTreeMap::new();
    if found.is_empty() {
        return ids;
    }
    for k in found {
        let mut t = p.new_timeline(free_name(p, &k.name), bin.to_string());
        let usual = TimelineSettings::of(&p.settings);
        let own = TimelineSettings {
            fps: k.sheet.fps,
            drop_frame: k.sheet.drop_frame,
            ..usual
        };
        t.set_own((own != usual).then_some(own), &p.settings);
        if k.sheet.tracks.iter().any(|x| x.kind == TrackKind::Video) {
            t.sheet.tracks = k.sheet.tracks;
        } else {
            t.sheet.tracks.append(k.sheet.tracks);
        }
        (t.sheet.start_tc, t.sheet.marks, t.sheet.markers) =
            (k.sheet.start_tc, k.sheet.marks, k.sheet.markers);
        ids.insert(k.id, t.id.clone());
        p.recent.push(t.id.clone());
        p.timelines.push(t);
    }
    p.compounds.retain(|k| !ids.contains_key(&k.id));
    let renamed = |tracks: &mut Tracks| {
        for track in 0..tracks.len() {
            let mut track = tracks.track_mut(track);
            for layer in 0..=track.layers.len() {
                track.row(layer).each(
                    |c| c.compound_refs().any(|id| ids.contains_key(id)),
                    |c| {
                        for id in c.compound_refs_mut() {
                            if let Some(new) = ids.get(id.as_str()) {
                                id.clone_from(new);
                            }
                        }
                    },
                );
            }
        }
    };
    for t in p.timelines.iter_mut() {
        renamed(&mut t.sheet.tracks);
    }
    for k in p.compounds.iter_mut() {
        renamed(&mut k.sheet.tracks);
    }
    renamed(&mut p.draft.tracks);
    synced(p);
    ids
}

pub fn shown_subtitles_of(p: &Project, id: &str) -> Option<(SubtitleStyle, Vec<Cue>)> {
    let tl = p.whole_timeline(id)?;
    shown_subtitles_in(p, &tl.sheet.tracks, &tl.subtitles, tl.sheet.fps)
}
