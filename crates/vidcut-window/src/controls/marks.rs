use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use vidcut_commands::steps::Span;
use vidcut_project::model::{AnyTrackId, ClipId};

use crate::controls::reach::Reach;

pub(crate) struct Marks {
    pub(crate) lit: Arc<Lit>,
    pub(crate) strength: f32,
    pub(crate) focus: bool,
}

struct Spans {
    list: Vec<(i64, i64)>,
    reach: Reach,
}

impl Spans {
    fn of(mut list: Vec<(i64, i64)>) -> Self {
        list.sort_unstable();
        let reach = Reach::of(list.iter().map(|s| Some(s.1)));
        Self { list, reach }
    }

    fn within(&self, a: i64, b: i64) -> impl Iterator<Item = (i64, i64)> {
        let from = self.reach.first_past(a - 1);
        let near = self.list[from..].iter().take_while(move |s| s.0 <= b);
        near.filter(move |s| s.1 >= a).copied()
    }
}

pub(crate) struct Lit {
    pub(crate) clips: HashSet<ClipId>,
    pub(crate) range: Option<(i64, i64)>,
    everywhere: Spans,
    tracks: HashMap<AnyTrackId, Spans>,
}

impl Lit {
    pub(crate) fn of(clips: &[ClipId], spans: &[Span]) -> Self {
        let mut everywhere = Vec::new();
        let mut tracks: HashMap<AnyTrackId, Vec<(i64, i64)>> = HashMap::new();
        for s in spans {
            let list = match s.track {
                Some(track) => tracks.entry(track).or_default(),
                None => &mut everywhere,
            };
            list.push((s.from, s.to));
        }
        let from = spans.iter().map(|s| s.from).min();
        Self {
            clips: clips.iter().copied().collect(),
            range: from.zip(spans.iter().map(|s| s.to).max()),
            everywhere: Spans::of(everywhere),
            tracks: (tracks.into_iter())
                .map(|(t, list)| (t, Spans::of(list)))
                .collect(),
        }
    }

    pub(crate) fn everywhere(&self, a: i64, b: i64) -> impl Iterator<Item = (i64, i64)> {
        self.everywhere.within(a, b)
    }

    pub(crate) fn on(&self, track: AnyTrackId, a: i64, b: i64) -> impl Iterator<Item = (i64, i64)> {
        let spans = self.tracks.get(&track).into_iter();
        spans.flat_map(move |s| s.within(a, b))
    }
}
