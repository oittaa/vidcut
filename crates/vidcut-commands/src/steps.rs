use std::collections::{BTreeMap, HashMap, HashSet};
use vidcut_project::model::SheetId;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Client, ClientKind};
use vidcut_project::model::{
    AnyTrackId, Canvas, Clip, ClipId, CompoundTarget, Contents, Cue, CueId, MarkerId, Marks,
    Project, Spot, SubtitleTrack, SubtitleTrackId, Timed, TimelineId, Track, TrackId, TrackView,
    Tracks, Transition, TransitionId, Transitions,
};
use vidcut_project::shared::{Shared, SharedVec};
use vidcut_project::time::Rational;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<AnyTrackId>,
    pub from: i64,
    pub to: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Client>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<ClipId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<Span>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<Call>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playhead: Option<[i64; 2]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Call(pub crate::Request);

impl Call {
    pub fn to_json_parts(&self) -> (String, Value) {
        let Ok(Value::Object(mut m)) = serde_json::to_value(&self.0) else {
            return (self.0.method(), Value::Null);
        };
        let method = m
            .remove("method")
            .and_then(|v| match v {
                Value::String(s) => Some(s),
                _ => None,
            })
            .unwrap_or_else(|| self.0.method());
        let params = m.remove("params").unwrap_or(Value::Null);
        (method, params)
    }
}

impl Step {
    pub fn labeled(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }
}

pub trait Node: Clone {
    fn id(&self) -> Option<u64>;
    fn placed(&self) -> Option<u64>;
}

impl Node for Step {
    fn id(&self) -> Option<u64> {
        self.id
    }

    fn placed(&self) -> Option<u64> {
        self.restored.or(self.time)
    }
}

impl<T: Node> Node for Shared<T> {
    fn id(&self) -> Option<u64> {
        (**self).id()
    }

    fn placed(&self) -> Option<u64> {
        (**self).placed()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub step: u64,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Branch<T> {
    pub after: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced: Option<u64>,
    pub steps: Vec<T>,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<Branch<T>>,
}

impl<T: Node> Branch<T> {
    pub fn id(&self) -> Option<u64> {
        self.steps.first().and_then(Node::id)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tree<T> {
    pub line: Vec<T>,
    pub done: usize,
    pub branches: Vec<Branch<T>>,
    pub marks: Vec<Mark>,
    restoring: Option<(usize, usize, Vec<Branch<T>>)>,
}

impl<T> Default for Tree<T> {
    fn default() -> Self {
        Self {
            line: Vec::new(),
            done: 0,
            branches: Vec::new(),
            marks: Vec::new(),
            restoring: None,
        }
    }
}

pub type Steps = Tree<Shared<Step>>;

impl<T: Node> Tree<T> {
    pub fn undo(&self) -> Option<&T> {
        self.done.checked_sub(1).and_then(|i| self.line.get(i))
    }

    pub fn redo(&self) -> Option<&T> {
        self.line.get(self.done)
    }

    pub fn place(&mut self, step: T) {
        self.place_at(self.done + 1, step);
    }

    pub fn place_at(&mut self, at: usize, step: T) {
        let pos = at.saturating_sub(1).min(self.line.len());
        if let Some(id) = step.id()
            && let Some(i) = self
                .branches
                .iter()
                .position(|b| b.after == pos && b.id() == Some(id))
        {
            let b = self.branches.remove(i);
            self.restoring = Some((b.steps.len(), pos, b.branches));
        }
        if self.line.len() > pos {
            let tail = self.line.split_off(pos);
            let (inner, outer): (Vec<_>, Vec<_>) = std::mem::take(&mut self.branches)
                .into_iter()
                .partition(|b| b.after > pos);
            self.branches = outer;
            self.branches.push(Branch {
                after: pos,
                replaced: step.placed(),
                steps: tail,
                branches: inner
                    .into_iter()
                    .map(|mut b| {
                        b.after -= pos;
                        b
                    })
                    .collect(),
            });
        }
        self.line.push(step);
        self.done = self.line.len();
        if let Some((left, _, _)) = &mut self.restoring {
            *left = left.saturating_sub(1);
            if *left == 0
                && let Some((_, start, nested)) = self.restoring.take()
            {
                self.branches.extend(nested.into_iter().map(|mut b| {
                    b.after += start;
                    b
                }));
            }
        }
    }

    pub fn back(&mut self, n: usize) {
        self.done -= n.min(self.done);
    }

    pub fn forward(&mut self, n: usize) {
        self.done = (self.done + n).min(self.line.len());
    }

    pub fn mark(&mut self, mark: Mark) {
        self.marks.retain(|m| m.step != mark.step);
        self.marks.push(mark);
    }

    pub fn unmark(&mut self, step: u64) {
        self.marks.retain(|m| m.step != step);
    }

    pub fn chain(&self, id: u64) -> Option<Vec<&Branch<T>>> {
        chain(&self.branches, id)
    }
}

pub fn chain<T: Node>(branches: &[Branch<T>], id: u64) -> Option<Vec<&Branch<T>>> {
    for b in branches {
        if b.id() == Some(id) {
            return Some(vec![b]);
        }
        if let Some(mut inner) = chain(&b.branches, id) {
            inner.insert(0, b);
            return Some(inner);
        }
    }
    None
}

impl Steps {
    pub fn named(&self, id: u64) -> Option<&str> {
        self.marks
            .iter()
            .find(|m| m.step == id)
            .map(|m| m.name.as_str())
    }

    pub fn position(&self, id: u64) -> Option<usize> {
        if id == 0 {
            return Some(0);
        }
        self.line
            .iter()
            .position(|s| s.id == Some(id))
            .map(|i| i + 1)
    }
}

pub const KINDS: [&str; 13] = [
    "Edits in",
    "Splits",
    "Trims",
    "Deletes",
    "Moves",
    "Dissolves",
    "Markers and marks",
    "Media and bins",
    "Tracks and clips",
    "Settings",
    "Batches",
    "Outside changes",
    "Other",
];

pub fn category(kind: &str) -> &'static str {
    match kind {
        "edit.append"
        | "edit.insert"
        | "edit.overwrite"
        | "edit.smart_insert"
        | "edit.ripple_overwrite"
        | "edit.fit_to_fill"
        | "edit.replace_clip"
        | "edit.place_on_top"
        | "edit.close_up"
        | "edit.source_overwrite"
        | "edit.paste"
        | "edit.replace" => "Edits in",
        "edit.split" | "edit.join" | "edit.detect_scene_cuts" | "edit.flatten_layers" => "Splits",
        "edit.trim"
        | "edit.roll"
        | "edit.slip"
        | "edit.slide"
        | "edit.ripple_gap"
        | "edit.audio_roll"
        | "edit.trim_to_playhead"
        | "edit.roll_to_playhead"
        | "edit.change_duration"
        | "edit.change_speed"
        | "edit.rate_stretch" => "Trims",
        k if k.starts_with("speed.") => "Trims",
        "edit.delete"
        | "edit.delete_range"
        | "edit.delete_ranges"
        | "edit.close_gap"
        | "edit.delete_gaps"
        | "edit.ripple_delete_silence"
        | "edit.cut"
        | "edit.ripple_delete_words" => "Deletes",
        "edit.move" | "edit.nudge" | "edit.resync" | "edit.raise" => "Moves",
        "edit.dissolve" | "edit.remove_transition" | "edit.transition" => "Dissolves",
        k if k.starts_with("markers.") || k.starts_with("marks.") || k.contains(".marks.") => {
            "Markers and marks"
        }
        k if k.starts_with("media.")
            || k.starts_with("bins.")
            || k.starts_with("multicam.")
            || k.starts_with("proxy.")
            || k == "timeline.import" =>
        {
            "Media and bins"
        }
        k if k.starts_with("track.")
            || k.starts_with("clip.")
            || k == "edit.compound"
            || k == "edit.compound_range"
            || k == "edit.decompose"
            || k == "compound.open"
            || k == "compound.close" =>
        {
            "Tracks and clips"
        }
        "project.set" => "Settings",
        "apply" => "Batches",
        "file" => "Outside changes",
        _ => "Other",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub from: usize,
    pub to: usize,
    pub by: Client,
}

pub fn groups(line: &[Shared<Step>]) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    let mut opened = None;
    for (i, s) in line.iter().enumerate() {
        let session = s.opened.is_some() && s.opened != opened;
        if s.opened.is_some() {
            opened = s.opened;
        }
        let Some(by) = s.by.as_ref().filter(|c| c.kind != ClientKind::Gui) else {
            continue;
        };
        match out.last_mut() {
            Some(g) if g.to == i && g.by == *by && !session => g.to = i + 1,
            _ => out.push(Group {
                from: i,
                to: i + 1,
                by: by.clone(),
            }),
        }
    }
    out.retain(|g| g.to - g.from > 1);
    out
}

pub fn places(before: &Project, sheet_id: &SheetId, after: &Project) -> (Vec<ClipId>, Vec<Span>) {
    if before.sheet_key() != after.sheet_key() || before.open_sheet() != *sheet_id {
        return (Vec::new(), Vec::new());
    }
    let mut clips = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut shifted = Vec::new();
    let tracks: Vec<TrackId> = after
        .tracks(sheet_id)
        .iter()
        .chain(before.tracks(sheet_id))
        .map(|t| t.id)
        .collect();
    let mut seen = HashSet::new();
    let edited = after.tracks(sheet_id).edited(before.tracks(sheet_id));
    for id in tracks {
        if !seen.insert(id) {
            continue;
        }
        let (ta, tb) = (
            before.tracks(sheet_id).by_id(id),
            after.tracks(sheet_id).by_id(id),
        );
        let on = |from: i64, to: i64| Span {
            track: Some(AnyTrackId::Track(id)),
            from,
            to,
        };
        let mut here: Vec<_> = (edited.iter())
            .map(|e| {
                (
                    e.was.and_then(|x| clip_on(x, id)),
                    e.now.and_then(|x| clip_on(x, id)),
                )
            })
            .filter(|(was, now)| was.is_some() || now.is_some())
            .collect();
        here.sort_by_key(|(was, now)| match (was, now) {
            (Some(c), _) => (0, c.start),
            (None, n) => (1, n.map_or(0, |n| n.start)),
        });
        for (was, now) in here {
            match (was, now) {
                (Some(c), None) => spans.push(on(c.start, c.end())),
                (Some(c), Some(n)) if c.clip == n.clip => {
                    shifted.push((n.id, on(c.start, c.end())));
                    shifted.push((n.id, on(n.start, n.end())));
                }
                (Some(c), Some(n)) => {
                    clips.push(n.id);
                    spans.push(on(c.start.min(n.start), c.end().max(n.end())));
                }
                (None, Some(n)) => {
                    clips.push(n.id);
                    spans.push(on(n.start, n.end()));
                }
                (None, None) => {}
            }
        }
        let (xa, xb) = (transitions_on(ta), transitions_on(tb));
        if xa == xb {
            continue;
        }
        let around = |t: Option<TrackView<'_>>, x: &Transition| {
            cut(t?, x).map(|at| on(at - x.before, at + x.after))
        };
        let old: HashMap<TransitionId, &Transition> = xa.iter().map(|x| (x.id, x)).collect();
        for x in xb {
            if old.get(&x.id) != Some(&x) {
                spans.extend(around(tb, x));
                if let Some(o) = old.get(&x.id) {
                    spans.extend(around(ta, o));
                }
            }
        }
        let left: HashSet<TransitionId> = xb.iter().map(|x| x.id).collect();
        for x in xa.iter().filter(|x| !left.contains(&x.id)) {
            spans.extend(around(ta, x));
        }
    }
    if spans.is_empty() && clips.is_empty() {
        let mut named = HashSet::new();
        for (id, span) in shifted {
            if named.insert(id) {
                clips.push(id);
            }
            spans.push(span);
        }
    }
    if before.markers(sheet_id) != after.markers(sheet_id) {
        let marked = |p: &Project| -> BTreeMap<MarkerId, (i64, i64)> {
            p.markers(sheet_id)
                .iter()
                .map(|k| (k.id, (k.at, k.at + k.duration.max(1))))
                .collect()
        };
        let (ka, kb) = (marked(before), marked(after));
        for (id, span) in ka.iter().chain(&kb) {
            let a = ka.get(id);
            let b = kb.get(id);
            if a != b {
                spans.push(Span {
                    track: None,
                    from: span.0,
                    to: span.1,
                });
            }
        }
    }
    if before.subtitles(sheet_id) != after.subtitles(sheet_id) {
        let (qa, qb) = (
            cues(before.contents(sheet_id)),
            cues(after.contents(sheet_id)),
        );
        let mut hits: Vec<(SubtitleTrackId, &Cue)> = Vec::new();
        for (id, &(track, c)) in &qa {
            match qb.get(id) {
                Some(&now) if now == (track, c) => {}
                Some(&(t, n)) => {
                    hits.push((track, c));
                    hits.push((t, n));
                }
                None => hits.push((track, c)),
            }
        }
        for (id, &(track, c)) in &qb {
            if !qa.contains_key(id) {
                hits.push((track, c));
            }
        }
        let mut touched: BTreeMap<SubtitleTrackId, (i64, i64)> = BTreeMap::new();
        for (track, c) in hits {
            let e = touched.entry(track).or_insert((c.start, c.end()));
            *e = (e.0.min(c.start), e.1.max(c.end()));
        }
        spans.extend(touched.into_iter().map(|(track, (from, to))| Span {
            track: Some(AnyTrackId::Subtitle(track)),
            from,
            to,
        }));
    }
    (clips, merged(spans))
}

fn cues<'a>(p: Contents<'a>) -> HashMap<CueId, (SubtitleTrackId, &'a Cue)> {
    (p.subtitles.iter())
        .flat_map(|t| t.cues.iter().map(move |c| (c.id, (t.id, c))))
        .collect()
}

pub fn union(steps: &[Shared<Step>]) -> (Vec<ClipId>, Vec<Span>) {
    let mut named = HashSet::new();
    let all = steps.iter().flat_map(|s| &s.clips);
    let clips = all.filter(|c| named.insert(**c)).copied().collect();
    let spans = merged(steps.iter().flat_map(|s| s.spans.clone()).collect());
    (clips, spans)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Since {
    pub clips: Counts,
    pub subtitles: Counts,
    pub dissolves: Counts,
    pub fades: Counts,
    pub markers: Counts,
    pub media: Counts,
    pub tracks: Counts,
    pub bins: Counts,
    pub timelines: Counts,
    pub marks: bool,
    pub settings: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SinceStep {
    pub since: Since,
    pub redo: bool,
    pub version: Option<u64>,
}

pub fn since_step(then: &Project, now: &Project, step: usize, done: usize) -> SinceStep {
    let redo = step > done;
    SinceStep {
        since: match redo {
            true => since(now, then),
            false => since(then, now),
        },
        redo,
        version: None,
    }
}

pub fn since_version(then: &Project, now: &Project, id: u64) -> SinceStep {
    SinceStep {
        since: since(now, then),
        redo: false,
        version: Some(id),
    }
}

impl SinceStep {
    pub fn text(&self) -> String {
        let lead = match (self.version, self.redo) {
            (Some(_), _) => "Restoring to here",
            (None, true) => "Redoing to here",
            (None, false) => "Since this step",
        };
        format!("{lead}: {}", self.since.text())
    }

    pub fn json(&self, step: usize) -> Value {
        let mut v = self.since.json(step);
        v["redo"] = json!(self.redo);
        if let Some(id) = self.version {
            v["branch"] = json!(id);
        }
        v
    }
}

pub fn every_step(steps: &Steps) -> Vec<&Step> {
    fn walk<'a>(branches: &'a [Branch<Shared<Step>>], out: &mut Vec<&'a Step>) {
        for b in branches {
            out.extend(b.steps.iter().map(|s| &**s));
            walk(&b.branches, out);
        }
    }
    let mut out: Vec<&Step> = steps.line.iter().map(|s| &**s).collect();
    walk(&steps.branches, &mut out);
    out
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Counts {
    pub added: usize,
    pub deleted: usize,
    pub moved: usize,
    pub trimmed: usize,
    pub changed: usize,
}

impl Counts {
    fn words(&self, one: &str, many: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (n, verb) in [
            (self.added, "added"),
            (self.deleted, "deleted"),
            (self.moved, "moved"),
            (self.trimmed, "trimmed"),
            (self.changed, "changed"),
        ] {
            if n == 0 {
                continue;
            }
            out.push(match out.is_empty() {
                true => format!("{n} {} {verb}", if n == 1 { one } else { many }),
                false => format!("{n} {verb}"),
            });
        }
        out
    }

    fn plus(self, o: Counts) -> Counts {
        Counts {
            added: self.added + o.added,
            deleted: self.deleted + o.deleted,
            moved: self.moved + o.moved,
            trimmed: self.trimmed + o.trimmed,
            changed: self.changed + o.changed,
        }
    }

    fn of<'a, K: Eq + std::hash::Hash, T: PartialEq + 'a>(
        before: impl IntoIterator<Item = (K, &'a T)>,
        after: impl IntoIterator<Item = (K, &'a T)>,
    ) -> Self {
        let a: HashMap<K, &T> = before.into_iter().collect();
        let b: HashMap<K, &T> = after.into_iter().collect();
        Self {
            added: b.keys().filter(|k| !a.contains_key(*k)).count(),
            deleted: a.keys().filter(|k| !b.contains_key(*k)).count(),
            changed: a
                .iter()
                .filter(|(k, x)| b.get(*k).is_some_and(|y| y != *x))
                .count(),
            ..Self::default()
        }
    }
}

impl Since {
    pub(crate) fn text(&self) -> String {
        let mut parts = Vec::new();
        parts.extend(self.clips.words("clip", "clips"));
        parts.extend(self.subtitles.words("subtitle", "subtitles"));
        parts.extend(self.dissolves.words("dissolve", "dissolves"));
        parts.extend(self.fades.words("cross fade", "cross fades"));
        parts.extend(self.markers.words("marker", "markers"));
        parts.extend(self.media.words("media file", "media files"));
        parts.extend(self.tracks.words("track", "tracks"));
        parts.extend(self.bins.words("bin", "bins"));
        parts.extend(self.timelines.words("timeline", "timelines"));
        if self.marks {
            parts.push("In and Out marks changed".into());
        }
        if self.settings {
            parts.push("settings changed".into());
        }

        if parts.is_empty() {
            "nothing".into()
        } else {
            parts.join(", ")
        }
    }

    pub(crate) fn json(&self, step: usize) -> Value {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        v["step"] = json!(step);
        v["text"] = json!(self.text());
        v
    }
}

pub fn since(before: &Project, after: &Project) -> Since {
    let (a, b) = (sheets_of(before), sheets_of(after));
    let (empty, no_tracks) = (Marks::default(), Tracks::default());
    let none = Contents {
        tracks: &no_tracks,
        marks: &empty,
        markers: &[],
        subtitles: &[],
    };
    let ids: HashSet<SheetAt> = a.iter().chain(&b).map(|(id, _)| *id).collect();
    let mut out = ids.into_iter().fold(Since::default(), |acc, id| {
        acc.plus(sheet_since(
            sheet_in(&a, id).unwrap_or(none),
            sheet_in(&b, id).unwrap_or(none),
        ))
    });
    out.media = Counts::of(
        before.media.iter().map(|m| (m.id, m)),
        after.media.iter().map(|m| (m.id, m)),
    )
    .plus(Counts::of(
        before.groups.iter().map(|g| (g.id, g)),
        after.groups.iter().map(|g| (g.id, g)),
    ));
    out.bins = Counts::of(
        before.bins.iter().map(|b| (b.as_str(), b)),
        after.bins.iter().map(|b| (b.as_str(), b)),
    );
    let (ha, hb) = (heads(before), heads(after));
    out.timelines = Counts::of(
        ha.iter().map(|(id, h)| (*id, h)),
        hb.iter().map(|(id, h)| (*id, h)),
    );
    out.marks |= before.tape_marks != after.tape_marks;
    out.settings = before.settings != after.settings;
    out
}

type Head = (
    String,
    String,
    (Rational, bool, i64),
    Option<Canvas>,
    Option<vidcut_project::model::Grade>,
    Option<vidcut_project::model::OfflineRef>,
);

fn heads(p: &Project) -> Vec<(TimelineId, Head)> {
    (p.timelines.iter())
        .map(|t| {
            (
                t.id,
                (
                    t.name.clone(),
                    t.bin.clone(),
                    (t.sheet.fps, t.sheet.drop_frame, t.sheet.start_tc),
                    t.own,
                    t.grade.clone(),
                    t.offline_ref.clone(),
                ),
            )
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum SheetAt {
    Draft,
    Timeline(TimelineId),
    Open(CompoundTarget),
}

fn sheet_in<'a>(list: &[(SheetAt, Contents<'a>)], id: SheetAt) -> Option<Contents<'a>> {
    list.iter().find(|(t, _)| *t == id).map(|(_, s)| *s)
}

fn sheets_of(p: &Project) -> Vec<(SheetAt, Contents<'_>)> {
    let mut out: Vec<(SheetAt, Contents<'_>)> = match p.timelines.is_empty() {
        true if p.compound_path.is_empty() => vec![(SheetAt::Draft, p.contents(&SheetId::Draft))],
        true => Vec::new(),
        false => p
            .timeline_contents()
            .map(|(t, s)| (SheetAt::Timeline(t.id), s))
            .collect(),
    };
    let depth = p.compound_path.len();
    for (i, oc) in p.compound_path.iter().enumerate() {
        let sheet = if i + 1 == depth {
            p.contents(&SheetId::Compound(oc.compound))
        } else if let Some(k) = p.played(oc.compound) {
            k.contents()
        } else {
            continue;
        };
        out.push((SheetAt::Open(oc.target), sheet));
    }
    out
}

fn sheet_since(before: Contents<'_>, after: Contents<'_>) -> Since {
    let mut c = Counts::default();
    for e in after.tracks.edited(before.tracks) {
        match (e.was.map(|x| x.clip), e.now.map(|x| x.clip)) {
            (None, None) => {}
            (None, Some(_)) => c.added += 1,
            (Some(_), None) => c.deleted += 1,
            (Some(x), Some(y)) if x.clip == y.clip => c.moved += 1,
            (Some(x), Some(y)) if (x.duration, x.source_in) != (y.duration, y.source_in) => {
                c.trimmed += 1;
            }
            (Some(_), Some(_)) => c.changed += 1,
        }
    }
    let (qa, qb) = (cues(before), cues(after));
    let mut q = Counts {
        added: qb.keys().filter(|k| !qa.contains_key(*k)).count(),
        deleted: qa.keys().filter(|k| !qb.contains_key(*k)).count(),
        ..Counts::default()
    };
    for (id, (ta, x)) in &qa {
        let Some((tb, y)) = qb.get(id) else { continue };
        if ta == tb && x == y {
            continue;
        }
        if x.text != y.text || x.place != y.place {
            q.changed += 1;
        } else if x.duration != y.duration {
            q.trimmed += 1;
        } else {
            q.moved += 1;
        }
    }
    Since {
        clips: c,
        subtitles: q,
        dissolves: Counts::of(transitions(before, false), transitions(after, false)),
        fades: Counts::of(transitions(before, true), transitions(after, true)),
        markers: Counts::of(
            before.markers.iter().map(|k| (k.id, k)).chain(
                before
                    .tracks
                    .iter()
                    .flat_map(|t| t.every_clip())
                    .flat_map(|c| c.clip.markers.iter())
                    .map(|k| (k.id, k)),
            ),
            after.markers.iter().map(|k| (k.id, k)).chain(
                after
                    .tracks
                    .iter()
                    .flat_map(|t| t.every_clip())
                    .flat_map(|c| c.clip.markers.iter())
                    .map(|k| (k.id, k)),
            ),
        ),
        tracks: Counts::of(
            bare(before).iter().map(|t| (t.id, t)),
            bare(after).iter().map(|t| (t.id, t)),
        )
        .plus(Counts::of(
            bare_subtitles(before).iter().map(|t| (t.id, t)),
            bare_subtitles(after).iter().map(|t| (t.id, t)),
        )),
        marks: before.marks != after.marks,
        ..Since::default()
    }
}

impl Since {
    fn plus(self, o: Since) -> Since {
        Since {
            clips: self.clips.plus(o.clips),
            subtitles: self.subtitles.plus(o.subtitles),
            dissolves: self.dissolves.plus(o.dissolves),
            fades: self.fades.plus(o.fades),
            markers: self.markers.plus(o.markers),
            tracks: self.tracks.plus(o.tracks),
            marks: self.marks || o.marks,
            ..self
        }
    }
}

fn bare(p: Contents<'_>) -> Vec<Track> {
    p.tracks
        .iter()
        .map(|t| Track {
            transitions: Transitions::default(),
            ..t.without_clips()
        })
        .collect()
}

fn bare_subtitles(p: Contents<'_>) -> Vec<SubtitleTrack> {
    p.subtitles
        .iter()
        .map(|t| SubtitleTrack {
            cues: SharedVec::new(),
            ..t.clone()
        })
        .collect()
}

fn transitions(
    p: Contents<'_>,
    sound: bool,
) -> impl Iterator<Item = (TransitionId, &'_ Transition)> {
    p.tracks
        .iter()
        .filter(move |t| (t.kind == vidcut_project::model::TrackKind::Audio) == sound)
        .flat_map(|t| t.head.transitions.iter())
        .map(|x| (x.id, x))
}

fn lookup_track_name(p: &Project, track: AnyTrackId) -> Option<String> {
    let find_in = |sheet_id: &SheetId| match track {
        AnyTrackId::Track(id) => p.tracks(sheet_id).place_of(id),
        AnyTrackId::Subtitle(id) => p
            .subtitles(sheet_id)
            .iter()
            .position(|t| t.id == id)
            .map(SubtitleTrack::place),
    };
    let open = p.open_sheet();
    if let Some(name) = find_in(&open) {
        return Some(name);
    }
    p.timelines
        .iter()
        .map(|t| SheetId::Timeline(t.id))
        .chain(p.compounds.iter().map(|c| SheetId::Compound(c.id)))
        .filter(|s| *s != open)
        .find_map(|s| find_in(&s))
}

pub fn span_track_name(p: &Project, track: AnyTrackId) -> String {
    lookup_track_name(p, track).unwrap_or_else(|| track.to_string())
}

pub fn note_span_tracks(p: &Project, names: &mut crate::TrackNames, spans: &[Span]) {
    for s in spans {
        match s.track {
            Some(AnyTrackId::Track(id)) => {
                if !names.tracks.contains_key(&id)
                    && let Some(name) = lookup_track_name(p, AnyTrackId::Track(id))
                {
                    names.tracks.insert(id, name);
                }
            }
            Some(AnyTrackId::Subtitle(id)) => {
                if !names.subtitles.contains_key(&id)
                    && let Some(name) = lookup_track_name(p, AnyTrackId::Subtitle(id))
                {
                    names.subtitles.insert(id, name);
                }
            }
            None => {}
        }
    }
}

pub fn note_branch_tracks(
    p: &Project,
    names: &mut crate::TrackNames,
    branch: &Branch<Shared<Step>>,
) {
    for s in &branch.steps {
        note_span_tracks(p, names, &s.spans);
    }
    for sub in &branch.branches {
        note_branch_tracks(p, names, sub);
    }
}

pub fn listing(steps: &Steps, from: Option<usize>, limit: Option<usize>, p: &Project) -> Value {
    let n = steps.line.len();
    let limit = limit.unwrap_or(100);
    let first = from.unwrap_or(n.saturating_sub(limit) + 1).max(1);
    let listed: Vec<Value> = steps
        .line
        .iter()
        .enumerate()
        .skip(first - 1)
        .take(limit)
        .map(|(i, s)| {
            let mut v = serde_json::to_value(s).unwrap_or_default();
            v["step"] = json!(i + 1);
            v["done"] = json!(i < steps.done);
            if let Some(spans) = v.get_mut("spans").and_then(Value::as_array_mut) {
                for (span, raw) in spans.iter_mut().zip(&s.spans) {
                    if let Some(track) = raw.track {
                        span["track"] = json!(span_track_name(p, track));
                    }
                    for key in ["from", "to"] {
                        if let Some(f) = span[key].as_i64() {
                            span[format!("{key}_tc")] = json!(p.timecode(f));
                        }
                    }
                }
            }
            v
        })
        .collect();
    let label = |s: &Shared<Step>| s.label.clone();
    json!({
        "at": steps.done,
        "undo_steps": steps.done,
        "redo_steps": n - steps.done,
        "undo": steps.line[..steps.done].iter().rev().take(100).map(label).collect::<Vec<_>>(),
        "redo": steps.line[steps.done..].iter().take(100).map(label).collect::<Vec<_>>(),
        "steps": listed,
        "groups": groups(&steps.line)
            .iter()
            .map(|g| json!({ "from": g.from + 1, "to": g.to, "by": g.by }))
            .collect::<Vec<_>>(),
        "branches": steps.branches.iter().map(|b| branch_json(b, p)).collect::<Vec<_>>(),
        "marks": steps
            .marks
            .iter()
            .filter_map(|m| {
                let at = steps.position(m.step);
                (at.is_some() || steps.branches.iter().any(|b| holds(b, m.step))).then(|| {
                    json!({ "step": at, "id": m.step, "name": m.name, "time": m.time })
                })
            })
            .collect::<Vec<_>>(),
    })
}

fn holds(b: &Branch<Shared<Step>>, id: u64) -> bool {
    b.steps.iter().any(|s| s.id == Some(id)) || b.branches.iter().any(|x| holds(x, id))
}

fn branch_json(b: &Branch<Shared<Step>>, p: &Project) -> Value {
    let steps: Vec<Value> = b
        .steps
        .iter()
        .map(|s| {
            let mut v = serde_json::to_value(s).unwrap_or_default();
            if let Some(spans) = v.get_mut("spans").and_then(Value::as_array_mut) {
                for (span, raw) in spans.iter_mut().zip(&s.spans) {
                    if let Some(track) = raw.track {
                        span["track"] = json!(span_track_name(p, track));
                    }
                }
            }
            v
        })
        .collect();
    json!({
        "id": b.id(),
        "after": b.after,
        "replaced": b.replaced,
        "steps": steps,
        "branches": b.branches.iter().map(|x| branch_json(x, p)).collect::<Vec<_>>(),
    })
}

fn clip_on<'a>(x: Spot<'a>, track: TrackId) -> Option<Timed<&'a Clip>> {
    (x.track == track).then_some(x.clip)
}

fn transitions_on(t: Option<TrackView<'_>>) -> &[Transition] {
    t.map_or(&[], |t| &t.head.transitions)
}

fn cut(track: TrackView<'_>, x: &Transition) -> Option<i64> {
    let clip = |id: Option<ClipId>| track.clip(id?);
    clip(x.from)
        .map(|c| c.end())
        .or_else(|| clip(x.to).map(|c| c.start))
}

fn merged(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_by(|a, b| (&a.track, a.from, a.to).cmp(&(&b.track, b.from, b.to)));
    let mut out: Vec<Span> = Vec::new();
    for s in spans {
        match out.last_mut() {
            Some(l) if l.track == s.track && s.from <= l.to => l.to = l.to.max(s.to),
            _ => out.push(s),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(kind: ClientKind, name: Option<&str>, opened: Option<u64>) -> Shared<Step> {
        Shared::new(Step {
            by: Some(Client::new(kind, name.map(String::from))),
            opened,
            ..Step::labeled("x")
        })
    }

    fn made(id: u64, time: u64) -> Step {
        Step {
            id: Some(id),
            time: Some(time),
            ..Step::labeled("x")
        }
    }

    #[test]
    fn a_restore_says_when_it_replaced_the_steps_it_replaced() {
        let mut tree = Steps::default();
        tree.place(made(1, 10).into());
        tree.place(made(2, 20).into());
        tree.back(1);
        tree.place(made(3, 30).into());
        tree.back(1);
        tree.place(Shared::new(Step {
            restored: Some(40),
            ..made(2, 20)
        }));
        assert_eq!(tree.branches[0].replaced, Some(40));
    }

    #[test]
    fn an_agents_edits_in_a_row_are_one_group() {
        let line = [
            step(ClientKind::Gui, None, Some(1)),
            step(ClientKind::Mcp, Some("agent"), Some(1)),
            step(ClientKind::Mcp, Some("agent"), Some(1)),
            step(ClientKind::Mcp, Some("agent"), Some(1)),
            step(ClientKind::Gui, None, Some(1)),
        ];
        let g = groups(&line);
        assert_eq!(
            g.iter().map(|g| (g.from, g.to)).collect::<Vec<_>>(),
            [(1, 4)]
        );
    }

    #[test]
    fn the_guis_own_steps_stay_apart() {
        let line = [
            step(ClientKind::Gui, None, Some(1)),
            step(ClientKind::Gui, None, Some(1)),
        ];
        assert_eq!(groups(&line), []);
    }

    #[test]
    fn a_new_session_starts_a_new_group() {
        let line = [
            step(ClientKind::Cli, None, Some(1)),
            step(ClientKind::Cli, None, Some(1)),
            step(ClientKind::Cli, None, Some(2)),
            step(ClientKind::Cli, None, Some(2)),
        ];
        let g = groups(&line);
        assert_eq!(
            g.iter().map(|g| (g.from, g.to)).collect::<Vec<_>>(),
            [(0, 2), (2, 4)]
        );
    }

    #[test]
    fn a_roll_is_a_trim() {
        assert_eq!(category("edit.roll"), "Trims");
    }

    #[test]
    fn a_source_mark_is_a_mark() {
        assert_eq!(category("media.marks.set"), "Markers and marks");
    }

    #[test]
    fn touching_spans_on_a_track_merge() {
        let on = |from, to| Span {
            track: Some(vidcut_project::model::ParseRef::parse_ref("tr1").unwrap()),
            from,
            to,
        };
        assert_eq!(
            merged(vec![on(30, 40), on(0, 10), on(10, 20)]),
            [on(0, 20), on(30, 40)]
        );
    }
}
