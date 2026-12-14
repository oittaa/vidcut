use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use vidcut_project::keyframes::is_repeated;
use vidcut_project::lru::Lru;
use vidcut_project::model::{
    Changed, ClipAudio, ClipNo, ClipRef, Compound, Media, MediaPool, OnRow, Order, Project, RowNo,
    ShiftedRun, TrackKind, TrackView, Tracks,
};
use vidcut_project::shared::SharedVec;
use vidcut_project::time::Rational;
use vidcut_project::waveform::Waveform;

use super::gpu::{Gpu, Store};
use super::items::{List, Of};
use super::waves::Waves;
use crate::bridge::{Picked, WAVEFORM_RATE};
use crate::timeline::details::Detail;
use crate::timeline::geometry::volume_level;
use vidcut_project::lookup::CLIP_COLORS;

pub(in crate::timeline) const NONE: u32 = u32::MAX;
const SILENT: u32 = 1 << 31;
const CURVE: i64 = 64;
const JUMP: f64 = 1.0 / 256.0;

const VIDEO: u32 = 1 << 8;
const AUDIO: u32 = 1 << 9;
const BLOCK: u32 = 1 << 10;
const OFFLINE: u32 = 1 << 11;
const ENABLED: u32 = 1 << 12;
const MUTED: u32 = 1 << 13;

const PICKED: u8 = 1;
const BESIDE: u8 = 2;
const TRIMMED: u8 = 4;
const OPENED: u8 = 8;

pub(in crate::timeline) const KINDS: usize = 4;
const DETAILS: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(in crate::timeline) struct Look {
    kind: u32,
    media: u32,
    voice: u32,
    path: u32,
    from: [u32; 2],
    per: [u32; 2],
    length: i32,
    level: f32,
    fade_in: f32,
    in_power: f32,
    fade_out: f32,
    out_power: f32,
    levels: u32,
}

const NO_LOOK: Look = Look {
    kind: 0,
    media: NONE,
    voice: NONE,
    path: NONE,
    from: [0; 2],
    per: [0; 2],
    length: 0,
    level: -1.0,
    fade_in: 0.0,
    in_power: 0.0,
    fade_out: 0.0,
    out_power: 0.0,
    levels: NONE,
};

#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(in crate::timeline) struct Place {
    pub(in crate::timeline) start: i32,
    pub(in crate::timeline) end: i32,
    pub(in crate::timeline) no: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::timeline) enum Kind {
    Clips,
    Sounds,
    Alone,
    Parts,
}

#[derive(Debug, Clone, Copy)]
struct Fact {
    sound: Option<ClipNo>,
    pictured: bool,
    muted: bool,
}

const NO_FACT: Fact = Fact {
    sound: None,
    pictured: false,
    muted: false,
};

#[derive(Debug, Clone, Copy, PartialEq)]
struct On {
    layer: usize,
    audio: bool,
    muted: bool,
    number: usize,
}

#[derive(Debug, PartialEq, Eq, Hash, Clone)]
struct Voice {
    media: String,
    stream: u32,
    channels: Vec<u32>,
}

#[derive(Debug)]
struct Heard {
    of: Voice,
    at: usize,
    wave: Option<Arc<Waveform>>,
}

#[derive(Default)]
struct Voices {
    slots: HashMap<Voice, usize>,
    list: Vec<Heard>,
    words: Vec<u32>,
    by_word: Vec<u32>,
    changed: bool,
    edition: u64,
}

struct Asked {
    places: Range<usize>,
    edition: u64,
    lanes: bool,
    coarse: bool,
}

pub(in crate::timeline) struct Row {
    orders: Vec<Order>,
    version: u64,
    pub(in crate::timeline) places: Vec<Place>,
    pub(in crate::timeline) longest: i32,
    pub(in crate::timeline) store: Store<Place>,
    heard: Option<Asked>,
    pub(in crate::timeline) bound: Option<(u64, eframe::wgpu::BindGroup)>,
    used: u64,
}

impl Row {
    fn send(&mut self, gpu: &Gpu) {
        self.places.push(Place::zeroed());
        self.store.write(gpu, &self.places, 0..self.places.len());
        self.places.pop();
    }
}

struct Seen {
    tracks: Tracks,
    media: MediaPool,
    missing: Arc<HashSet<String>>,
    transcribed: Arc<HashSet<String>>,
    compounds: SharedVec<Compound>,
    nested: Vec<(String, String)>,
    waveforms: Arc<HashMap<String, Arc<Waveform>>>,
    fps: Rational,
}

struct Marked {
    picked: Picked,
    trims: HashSet<String>,
}

pub(in crate::timeline) struct Scene {
    seen: Option<Seen>,
    marked: Option<Marked>,
    on: HashMap<RowNo, On>,
    facts: Vec<Fact>,
    paired: bool,
    pub(in crate::timeline) version: u64,
    looks: Vec<Look>,
    marks: Vec<u32>,
    voices: Voices,
    paths: Vec<i32>,
    unused: usize,
    moved: u64,
    pub(in crate::timeline) look_store: Store<Look>,
    pub(in crate::timeline) mark_store: Store<u32>,
    pub(in crate::timeline) voice_store: Store<u32>,
    pub(in crate::timeline) path_store: Store<i32>,
    pub(in crate::timeline) rows: HashMap<(RowNo, Kind), Row>,
    pub(in crate::timeline) lists: HashMap<Of, List>,
    details: Lru<usize, Rc<Detail>, DETAILS>,
    reads: u64,
    edited: HashMap<RowNo, u64>,
    pub(in crate::timeline) bound: Option<([u64; 4], eframe::wgpu::BindGroup)>,
    pub(in crate::timeline) used: u64,
}

pub(in crate::timeline) struct Shown<'a> {
    pub(in crate::timeline) project: &'a Project,
    pub(in crate::timeline) missing: &'a Arc<HashSet<String>>,
    pub(in crate::timeline) transcribed: &'a Arc<HashSet<String>>,
    pub(in crate::timeline) waveforms: &'a Arc<HashMap<String, Arc<Waveform>>>,
    pub(in crate::timeline) picked: &'a Picked,
    pub(in crate::timeline) trims: Option<&'a HashSet<String>>,
    pub(in crate::timeline) paired: bool,
}

fn key(x: OnRow<'_>) -> (&str, Option<u32>, RowNo) {
    (x.clip.id.as_str(), x.clip.link, x.row)
}

fn shift_keeps_look(was: OnRow<'_>, now: OnRow<'_>) -> bool {
    was.row == now.row && was.clip.same_but_start(now.clip)
}

fn levels(c: ClipRef<'_>, a: &ClipAudio) -> Vec<[f32; 2]> {
    let keys = &a.gain_keys;
    let length = c.duration.max(1);
    let times = keys.iter().map(|k| c.key_time(k.frame) as i64 - c.start);
    let mut stops: Vec<i64> = times.filter(|t| (1..length).contains(t)).collect();
    stops.insert(0, 0);
    stops.push(length);
    let mut points = Vec::new();
    let mut put = |t: f64| {
        let level = volume_level(a.db_at(c.key_at(c.start as f64 + t)));
        points.push([t as f32, level as f32]);
    };
    for ends in stops.windows(2) {
        let (from, to) = (ends[0] as f64, ends[1] as f64);
        let again = is_repeated(keys, c.key_at(c.start as f64 + (from + to) / 2.0));
        let whole = ends[1] - ends[0];
        let steps = if again { whole } else { whole.min(CURVE) };
        (0..steps).for_each(|k| put(from + (to - from) * k as f64 / steps as f64));
        put(to - JUMP);
    }
    put(length as f64);
    points
}

pub(in crate::timeline) fn frame(t: i64) -> i32 {
    t.clamp(i64::from(i32::MIN / 2), i64::from(i32::MAX / 2)) as i32
}

fn fixed(x: f64) -> [u32; 2] {
    let whole = (x * 4_294_967_296.0).round() as i64;
    [whole as u32, (whole >> 32) as u32]
}

fn tint(c: ClipRef<'_>, media: Option<&Media>) -> u32 {
    let named = c.shown_color(media);
    let color = named.and_then(|name| CLIP_COLORS.iter().position(|(n, _)| *n == name));
    match color {
        Some(at) => (KINDS + at) as u32,
        None if c.adjustment => 1,
        None if c.is_generator() => 2,
        None if c.compound.is_some() => 3,
        None => 0,
    }
}

impl Place {
    pub(in crate::timeline) fn clip(&self) -> usize {
        (self.no & !SILENT) as usize
    }

    pub(in crate::timeline) fn silent(&self) -> bool {
        self.no & SILENT != 0
    }
}

impl Voices {
    fn slot(&mut self, of: Voice) -> u32 {
        if let Some(&slot) = self.slots.get(&of) {
            return self.list[slot].at as u32;
        }
        let at = self.words.len();
        self.words.extend([0, 0, NONE, of.channels.len() as u32]);
        (self.words).extend(std::iter::repeat_n(NONE, of.channels.len()));
        self.by_word
            .resize(self.words.len(), self.list.len() as u32);
        self.slots.insert(of.clone(), self.list.len());
        self.list.push(Heard { of, at, wave: None });
        self.renew();
        at as u32
    }

    fn at(&self, word: u32) -> usize {
        self.by_word[word as usize] as usize
    }

    fn listen(&mut self, slot: usize, seen: &Seen) {
        let heard = &mut self.list[slot];
        let wave = seen.waveforms.get(&heard.of.media);
        let wave = wave.filter(|w| {
            let source = w.sources.get(heard.of.stream as usize);
            source.is_some_and(|s| s.per_second() == WAVEFORM_RATE)
        });
        let same = match (&heard.wave, wave) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if same {
            return;
        }
        heard.wave = wave.cloned();
        let words = &mut self.words[heard.at..];
        words[2] = NONE;
        words[4..4 + heard.of.channels.len()].fill(NONE);
        if let Some(wave) = wave {
            let origin = seen.media.get(&heard.of.media).map_or(0.0, Media::origin);
            let source = &wave.sources[heard.of.stream as usize];
            let shift = (origin - source.start()) * f64::from(WAVEFORM_RATE);
            words[..2].copy_from_slice(&fixed(shift));
        }
        self.renew();
    }

    fn forget(&mut self) {
        for heard in &self.list {
            let words = &mut self.words[heard.at..];
            words[2] = NONE;
            words[4..4 + heard.of.channels.len()].fill(NONE);
        }
        self.renew();
    }

    fn renew(&mut self) {
        self.changed = true;
        self.edition += 1;
    }
}

impl Scene {
    pub(in crate::timeline) fn new(gpu: &Gpu) -> Self {
        Self {
            seen: None,
            marked: None,
            on: HashMap::new(),
            facts: Vec::new(),
            paired: false,
            version: 0,
            looks: Vec::new(),
            marks: Vec::new(),
            voices: Voices::default(),
            paths: Vec::new(),
            unused: 0,
            moved: 0,
            look_store: Store::new(gpu, "timeline clips"),
            mark_store: Store::new(gpu, "timeline marks"),
            voice_store: Store::new(gpu, "timeline sounds"),
            path_store: Store::new(gpu, "timeline speeds"),
            rows: HashMap::new(),
            lists: HashMap::new(),
            details: Lru::new(),
            reads: 0,
            edited: HashMap::new(),
            bound: None,
            used: 0,
        }
    }

    pub(in crate::timeline) fn edition(&self, row: RowNo) -> u64 {
        self.edited.get(&row).copied().unwrap_or(0)
    }

    pub(in crate::timeline) fn show(&mut self, gpu: &Gpu, waves: &Waves, shown: &Shown<'_>) {
        profiling::function_scope!();
        if self.moved != waves.moved {
            self.moved = waves.moved;
            self.voices.forget();
        }
        let p = shown.project;
        let fresh = self.seen.as_ref().is_none_or(|seen| {
            !seen.media.same(&p.media)
                || !Arc::ptr_eq(&seen.missing, shown.missing)
                || seen.fps != p.fps()
        });
        let fresh = fresh || self.unused > self.paths.len() / 2 + 4096;
        let edited = fresh || (self.seen.as_ref()).is_some_and(|s| !s.tracks.same(&p.tracks));
        let louder = fresh
            || (self.seen.as_ref()).is_some_and(|s| !Arc::ptr_eq(&s.waveforms, shown.waveforms));
        let told = (self.seen.as_ref()).is_none_or(|s| {
            !Arc::ptr_eq(&s.transcribed, shown.transcribed)
                || !SharedVec::ptr_eq(&s.compounds, &p.compounds)
                || !(s.nested.iter().map(|(id, name)| (id, name)))
                    .eq(p.nested.iter().map(|k| (&k.id, &k.name)))
        });
        if told || fresh {
            self.details.clear();
        }
        let pairs = shown.paired && !self.paired;
        self.paired = shown.paired;
        let mut moved = false;
        if edited || louder || told {
            let seen = Seen {
                tracks: p.tracks.clone(),
                media: p.media.clone(),
                missing: shown.missing.clone(),
                transcribed: shown.transcribed.clone(),
                compounds: p.compounds.clone(),
                nested: (p.nested.iter())
                    .map(|k| (k.id.clone(), k.name.clone()))
                    .collect(),
                waveforms: shown.waveforms.clone(),
                fps: p.fps(),
            };
            let was = self.seen.replace(seen);
            if edited {
                let was = was.filter(|_| !fresh).map(|s| s.tracks).unwrap_or_default();
                moved = self.edited(gpu, p, &was, fresh);
            }
            if louder {
                self.louder();
            }
        }
        if pairs {
            self.pair_all(p);
            self.version += 1;
        }
        let marked = self.marked.as_ref().is_some_and(|m| {
            m.picked.same(shown.picked)
                && match shown.trims {
                    Some(trims) => m.trims == *trims,
                    None => m.trims.is_empty(),
                }
        });
        if moved || pairs || !marked {
            self.mark(gpu, p, shown);
        }
    }

    fn louder(&mut self) {
        if let Some(seen) = &self.seen {
            for slot in 0..self.voices.list.len() {
                self.voices.listen(slot, seen);
            }
        }
    }

    fn edited(&mut self, gpu: &Gpu, p: &Project, was: &Tracks, fresh: bool) -> bool {
        profiling::function_scope!();
        let (range, paths, moved) = self.apply_edited(p, was, fresh);
        self.look_store.write(gpu, &self.looks, range);
        (self.path_store).write(gpu, &self.paths, paths..self.paths.len());
        moved
    }

    fn apply_edited(
        &mut self,
        p: &Project,
        was: &Tracks,
        fresh: bool,
    ) -> (Range<usize>, usize, bool) {
        self.version += 1;
        let placed = std::mem::take(&mut self.on);
        for t in &p.tracks {
            for (layer, row) in t.rows().enumerate() {
                let on = On {
                    layer,
                    audio: t.kind == TrackKind::Audio,
                    muted: t.muted,
                    number: t.number(),
                };
                self.on.insert(row.order().row(), on);
            }
        }
        let on = &self.on;
        self.rows.retain(|(row, _), _| on.contains_key(row));
        self.edited.retain(|row, _| on.contains_key(row));
        if fresh {
            self.voices = Voices {
                edition: self.voices.edition + 1,
                ..Voices::default()
            };
            self.paths.clear();
            self.looks.clear();
            self.facts.clear();
            (self.edited).extend(on.keys().map(|&row| (row, self.version)));
        }
        let diff = p.tracks.row_diff(was);
        let (changes, shifted_rows) = (&diff.changed, &diff.shifted);
        self.forget(p, changes, shifted_rows, placed != self.on);
        for change in changes {
            for x in [change.was, change.now].into_iter().flatten() {
                self.edited.insert(x.row, self.version);
            }
            if change
                .was
                .zip(change.now)
                .is_some_and(|(w, n)| shift_keeps_look(w, n))
            {
                continue;
            }
            if let Some(look) = self.looks.get_mut(change.no.index()) {
                if look.path != NONE && look.length > 0 {
                    self.unused += look.length as usize + 1;
                }
                if look.levels != NONE {
                    self.unused += self.paths[look.levels as usize] as usize * 2 + 1;
                }
                (look.path, look.levels) = (NONE, NONE);
            }
        }
        for run in shifted_rows {
            self.edited.insert(run.row, self.version);
        }
        let slots = p.tracks.slots();
        self.looks.resize(slots, NO_LOOK);
        self.facts.resize(slots, NO_FACT);
        let mut range = slots..0;
        let paths = self.paths.len();
        let mut links: Vec<u32> = Vec::new();
        let mut moved = false;
        for change in changes {
            let at = change.no.index();
            let apart = change.was.map(key) != change.now.map(key);
            moved |= apart;
            let start = |x: OnRow<'_>| x.clip.start;
            let shifted = apart || change.was.map(start) != change.now.map(start);
            if self.paired && shifted {
                let ends = [change.was, change.now].into_iter().flatten();
                links.extend(ends.filter_map(|x| x.clip.link));
            }
            let Changed { now: Some(now), .. } = change else {
                continue;
            };
            if shifted {
                self.facts[at] = NO_FACT;
            }
            self.facts[at].muted = self.on.get(&now.row).is_some_and(|on| on.muted);
            if !change.was.is_some_and(|w| shift_keeps_look(w, *now)) {
                let voice = self.looks[at].voice;
                self.looks[at] = self.look(p, now.clip);
                if self.looks[at].voice != voice {
                    self.voices.edition += 1;
                }
                range = range.start.min(at)..range.end.max(at + 1);
            }
        }
        if self.paired && !shifted_rows.is_empty() {
            let spread = p.tracks.link_spread();
            for run in shifted_rows {
                if !self
                    .on
                    .get(&run.row)
                    .is_some_and(|on| on.audio && on.layer == 0)
                {
                    continue;
                }
                if run.count < run.clips.len() {
                    let lo = p.tracks.by_no(run.first_no).start;
                    let hi = p.tracks.by_no(run.last_no).start;
                    let near = run
                        .clips
                        .within(
                            lo.saturating_sub(spread),
                            lo.saturating_add(spread).saturating_add(1),
                        )
                        .iter()
                        .chain(run.clips.within(
                            hi.saturating_sub(spread),
                            hi.saturating_add(spread).saturating_add(1),
                        ));
                    let had = links.len();
                    links.extend(near.filter_map(|c| c.link));
                    moved |= links.len() > had;
                }
            }
        }
        if fresh {
            self.unused = 0;
        }
        if placed != self.on {
            for t in &p.tracks {
                for c in t.clips.placed() {
                    self.facts[c.no().index()].muted = t.muted;
                }
            }
            if self.paired {
                self.pair_all(p);
            }
            return (range, paths, true);
        }
        links.sort_unstable();
        links.dedup();
        for link in links {
            self.pair(p, link);
        }
        (range, paths, moved)
    }

    fn forget(
        &mut self,
        p: &Project,
        changes: &[Changed<'_>],
        shifted: &[ShiftedRun<'_>],
        all: bool,
    ) {
        if self.details.is_empty() {
            return;
        }
        let shifted_total: usize = shifted.iter().map(|r| r.count).sum();
        if all || changes.len() + shifted_total > DETAILS {
            self.details.clear();
            return;
        }
        let mut links: Vec<u32> = Vec::new();
        for change in changes {
            self.details.remove(&change.no.index());
            let ends = [change.was, change.now].into_iter().flatten();
            links.extend(ends.filter_map(|x| x.clip.link));
        }
        for run in shifted {
            for pl in run.placed() {
                self.details.remove(&pl.no().index());
                links.extend(p.tracks.link_of(pl.no()));
            }
        }
        links.sort_unstable();
        links.dedup();
        for no in links.iter().flat_map(|&link| p.tracks.group(link)) {
            self.details.remove(&no.index());
        }
    }

    pub(in crate::timeline) fn reads(&mut self, edition: u64) {
        if self.reads != edition {
            self.reads = edition;
            self.details.clear();
        }
    }

    pub(in crate::timeline) fn detail(
        &mut self,
        no: usize,
        make: impl FnOnce() -> Detail,
    ) -> Rc<Detail> {
        if let Some(detail) = self.details.get(&no) {
            return detail.clone();
        }
        profiling::scope!("clip_detail");
        let detail = Rc::new(make());
        self.details.insert(no, detail.clone());
        detail
    }

    fn pair_all(&mut self, p: &Project) {
        for fact in &mut self.facts {
            (fact.sound, fact.pictured) = (None, false);
        }
        let mut links: Vec<u32> = (p.tracks.iter())
            .filter(|t| t.kind == TrackKind::Video)
            .flat_map(|t| t.clips.iter().filter_map(|c| c.link))
            .collect();
        links.sort_unstable();
        links.dedup();
        for link in links {
            self.pair(p, link);
        }
    }

    fn pair(&mut self, p: &Project, link: u32) {
        let group = p.tracks.group(link);
        let low = |no: &ClipNo| {
            let on = self.on.get(&p.tracks.row_of(*no)).copied();
            on.filter(|on| on.layer == 0)
        };
        let sound = (group.iter())
            .filter_map(|no| low(no).filter(|on| on.audio).map(|on| (*no, on)))
            .max_by_key(|(no, on)| (on.number, Reverse(p.tracks.by_no(*no).start)))
            .map(|(no, _)| no);
        let pictured = group.iter().filter_map(low).any(|on| !on.audio);
        for no in group {
            self.facts[no.index()].sound = sound;
            self.facts[no.index()].pictured = pictured;
        }
    }

    fn look(&mut self, p: &Project, c: ClipRef<'_>) -> Look {
        let seen = self.seen.as_ref().expect("set before its clips are read");
        let no = p.media.no(c.media);
        let media = no.map(|no| &p.media[no]);
        let offline =
            seen.missing.contains(c.media) || media.is_some_and(|m| m.removed) || c.is_offline();
        let flags = [
            (c.video, VIDEO),
            (c.audio.is_some(), AUDIO),
            (c.is_sound_block(), BLOCK),
            (offline, OFFLINE),
            (c.enabled, ENABLED),
            (c.audio.is_some() && c.heard_audio().is_none(), MUTED),
        ];
        let mut look = Look {
            kind: flags
                .iter()
                .filter(|f| f.0)
                .fold(tint(c, media), |k, f| k | f.1),
            media: no.map_or(NONE, |no| no.index() as u32),
            length: frame(c.duration),
            ..NO_LOOK
        };
        let Some(a) = &c.audio else {
            return look;
        };
        if a.is_keyed() {
            look.levels = self.paths.len() as u32;
            let points = levels(c, a);
            self.paths.push(points.len() as i32);
            (self.paths).extend(points.iter().flatten().map(|v| v.to_bits() as i32));
        } else {
            look.level = volume_level(a.gain_db) as f32;
        }
        let (into, out) = a.fade_lengths(c.duration);
        if let Some(f) = a.fade_in {
            (look.fade_in, look.in_power) = (into as f32, f.power(false) as f32);
        }
        if let Some(f) = a.fade_out {
            (look.fade_out, look.out_power) = (out as f32, f.power(true) as f32);
        }
        let Some(media) = media.filter(|_| !c.is_frozen()) else {
            return look;
        };
        let channels = media.info.heard(a);
        if channels.is_empty() {
            return look;
        }
        let voice = Voice {
            media: c.media.clone(),
            stream: a.stream,
            channels,
        };
        look.voice = self.voices.slot(voice);
        let slot = self.voices.at(look.voice);
        self.voices.listen(slot, seen);
        let heard = c.heard();
        let per_frame = f64::from(WAVEFORM_RATE) / p.fps().as_f64();
        let start = heard.sound_at(heard.start as f64);
        look.from = fixed(start * per_frame);
        match heard.constant_speed() {
            Some(speed) => look.per = fixed(speed * per_frame),
            None => {
                look.path = self.paths.len() as u32;
                self.paths.extend((0..=c.duration.max(1)).map(|k| {
                    let at = heard.sound_at((heard.start + k) as f64) - start;
                    (at * per_frame * 256.0).round() as i32
                }));
            }
        }
        look
    }

    fn mark(&mut self, gpu: &Gpu, p: &Project, shown: &Shown<'_>) {
        profiling::function_scope!();
        let was = std::mem::replace(&mut self.marks, vec![0; p.tracks.slots().div_ceil(4)]);
        let mut mark_clip = |no: ClipNo| {
            self.set(no, PICKED);
            let low = self
                .on
                .get(&p.tracks.row_of(no))
                .is_some_and(|on| on.layer == 0);
            if let Some(link) = p.tracks.link_of(no).filter(|_| low) {
                for &other in p.tracks.group(link) {
                    self.set(other, BESIDE);
                }
            }
        };
        if let Some(nos) = shown.picked.clip_nos() {
            for no in nos.iter() {
                mark_clip(no);
            }
        } else {
            for id in shown.picked.iter() {
                for no in p.tracks.nos(id) {
                    mark_clip(no);
                }
            }
        }
        for id in shown.trims.into_iter().flatten() {
            for no in p.tracks.nos(id) {
                self.set(no, TRIMMED);
                if let Some(sound) = self.facts[no.index()].sound.filter(|_| self.paired) {
                    self.set(no, OPENED);
                    self.set(sound, OPENED);
                }
            }
        }
        self.marked = Some(Marked {
            picked: shown.picked.clone(),
            trims: shown.trims.cloned().unwrap_or_default(),
        });
        if self.marks != was || !self.mark_store.holds(self.marks.len()) {
            (self.mark_store).write(gpu, &self.marks, 0..self.marks.len());
        }
    }

    fn set(&mut self, no: ClipNo, mark: u8) {
        self.marks[no.index() / 4] |= u32::from(mark) << (no.index() % 4 * 8);
    }

    pub(in crate::timeline) fn any_marked(&self) -> bool {
        self.marked.as_ref().is_some_and(|m| !m.picked.is_empty())
    }

    pub(in crate::timeline) fn media_no(&self, id: &str) -> u32 {
        let seen = self.seen.as_ref();
        (seen.and_then(|s| s.media.no(id))).map_or(NONE, |no| no.index() as u32)
    }

    pub(in crate::timeline) fn row(
        &mut self,
        gpu: &Gpu,
        t: TrackView<'_>,
        order: &Order,
        kind: Kind,
    ) -> &mut Row {
        let row = self.rows.entry((order.row(), kind)).or_insert_with(|| Row {
            orders: Vec::new(),
            version: 0,
            places: Vec::new(),
            longest: 0,
            store: Store::new(gpu, "timeline row"),
            heard: None,
            bound: None,
            used: 0,
        });
        row.used = self.used;
        let same = match kind {
            Kind::Clips => row.orders.iter().any(|o| o.same(order)),
            Kind::Parts => {
                row.orders.len() == t.layers.len() + 1
                    && (t.rows().zip(&row.orders)).all(|(r, o)| o.same(r.order()))
            }
            _ => row.version == self.version,
        };
        if same {
            return row;
        }
        profiling::scope!("timeline_row");
        row.version = self.version;
        row.orders = match kind {
            Kind::Parts => t.rows().map(|r| r.order().clone()).collect(),
            _ => vec![order.clone()],
        };
        row.heard = None;
        row.places.clear();
        let tracks = &self.seen.as_ref().expect("set before rows are read").tracks;
        let place = |(start, end): (i32, i32), no: u32| Place { start, end, no };
        let facts = &self.facts;
        let sound = |no: ClipNo| {
            let p = tracks.placed_by_no(no);
            let silent = if facts[no.index()].muted { SILENT } else { 0 };
            place((frame(p.start), frame(p.end())), no.index() as u32 | silent)
        };
        match kind {
            Kind::Clips => (row.places).extend(
                (t.rows())
                    .filter(|r| r.order().row() == order.row())
                    .flat_map(|r| r.placed())
                    .map(|c| place((frame(c.start), frame(c.end())), c.no().index() as u32)),
            ),
            Kind::Sounds => {
                let sounds = t.clips.placed();
                let sounds = sounds.filter_map(|c| facts[c.no().index()].sound);
                row.places.extend(sounds.map(sound));
                row.places.sort_by_key(|x| (x.start, x.no));
                row.places.dedup();
            }
            Kind::Alone => {
                let alone = t.clips.placed().filter(|c| !facts[c.no().index()].pictured);
                for c in alone {
                    let silent = if facts[c.no().index()].muted {
                        SILENT
                    } else {
                        0
                    };
                    let at = c.no().index() as u32 | silent;
                    row.places.push(place((frame(c.start), frame(c.end())), at));
                }
            }
            Kind::Parts => {
                let mut parts = vidcut_project::layers::raised(t, i64::MIN, i64::MAX);
                parts.sort_by_key(|&(_, a, _)| a);
                row.places.extend(parts.into_iter().flat_map(|(c, a, b)| {
                    let no = c.no().index() as u32;
                    let whole = place((frame(c.start), frame(c.end())), no);
                    [whole, place((frame(a), frame(b)), no)]
                }));
            }
        }
        row.longest = row
            .places
            .iter()
            .map(|x| x.end - x.start)
            .max()
            .unwrap_or(0);
        row.send(gpu);
        row
    }

    pub(in crate::timeline) fn hear(
        &mut self,
        gpu: &Gpu,
        waves: &mut Waves,
        key: (RowNo, Kind),
        shown: Range<usize>,
        lanes: bool,
    ) {
        let edition = self.voices.edition;
        let Some(row) = self.rows.get_mut(&key) else {
            return;
        };
        let done = match &row.heard {
            Some(x) if (x.edition, x.lanes) != (edition, lanes) => 0..0,
            Some(x) if !x.coarse || x.places == shown => x.places.clone(),
            _ => 0..0,
        };
        if done.start <= shown.start && shown.end <= done.end {
            return;
        }
        profiling::function_scope!();
        let join = done.start <= shown.end && shown.start <= done.end && !done.is_empty();
        let missing = if join {
            [
                shown.start..done.start.max(shown.start),
                done.end.min(shown.end)..shown.end,
            ]
        } else {
            [shown.clone(), 0..0]
        };
        let mut coarse = false;
        let mut last = NONE;
        for place in missing.into_iter().flat_map(|part| &row.places[part]) {
            let voice = self.looks[place.clip()].voice;
            if voice == NONE || voice == last {
                continue;
            }
            last = voice;
            let heard = &self.voices.list[self.voices.at(voice)];
            let Some(wave) = &heard.wave else {
                continue;
            };
            let all = &heard.of.channels;
            let each = lanes
                .then(|| all.iter().map(std::slice::from_ref))
                .into_iter();
            let want = each.flatten().chain((!lanes).then_some(&all[..]));
            for (k, channels) in want.enumerate() {
                let word = heard.at + if lanes { 4 + k } else { 2 };
                let held = self.voices.words[word];
                if held != NONE && !waves.coarse(held) {
                    continue;
                }
                let spot = waves.want(gpu, wave, heard.of.stream, channels);
                let spot = spot.unwrap_or(NONE);
                coarse |= spot == NONE || waves.coarse(spot);
                if held != spot {
                    self.voices.words[word] = spot;
                    self.voices.changed = true;
                }
            }
        }
        let places = match join && !coarse {
            true => done.start.min(shown.start)..done.end.max(shown.end),
            false => shown,
        };
        row.heard = (!waves.late).then_some(Asked {
            places,
            edition,
            lanes,
            coarse,
        });
    }

    pub(in crate::timeline) fn send(&mut self, gpu: &Gpu) {
        if std::mem::take(&mut self.voices.changed) {
            let words = &self.voices.words;
            self.voice_store.write(gpu, words, 0..words.len());
        }
    }

    pub(in crate::timeline) fn prune(&mut self) {
        let used = self.used;
        self.rows.retain(|_, row| row.used + 600 > used);
        self.lists.retain(|_, list| list.used + 600 > used);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::model::{Clip, Settings, Track};

    #[test]
    fn no_look_uses_none_sentinels_instead_of_zero() {
        assert_eq!(NO_LOOK.media, NONE);
        assert_eq!(NO_LOOK.voice, NONE);
        assert_eq!(NO_LOOK.path, NONE);
        assert_eq!(NO_LOOK.levels, NONE);
        assert_eq!(NO_LOOK.level, -1.0);
    }

    #[test]
    fn shifting_a_clip_on_same_row_keeps_look_and_paths() {
        let mut p = Project::new(Settings::default());
        let c = Clip {
            id: "c1".into(),
            start: 10,
            duration: 40,
            enabled: true,
            ..Clip::default()
        };
        p.tracks = vec![
            Track {
                clips: vec![c].into(),
                ..Track::new("a1", TrackKind::Audio)
            },
            Track::new("a2", TrackKind::Audio),
        ]
        .into();

        let was = p.tracks.clone();
        p.tracks.clip_mut(0, 0).start = 50;
        let diff = p.tracks.row_diff(&was);
        assert!(diff.changed.is_empty());
        assert_eq!(diff.shifted.len(), 1);
        assert_eq!(diff.shifted[0].delta, 40);
        let row = p.tracks.at(0).head.clips.row();
        let was_on = OnRow {
            clip: was.at(0).clips.at(0),
            row,
            at: 0,
        };
        let now_on = OnRow {
            clip: p.tracks.at(0).clips.at(0),
            row,
            at: 0,
        };
        assert!(shift_keeps_look(was_on, now_on));

        let was = p.tracks.clone();
        p.tracks.clips_mut(0).shift_range(0..1, 10);
        let diff = p.tracks.row_diff(&was);
        assert!(diff.changed.is_empty());
        assert_eq!(diff.shifted.len(), 1);
        assert_eq!(diff.shifted[0].delta, 10);

        let was = p.tracks.clone();
        p.tracks.clip_mut(0, 0).duration = 30;
        let diff = p.tracks.row_diff(&was);
        assert_eq!(diff.changed.len(), 1);
        assert!(!shift_keeps_look(
            diff.changed[0].was.unwrap(),
            diff.changed[0].now.unwrap()
        ));

        let was_row = diff.changed[0].was.unwrap();
        let other_row = OnRow {
            row: p.tracks.at(1).head.clips.row(),
            ..was_row
        };
        assert!(!shift_keeps_look(was_row, other_row));
    }
}
