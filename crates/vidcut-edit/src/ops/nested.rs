use std::collections::{BTreeMap, HashMap};

use serde_json::json;

use std::collections::HashSet;
use vidcut_base::error::Result;
use vidcut_project::lookup;
use vidcut_project::lookup::nested::shown_subtitles_in;
use vidcut_project::model::{
    Clip, ClipSource, Compound, Cue, Generator, Project, SubtitleStyle, Timed, TimelineId,
    TimelineRef, TimelineSettings, TrackKind, Tracks,
};
use vidcut_project::nesting::{end_of, is_nested};
use vidcut_project::time::{Rational, rescale};

pub fn id_of(p: &Project, query: &TimelineRef) -> Result<TimelineId> {
    lookup::timelines::find(p, query)
}

pub fn ends_kept(p: &mut Project, was: &HashMap<TimelineId, (i64, Rational)>) {
    let referenced: HashSet<TimelineId> = p
        .sets()
        .flat_map(|(tracks, _)| tracks.compounds_held())
        .filter(|id| is_nested(p, *id))
        .collect();
    let ends: Vec<Option<i64>> = (p.timelines.iter())
        .map(|t| {
            let end = end_of(&t.sheet.tracks);
            let before = (was.get(&t.id))
                .map(|&(n, fps)| rescale(n, fps, t.sheet.fps))
                .max(t.nested_end)?;
            (referenced.contains(&t.id) && before > end).then_some(before)
        })
        .collect();
    if (p.timelines.iter().zip(&ends)).any(|(t, e)| t.nested_end != *e) {
        for (t, e) in p.timelines.iter_mut().zip(ends) {
            t.nested_end = e;
        }
    }
}

pub(crate) fn offline(p: &mut Project, ids: &[TimelineId]) {
    let names: HashMap<TimelineId, String> = (p.timelines.iter())
        .filter(|t| ids.contains(&t.id))
        .map(|t| (t.id, t.name.clone()))
        .collect();
    let gone = |c: Timed<&Clip>| c.compound_refs().any(|id| names.contains_key(&id));
    let held = |tracks: &Tracks| tracks.compounds_held().any(|id| names.contains_key(&id));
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
                        .and_then(|s| s.compound)
                        .is_some_and(|id| names.contains_key(&id));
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
            let Some(name) = c.compound().and_then(|id| names.get(&id)) else {
                return;
            };
            let mut reference = vidcut_project::otio_json::no_media();
            reference["name"] = json!(name);
            c.name.get_or_insert_with(|| name.clone());
            c.audio = None;
            c.takes = None;
            c.source = ClipSource::Generator(Generator::Carried {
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

pub fn adopted(p: &mut Project, bin: &str) -> BTreeMap<TimelineId, TimelineId> {
    let found: Vec<Compound> = (p.compounds.iter())
        .filter(|k| !k.sheet.tracks.is_empty())
        .filter(|k| !p.compound_path.iter().any(|oc| oc.compound == k.id))
        .filter(|k| {
            (k.kept_otio.as_deref()).is_some_and(vidcut_project::otio_json::is_timeline_stack)
        })
        .cloned()
        .collect();
    let mut ids: BTreeMap<TimelineId, TimelineId> = BTreeMap::new();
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
        ids.insert(k.id, t.id);
        p.recent.push(t.id);
        p.timelines.push(t);
    }
    p.compounds.retain(|k| !ids.contains_key(&k.id));
    let renamed = |tracks: &mut Tracks| {
        for track in 0..tracks.len() {
            let mut track = tracks.track_mut(track);
            for layer in 0..=track.layers.len() {
                track.row(layer).each(
                    |c| c.compound_refs().any(|id| ids.contains_key(&id)),
                    |c| {
                        for id in c.compound_refs_mut() {
                            if let Some(&new) = ids.get(id) {
                                *id = new;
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
    ids
}

pub fn shown_subtitles_of(p: &Project, id: TimelineId) -> Option<(SubtitleStyle, Vec<Cue>)> {
    let tl = p.whole_timeline(id)?;
    shown_subtitles_in(p, &tl.sheet.tracks, &tl.subtitles, tl.sheet.fps)
}
