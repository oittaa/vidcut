use crate::model::{Clip, Edited, Project, Tracks};
use crate::time::Rational;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Open,
    Timeline(usize),
    Compound(usize),
}

#[derive(Debug, Clone, Copy)]
pub struct EditedClip<'a> {
    pub held: Held,
    pub was: Option<&'a Clip>,
    pub now: &'a Clip,
}

#[derive(Clone, Copy, PartialEq)]
enum Of<'a> {
    Timeline(&'a str),
    Compound(&'a str),
}

fn all(p: &Project) -> impl Iterator<Item = (Held, Option<Of<'_>>, &Tracks)> {
    let (open_t, open_k) = (p.checked_out_timeline(), p.checked_out_compound());
    let open = open_k.map(Of::Compound).or(open_t.map(Of::Timeline));
    let timelines = p.timelines.iter().enumerate();
    let timelines = timelines.filter(move |(_, t)| Some(t.id.as_str()) != open_t);
    let compounds = p.compounds.iter().enumerate();
    let compounds = compounds.filter(move |(_, k)| Some(k.id.as_str()) != open_k);
    std::iter::once((Held::Open, open, &p.tracks))
        .chain(timelines.map(|(i, t)| (Held::Timeline(i), Some(Of::Timeline(&t.id)), &t.tracks)))
        .chain(compounds.map(|(i, k)| (Held::Compound(i), Some(Of::Compound(&k.id)), &k.tracks)))
}

pub fn tracks(p: &Project) -> impl Iterator<Item = (Held, &Tracks)> {
    all(p).map(|(held, _, tracks)| (held, tracks))
}

pub fn rate(p: &Project, held: Held) -> Rational {
    match held {
        Held::Open => p.fps(),
        Held::Timeline(i) => p.timelines[i].own.map_or(p.settings.fps, |o| o.fps),
        Held::Compound(i) => p.compounds[i].fps,
    }
}

pub fn tracks_mut(p: &mut Project, held: Held) -> &mut Tracks {
    match held {
        Held::Open => &mut p.tracks,
        Held::Timeline(i) => &mut p.timelines[i].tracks,
        Held::Compound(i) => &mut p.compounds[i].tracks,
    }
}

pub fn clip<'a>(p: &'a Project, id: &str) -> Option<&'a Clip> {
    tracks(p).find_map(|(_, t)| t.low_clip(id))
}

pub fn clips<'a>(before: &'a Project, after: &'a Project) -> Vec<EditedClip<'a>> {
    let old: Vec<(Option<Of<'_>>, &Tracks)> = all(before).map(|(_, of, t)| (of, t)).collect();
    let mut out = Vec::new();
    for (held, of, tracks) in all(after) {
        let was = old.iter().find(|(o, _)| *o == of).map(|(_, t)| *t);
        if was.is_some_and(|was| was.same(tracks)) {
            continue;
        }
        let low = |e: Edited<'a>| {
            let now = e.now.filter(|x| x.layer == 0)?.clip;
            let was = e.was.filter(|x| x.layer == 0).map(|x| x.clip);
            let was = was.or_else(|| clip(before, &now.id));
            Some(EditedClip { held, was, now })
        };
        match was {
            Some(was) => out.extend(tracks.edited(was).into_iter().filter_map(low)),
            None => {
                let clips = tracks.iter().flat_map(|t| t.clips);
                out.extend(clips.map(|now| EditedClip {
                    held,
                    was: clip(before, &now.id),
                    now,
                }));
            }
        }
    }
    out
}
