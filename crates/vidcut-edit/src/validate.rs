use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::Path;

use crate::values;
use vidcut_project::edited::{self, Held, Of};
use vidcut_project::fader::{GAIN, PAN};
use vidcut_project::lookup;
use vidcut_project::model::{
    ClipAudio, ClipRef, Clips, ColMask, Copied, Grab, Grade, Media, Project, SharedNode, Sheet,
    TimelineSettings, TrackKind, TrackView,
};
use vidcut_project::time::Rational;

fn sound_on_video(t: TrackView<'_>, v: &mut Vec<String>) {
    if t.kind != TrackKind::Video {
        return;
    }
    let set = t.muted
        || t.solo
        || t.solo_safe
        || t.volume_db != 0.0
        || t.voice_isolation.is_some()
        || t.duck.is_some()
        || !t.inserts.is_empty()
        || !t.effects_in
        || !t.effects_order.is_default()
        || t.trim_db != 0.0
        || t.polarity
        || t.equalizer.is_some()
        || t.dynamics.is_some()
        || t.pan != 0.0
        || !t.pan_on
        || t.outputs != [vidcut_project::model::FIRST_BUS]
        || !t.sends.is_empty()
        || t.vca.is_some()
        || !t.automation.is_empty()
        || t.automation_armed
        || t.monitor
        || !t.adc;
    if set {
        v.push(format!("video track {} has a sound setting", t.id));
    }
}

fn sound_of_video(t: TrackView<'_>, c: ClipRef<'_>, v: &mut Vec<String>) {
    if t.kind == TrackKind::Video && (c.audio.is_some() || !c.video) {
        v.push(format!(
            "{}: a clip on video track {} has sound or no picture",
            c.id, t.id
        ));
    }
}

pub(crate) fn sound_problems<'a>(c: impl Into<ClipRef<'a>>, a: &ClipAudio) -> Vec<String> {
    let c = c.into();
    let mut v = Vec::new();
    if !GAIN.contains(&a.gain_db) {
        v.push(format!(
            "{}: gain {} dB outside -100..30 dB",
            c.id, a.gain_db
        ));
    }
    if !PAN.contains(&a.pan) {
        v.push(format!("{}: pan {} outside -100..100", c.id, a.pan));
    }
    if let Some(why) = a
        .equalizer
        .as_ref()
        .and_then(vidcut_project::equalizer::problem)
    {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = a
        .dialogue_leveler
        .as_ref()
        .and_then(vidcut_project::leveler::problem)
    {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = a
        .compressor
        .as_ref()
        .and_then(vidcut_project::compressor::problem)
    {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = a
        .noise_reduction
        .as_ref()
        .and_then(vidcut_project::noise_reduction::problem)
    {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = a.reverb.as_ref().and_then(vidcut_project::reverb::problem) {
        v.push(format!("{}: {why}", c.id));
    }
    for plugin in &a.plugins {
        if let Some(why) = vidcut_project::plugins::problem(plugin) {
            v.push(format!("{}: {why}", c.id));
        }
    }
    if let Some(why) = vidcut_project::keyframes::problem(&a.gain_keys) {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = vidcut_project::keyframes::pan_problem(&a.pan_keys) {
        v.push(format!("{}: {why}", c.id));
    }
    for f in a.fade_in.iter().chain(&a.fade_out) {
        if let Some(why) = vidcut_project::fades::problem(f) {
            v.push(format!("{}: {why}", c.id));
        }
    }
    v
}

fn compounds(p: &Project, v: &mut Vec<String>) {
    let mut ids = HashSet::new();
    for k in &p.compounds {
        if !ids.insert(k.id.as_str()) {
            v.push(format!("duplicate compound {}", k.id));
        }
        v.extend(values::compound(k));
        if k.removed && !k.bin.is_empty() {
            v.push(format!("removed compound {} is in bin {:?}", k.id, k.bin));
        }
        if !k.bin.is_empty() && !p.bins.contains(&k.bin) {
            v.push(format!("{} is in unknown bin {:?}", k.id, k.bin));
        }
    }
}

fn cycles(p: &Project, v: &mut Vec<String>) {
    let mut state: HashMap<&str, u8> = HashMap::new();
    for k in p.compounds.iter().chain(p.nested.iter()) {
        compound_cycle(p, &k.id, &mut state, v);
    }
}

fn compound_cycle<'a>(
    p: &'a Project,
    cid: &'a str,
    state: &mut HashMap<&'a str, u8>,
    v: &mut Vec<String>,
) {
    match state.get(cid).copied() {
        Some(1) => {
            v.push(format!("compound {cid} holds itself"));
            return;
        }
        Some(_) => return,
        None => {}
    }
    state.insert(cid, 1);
    if let Some(k) = p.compound(cid) {
        for inner in p.compound_tracks(k).compounds_held() {
            compound_cycle(p, inner, state, v);
        }
    }
    state.insert(cid, 2);
}

struct Known<'a> {
    ids: HashSet<&'a str>,
    groups: HashSet<&'a str>,
}

struct Names<'a, 'k> {
    known: &'k HashSet<&'k str>,
    own: HashSet<&'a str>,
}

impl<'a, 'k> Names<'a, 'k> {
    fn besides(known: &'k HashSet<&'k str>) -> Self {
        Self {
            known,
            own: HashSet::new(),
        }
    }

    fn add(&mut self, id: &'a str, v: &mut Vec<String>) {
        if self.known.contains(id) || !self.own.insert(id) {
            v.push(format!("duplicate id {id}"));
        }
    }

    fn clip(&mut self, c: ClipRef<'a>, v: &mut Vec<String>) {
        for id in std::iter::once(c.id.as_str()).chain(c.markers.iter().map(|k| k.id.as_str())) {
            self.add(id, v);
        }
    }
}

pub fn violations(p: &Project) -> Vec<String> {
    let mut v = Vec::new();
    let known = whole(p, &mut v);
    cycles(p, &mut v);
    sheet(p, Names::besides(&known.ids), &known, &mut v);
    let renamed_to_open = HashSet::new();
    edited::each_closed(p, |of, q| {
        let names = Names::besides(match of {
            Of::Timeline(_) => &known.ids,
            Of::Compound(_) => &renamed_to_open,
        });
        let mut inside = Vec::new();
        sheet(q, names, &known, &mut inside);
        v.extend(inside.into_iter().map(|e| format!("{}: {e}", of.id())));
    });
    v
}

fn sheet<'a>(p: &'a Project, mut names: Names<'a, '_>, known: &Known<'_>, v: &mut Vec<String>) {
    heads(p, &mut names, v);
    for (i, t) in p.tracks.iter().enumerate() {
        for (layer, row) in t.rows().enumerate() {
            if layer > 0 && row.is_empty() {
                v.push(format!("an empty layer on {}", t.id));
            }
            let mut end: Option<i64> = None;
            for c in &row {
                names.clip(c, v);
                if end.is_some_and(|e| c.start < e) {
                    v.push(format!("{} overlaps the previous clip on {}", c.id, t.id));
                }
                end = Some(c.end());
                clip(p, (i, c), known, v);
            }
        }
    }
}

pub fn after_edit(before: &Project, p: &Project) -> Vec<String> {
    if !(same_ground(before, p) && edits_fit(before, p)) {
        return violations(p);
    }
    debug_assert_eq!(violations(p), Vec::<String>::new());
    Vec::new()
}

fn same_ground(a: &Project, b: &Project) -> bool {
    let own = |p: &Project| -> Vec<(String, Option<TimelineSettings>)> {
        (p.timelines.iter().map(|t| (t.id.clone(), t.own))).collect()
    };
    a.media.same(&b.media)
        && a.settings == b.settings
        && a.bins == b.bins
        && a.groups == b.groups
        && a.color_groups == b.color_groups
        && a.shared_nodes == b.shared_nodes
        && own(a) == own(b)
        && lengths(a) == lengths(b)
        && closed_kept(a, b)
}

fn lengths(p: &Project) -> Vec<(&str, Rational, i64, bool)> {
    let held: HashSet<&str> = edited::tracks(p)
        .flat_map(|(_, t)| t.compounds_held())
        .collect();
    (p.compounds.iter().chain(p.nested.iter()))
        .filter(|k| held.contains(k.id.as_str()))
        .map(|k| (k.id.as_str(), k.fps, k.frames, k.multicam))
        .collect()
}

fn closed_kept(a: &Project, b: &Project) -> bool {
    let was: HashMap<Of<'_>, Sheet<'_>> = edited::sheets(a)
        .filter_map(|(_, of, s)| Some((of?, s)))
        .collect();
    let same = |(_, of, s): (Held, Option<Of<'_>>, Sheet<'_>)| {
        of.and_then(|of| was.get(&of)).is_some_and(|w| {
            s.tracks.same(w.tracks)
                && s.marks == w.marks
                && kept(s.markers, w.markers)
                && kept(s.subtitles, w.subtitles)
        })
    };
    edited::sheets(b).skip(1).all(same)
}

fn kept<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    std::ptr::eq(a, b) || a == b
}

fn added_slice<'a, T: PartialEq>(was: &'a [T], now: &'a [T]) -> &'a [T] {
    let pre = was.iter().zip(now).take_while(|(a, b)| a == b).count();
    let suf = was[pre..]
        .iter()
        .rev()
        .zip(now[pre..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    &now[pre..now.len() - suf]
}

fn unique_new_ids(p: &Project, known: &HashSet<&str>, new_ids: &HashSet<&str>) -> bool {
    if new_ids.is_empty() {
        return true;
    }
    if new_ids.iter().any(|id| known.contains(id)) {
        return false;
    }
    let only = (new_ids.len() == 1)
        .then(|| new_ids.iter().next().copied())
        .flatten();
    let matches = |id: &str| match only {
        Some(target) => id == target,
        None => new_ids.contains(id),
    };
    let mut total: usize = new_ids.iter().map(|id| p.tracks.nos(id).count()).sum();
    total += p.tracks.count_clip_markers(new_ids);
    for t in p.tracks.iter() {
        total += new_ids
            .iter()
            .map(|id| t.head.transitions.count_id(id))
            .sum::<usize>();
    }
    total += p.markers.iter().filter(|k| matches(&k.id)).count();
    for t in &p.subtitles {
        total += t.cues.iter().filter(|c| matches(&c.id)).count();
    }
    total == new_ids.len()
}

fn edits_fit(before: &Project, p: &Project) -> bool {
    let mut v = Vec::new();
    let known = whole(p, &mut v);
    heads_tracks(p, &mut v);
    if !v.is_empty() || known.ids.iter().any(|id| p.tracks.find(id).is_some()) {
        return false;
    }
    let of = edited::sheets(p).next().and_then(|(_, of, _)| of);
    let Some((_, _, was)) = edited::sheets(before).find(|s| s.1 == of) else {
        return false;
    };
    let mut new_ids: HashSet<&str> = HashSet::new();
    for t in p.tracks.iter() {
        let was_t = was.tracks.iter().find(|wt| wt.head.id == t.head.id);
        let mut dup = false;
        match was_t {
            Some(wt) if t.head.transitions.same(&wt.head.transitions) => continue,
            Some(wt) => t
                .head
                .transitions
                .diff(&wt.head.transitions, |_, old, now| {
                    if let Some(x) = now
                        && old.is_none_or(|o| o.id != x.id)
                        && !new_ids.insert(x.id.as_str())
                    {
                        dup = true;
                    }
                }),
            None => {
                for x in &t.head.transitions {
                    if !new_ids.insert(x.id.as_str()) {
                        dup = true;
                        break;
                    }
                }
            }
        }
        if dup {
            return false;
        }
    }
    if !std::ptr::eq(was.markers, p.markers.as_slice()) {
        for k in added_slice(was.markers, &p.markers) {
            if !new_ids.insert(k.id.as_str()) {
                return false;
            }
        }
    }
    if !std::ptr::eq(was.subtitles, p.subtitles.as_slice()) {
        for (i, t) in p.subtitles.iter().enumerate() {
            subtitle_track_head(&p.subtitles, i, t, &mut v);
            if !v.is_empty() {
                return false;
            }
            if was
                .subtitles
                .get(i)
                .is_some_and(|w| std::ptr::eq(w.cues.as_slice(), t.cues.as_slice()))
            {
                continue;
            }
            subtitle_cues(t, &mut v);
            if !v.is_empty() {
                return false;
            }
            let wc = was.subtitles.get(i).map_or(&[][..], |w| w.cues.as_slice());
            for c in added_slice(wc, &t.cues) {
                if !new_ids.insert(c.id.as_str()) {
                    return false;
                }
            }
        }
    }
    if p.tracks.unmoved(was.tracks) {
        let mask = p.tracks.changed_columns(was.tracks);
        if mask.is_subset(ColMask::FLAGS) {
            return unique_new_ids(p, &known.ids, &new_ids);
        }
        if mask.is_subset(ColMask::FLAGS | ColMask::LABELS) {
            let mut last_color: Option<*const Option<String>> = None;
            let mut last_group: Option<*const Option<String>> = None;
            let bad = p.tracks.any_label_changed(was.tracks, |_, labels| {
                let c_ptr = std::ptr::from_ref(&*labels.color);
                if last_color != Some(c_ptr) {
                    if let Some(color) = labels.color.as_deref()
                        && crate::ops::check_clip_color(color).is_err()
                    {
                        return true;
                    }
                    last_color = Some(c_ptr);
                }
                let g_ptr = std::ptr::from_ref(&*labels.color_group);
                if last_group != Some(g_ptr) {
                    if let Some(group) = labels.color_group.as_deref()
                        && !known.groups.contains(group)
                    {
                        return true;
                    }
                    last_group = Some(g_ptr);
                }
                false
            });
            return !bad && unique_new_ids(p, &known.ids, &new_ids);
        }
    }
    let places: HashMap<&str, usize> = (p.tracks.iter().enumerate())
        .map(|(i, t)| (t.head.id.as_str(), i))
        .collect();
    let diff = p.tracks.diff(was.tracks);
    for e in diff.clips {
        let Some(now) = e.now else {
            continue;
        };
        let c = now.clip;
        let Some((i, row)) = places.get(now.track).and_then(|&i| {
            let row = p.tracks.at(i).row(now.layer)?;
            (now.at < row.len()).then_some((i, row))
        }) else {
            return false;
        };
        if !(row.is_disjoint() || apart(row, now.at)) || p.tracks.nos(c.id).count() != 1 {
            return false;
        }
        if e.was.is_none_or(|was| was.clip.id != c.id) && !new_ids.insert(c.id.as_str()) {
            return false;
        }
        if e.was.is_none_or(|was| was.clip.markers != c.markers) {
            for k in c.markers {
                if !new_ids.insert(k.id.as_str()) {
                    return false;
                }
            }
        }
        clip(p, (i, c), &known, &mut v);
        let held: Vec<&str> = e
            .was
            .map_or(Vec::new(), |was| was.clip.compound_refs().collect());
        if c.compound_refs().any(|id| !held.contains(&id)) || !v.is_empty() {
            return false;
        }
    }
    for run in diff.shifted {
        if run.new_span.0 < 0 || run.new_span.1 > vidcut_project::time::MOST_FRAMES {
            return false;
        }
        let Some(&i) = places.get(run.track) else {
            return false;
        };
        let Some(row) = p.tracks.at(i).row(run.layer) else {
            return false;
        };
        if !row.is_disjoint() {
            return false;
        }
    }
    unique_new_ids(p, &known.ids, &new_ids)
}

fn apart(row: Clips<'_>, at: usize) -> bool {
    let c = row.at(at);
    let last = at.checked_sub(1).and_then(|at| row.get(at));
    last.is_none_or(|l| l.end() <= c.start) && row.get(at + 1).is_none_or(|n| c.end() <= n.start)
}

fn clip(p: &Project, (i, c): (usize, ClipRef<'_>), known: &Known<'_>, v: &mut Vec<String>) {
    let t = p.tracks.at(i);
    sound_of_video(t, c, v);
    graded(p, &known.groups, (c, p.fps()), v);
    let own = values::clip(c);
    if !own.is_empty() {
        v.extend(own);
        return;
    }
    if c.start < 0 {
        v.push(format!("{}: starts before 0 ({})", c.id, c.start));
    }
    copies(p, ("clip", c.id), c.grades().map(|g| (g, p.fps())), v);
    if let Some(e) = crate::ops::picture::violation(p, i, c) {
        v.push(e);
    }
    if c.is_block() {
        let video = (c.is_generator() && !c.is_offline()) || t.kind == TrackKind::Video;
        if c.video != video {
            v.push(format!("{}: a block with no place on {}", c.id, t.id));
        }
        if c.title.is_some() && t.kind != TrackKind::Video {
            v.push(format!("{}: a title on audio track {}", c.id, t.id));
        }
        if c.adjustment && t.kind != TrackKind::Video {
            v.push(format!(
                "{}: an adjustment clip on audio track {}",
                c.id, t.id
            ));
        }
        let (lo, hi) = c.shown();
        if let Some(cid) = &c.compound {
            match p.compound(cid) {
                None => v.push(format!("{}: unknown compound {cid}", c.id)),
                Some(k) => {
                    let frames = p.compound_frames(k);
                    if lo < 0 || hi > frames {
                        v.push(format!(
                            "{}: source {lo}..{hi} outside its compound (0..{frames})",
                            c.id
                        ));
                    }
                }
            }
        }
        return;
    }
    match p.media(c.media) {
        None => v.push(format!("{}: unknown media {}", c.id, c.media)),
        Some(m) => {
            let lacks = lacks(p, m, c);
            v.extend(lacks.map(|what| format!("{}: {} {what}", c.id, m.id)));
            if !c.video && c.audio.is_none() {
                v.push(format!("{}: has neither video nor audio", c.id));
            }
        }
    }
    if t.kind == TrackKind::Audio && c.video {
        v.push(format!("{}: video clip on audio track {}", c.id, t.id));
    }
}

fn lacks(p: &Project, m: &Media, c: ClipRef<'_>) -> Option<String> {
    let outside = |(lo, hi): (i64, i64), have: std::ops::Range<i64>| {
        (lo < have.start || hi > have.end)
            .then(|| format!("has frames {}..{}, not {lo}..{hi}", have.start, have.end))
    };
    if c.video {
        if m.info.video.is_none() {
            return Some("has no picture".into());
        }
        if let Some(why) = outside(c.shown(), p.media_range(m, c)) {
            return Some(why);
        }
    }
    let a = c.audio.as_ref()?;
    if m.info.audio.is_empty() {
        return Some("has no sound".into());
    }
    if a.stream as usize >= m.info.audio.len() {
        return Some(format!("has no audio stream {}", a.stream + 1));
    }
    let held = u32::from(m.info.stream_channels(a.stream));
    if let Some(ch) = a.channels.iter().find(|&&ch| ch >= held) {
        return Some(format!(
            "has no channel {} in audio stream {}",
            ch + 1,
            a.stream + 1
        ));
    }
    let (s, e) = c.heard().sound_span().unwrap_or((0.0, 1.0));
    let span = ((s + 1e-6).floor() as i64, (e - 1e-6).ceil() as i64);
    outside(span, 0..p.media_limit(m))
}

pub fn lacking(p: &Project, media: &str) -> Option<String> {
    let first = |p: &Project| {
        let m = p.media(media)?;
        let mut users = p.tracks.every_clip().filter(|c| c.media == media);
        let (c, what) = users.find_map(|c| Some((c, lacks(p, m, c)?)))?;
        Some(format!("{what}, and {} on {} uses it", c.id, p.open_name()))
    };
    let mut found = first(p);
    edited::each_closed(p, |_, q| found = found.take().or_else(|| first(q)));
    found
}

fn whole<'a>(p: &'a Project, v: &mut Vec<String>) -> Known<'a> {
    let mut ids = HashSet::new();
    let layers = &p.settings.node_stack_layers;
    let most = lookup::grade::NODE_STACK_LAYERS;
    if layers.is_empty() || layers.len() > most || layers.iter().any(|n| n.trim().is_empty()) {
        v.push(format!(
            "the project needs 1 to {most} named node stack layers"
        ));
    }
    if p.settings.apply_keys == vidcut_project::model::ApplyKeys::CurrentFrame {
        v.push("apply_keys is `none`, `source_timecode` or `start_frames`".into());
    }
    let preserved = lookup::grade::PRESERVED_NODES;
    if p.settings.preserve_nodes > preserved {
        v.push(format!("preserve_nodes is from 0 to {preserved}"));
    }
    let names = &p.settings.version_names;
    if names.len() > lookup::grade_versions::VERSION_NAMES {
        v.push(format!("{} version names", names.len()));
    }
    if names.iter().any(|n| n.is_empty() || n.trim() != n) {
        v.push("a version name is empty or has spaces at its ends".into());
    }
    for m in &p.media {
        if !ids.insert(m.id.as_str()) {
            v.push(format!("duplicate id {}", m.id));
        }
        if let Some(why) = crate::ops::grade_versions::store_problem(&m.remote_versions) {
            v.push(format!("{}: {why}", m.id));
        }
    }
    for g in &p.groups {
        if !ids.insert(g.id.as_str()) {
            v.push(format!("duplicate id {}", g.id));
        }
        if !g.bin.is_empty() && !p.bins.contains(&g.bin) {
            v.push(format!("group {} is in unknown bin {:?}", g.id, g.bin));
        }
        let mut held = HashSet::new();
        for c in g.clips() {
            if p.media(&c.media).is_none() {
                v.push(format!("group {} uses unknown media {}", g.id, c.media));
            }
            if !held.insert(c.media.as_str()) {
                v.push(format!("group {} holds {} twice", g.id, c.media));
            }
            if c.head < 0 || c.tail < 0 {
                v.push(format!(
                    "group {} gives {} a negative head or tail",
                    g.id, c.media
                ));
            }
        }
        for media in &g.dropped {
            if p.media(media).is_none() {
                v.push(format!("group {} drops unknown media {media}", g.id));
            }
            if held.contains(media.as_str()) {
                v.push(format!("group {} holds and drops {media}", g.id));
            }
        }
    }
    for m in &p.media {
        if !m.bin.is_empty() && !p.bins.contains(&m.bin) {
            v.push(format!("{} is in unknown bin {:?}", m.id, m.bin));
        }
    }
    for m in &p.media {
        let of = m.matte.as_ref().and_then(|x| x.of.as_deref());
        if let Some(of) = of
            && p.media(of).is_none_or(|x| x.matte.is_some())
        {
            v.push(format!(
                "{} is a clip matte of {of}, which is no clip",
                m.id
            ));
        }
        if let Some(s) = m.subclip
            && (s.start < 0 || s.end <= s.start)
        {
            v.push(format!("{} is an empty subclip", m.id));
        }
    }
    for k in p.media.iter().flat_map(|m| &m.markers) {
        if !ids.insert(k.id.as_str()) {
            v.push(format!("duplicate id {}", k.id));
        }
    }
    for (person, color) in &p.speakers.colors {
        if let Err(e) = lookup::subtitles::checked_color(Some(color), "person's") {
            v.push(format!("{person}: {}", e.message));
        }
    }
    if let (Some(i), Some(o)) = (p.tape_marks.mark_in, p.tape_marks.mark_out)
        && i >= o
    {
        v.push(format!("tape In {i} is not before Out {o}"));
    }
    compounds(p, v);
    timelines(p, v);
    stills(p, v);
    color_groups(p, v);
    shared(p, v);
    let groups = p.color_groups.iter().map(|g| g.id.as_str()).collect();
    Known { ids, groups }
}

fn heads_tracks(p: &Project, v: &mut Vec<String>) {
    let mut seen_tracks = HashSet::new();
    let buses = p.buses();
    for b in buses.iter() {
        if let Some(d) = &b.dynamics
            && let Err(e) = vidcut_project::dynamics::checked_bus_source(
                p,
                &buses,
                &b.id(),
                d.sidechain.source.as_deref(),
            )
        {
            v.push(format!("bus {}: {}", b.id(), e.message));
        }
    }
    for (i, t) in p.tracks.iter().enumerate() {
        if !seen_tracks.insert(t.head.id.as_str()) {
            v.push(format!("duplicate track {}", t.id));
        }
        let expected_prefix = match t.kind {
            TrackKind::Video => 'V',
            TrackKind::Audio => 'A',
        };
        if !t.id.starts_with(expected_prefix) {
            v.push(format!("track {} has kind {:?}", t.id, t.kind));
        }
        if i > 0 && t.kind == TrackKind::Video && p.tracks.at(i - 1).kind == TrackKind::Audio {
            v.push(format!("video track {} after audio tracks", t.id));
        }
        sound_on_video(t, v);
        if t.kind == TrackKind::Audio
            && p.compound_path.is_empty()
            && let Some(why) = crate::ops::buses::outputs_problem(&buses, &t.outputs, None)
        {
            v.push(format!("track {}: {why}", t.id));
        }
        if t.kind == TrackKind::Audio
            && p.compound_path.is_empty()
            && let Some(why) = crate::ops::buses::sends_problem(&buses, t.head)
        {
            v.push(format!("track {}: {why}", t.id));
        }
        if let Some(vca) = &t.vca
            && vidcut_project::model::Vca::position(p.vcas(), vca).is_none()
        {
            v.push(format!(
                "track {} is on {vca}, which the timeline does not have",
                t.id
            ));
        }
        v.extend(values::track(t));
        if let Some(d) = &t.duck
            && let Err(e) = vidcut_project::duck::checked(p, &t.id, d)
        {
            v.push(format!("track {}: {}", t.id, e.message));
        }
        if let Some(d) = &t.dynamics
            && let Err(e) =
                vidcut_project::dynamics::checked_source(p, &t.id, d.sidechain.source.as_deref())
        {
            v.push(format!("track {}: {}", t.id, e.message));
        }
        if !t.layers.is_empty() && t.kind != TrackKind::Audio {
            v.push(format!("video track {} has layers", t.id));
        }
    }
    for (kind, prefix) in [(TrackKind::Video, 'V'), (TrackKind::Audio, 'A')] {
        for (n, i) in p.tracks_of(kind).into_iter().enumerate() {
            let want = format!("{prefix}{}", n + 1);
            if p.tracks.at(i).id != want {
                v.push(format!("track {} should be {want}", p.tracks.at(i).id));
            }
        }
    }
    if p.compound_path.is_empty() && p.track("V1").is_none() {
        v.push("no track V1".into());
    }
    if let (Some(i), Some(o)) = (p.marks.mark_in, p.marks.mark_out)
        && i >= o
    {
        v.push(format!("timeline In {i} is not before Out {o}"));
    }
}

fn subtitle_track_head(
    subtitles: &[vidcut_project::model::SubtitleTrack],
    i: usize,
    t: &vidcut_project::model::SubtitleTrack,
    v: &mut Vec<String>,
) {
    if t.id != format!("S{}", i + 1) {
        v.push(format!("subtitle track {} in place {}", t.id, i + 1));
    }
    if subtitles[..i].iter().any(|o| o.shown) && t.shown {
        v.push(format!("{} is shown with another subtitle track", t.id));
    }
    if let Err(e) = lookup::subtitles::checked_style(&t.style) {
        v.push(format!("{}: {}", t.id, e.message));
    }
}

fn subtitle_cues(t: &vidcut_project::model::SubtitleTrack, v: &mut Vec<String>) {
    let mut prev = None;
    for c in &t.cues {
        v.extend(values::cue(c));
        if c.start < 0 {
            v.push(format!("{}: starts before 0 ({})", c.id, c.start));
        }
        if prev.is_some_and(|s| c.start < s) {
            v.push(format!("{}: out of order on {}", c.id, t.id));
        }
        prev = Some(c.start);
    }
}

fn heads<'a>(p: &'a Project, names: &mut Names<'a, '_>, v: &mut Vec<String>) {
    heads_tracks(p, v);
    for t in p.tracks.iter() {
        for x in &t.head.transitions {
            names.add(&x.id, v);
        }
    }
    for k in &p.markers {
        names.add(&k.id, v);
    }
    for (i, t) in p.subtitles.iter().enumerate() {
        subtitle_track_head(&p.subtitles, i, t, v);
        for c in &t.cues {
            names.add(&c.id, v);
        }
        subtitle_cues(t, v);
    }
}

fn color_groups(p: &Project, v: &mut Vec<String>) {
    let mut ids = HashSet::new();
    for g in &p.color_groups {
        if !ids.insert(g.id.as_str()) {
            v.push(format!("duplicate color group {}", g.id));
        }
        let n = g.id.strip_prefix("cg").and_then(|n| n.parse::<u64>().ok());
        if n.is_none_or(|n| n == 0 || n >= p.next_id.color_group) {
            v.push(format!(
                "color group id {} is not cg1 to cg{}",
                g.id,
                p.next_id.color_group.saturating_sub(1)
            ));
        }
        if g.name.trim().is_empty() {
            v.push(format!("color group {} has no name", g.id));
        }
        if let Some(why) = crate::ops::group_versions::problem(g) {
            v.push(format!("color group {}: {why}", g.id));
        }
        let stored = (g.versions.iter().flat_map(|x| &x.list))
            .flat_map(|x| [("Pre-Clip", &x.pre), ("Post-Clip", &x.post)]);
        for (which, grade) in [("Pre-Clip", &g.pre), ("Post-Clip", &g.post)]
            .into_iter()
            .chain(stored)
        {
            let Some(grade) = grade.as_ref().map(Copied::raw) else {
                continue;
            };
            if let Err(e) = crate::ops::grade::checked(grade) {
                v.push(format!("the {which} grade of {}: {}", g.id, e.message));
            }
            if grade.is_masked() || !grade.layers.is_empty() || !grade.kept_layers.is_empty() {
                v.push(format!(
                    "the {which} grade of {} has layers or a Magic Mask",
                    g.id
                ));
            }
            if grade.alpha.is_some() {
                v.push(format!("the {which} grade of {} has an Alpha Output", g.id));
            }
            if grade.every_node().any(|d| !d.keys.is_empty()) {
                v.push(format!("the {which} grade of {} has keyframes", g.id));
            }
        }
    }
}

fn graded(
    p: &Project,
    groups: &HashSet<&str>,
    (c, fps): (ClipRef<'_>, Rational),
    v: &mut Vec<String>,
) {
    let group = c.color_group.as_deref();
    if let Some(g) = group.filter(|g| !groups.contains(g)) {
        v.push(format!("{} is in unknown color group {g}", c.id));
    }
    let picture = c.picture.as_ref();
    if picture.is_some_and(|x| x.pre_clip_grade.is_some()) {
        v.push(format!("{} has a Pre-Clip grade of its own", c.id));
    }
    let versions = c.versions.as_ref();
    if let Some(why) = versions.and_then(|x| crate::ops::grade_versions::problem(p, (c, fps), x)) {
        v.push(format!("{}: {why}", c.id));
    }
    v.extend(crate::ops::takes::problem(p, c));
}

fn albums(p: &Project, v: &mut Vec<String>) {
    if p.albums.is_empty() {
        v.push("the Gallery has no album".into());
    }
    let mut ids = HashSet::new();
    for a in &p.albums {
        if !ids.insert(a.id.as_str()) {
            v.push(format!("duplicate album {}", a.id));
        }
        let n = a.id.strip_prefix('a').and_then(|n| n.parse::<u64>().ok());
        if n.is_none_or(|n| n == 0 || n >= p.next_id.album) {
            v.push(format!(
                "album id {} is not a1 to a{}",
                a.id,
                p.next_id.album.saturating_sub(1)
            ));
        }
        if a.name.trim().is_empty() {
            v.push(format!("album {} has no name", a.id));
        }
    }
}

fn stills(p: &Project, v: &mut Vec<String>) {
    albums(p, v);
    let mut ids = HashSet::new();
    for s in &p.stills {
        if !ids.insert(s.id.as_str()) {
            v.push(format!("duplicate still {}", s.id));
        }
        if p.album(&s.album).is_none() {
            v.push(format!("still {} is in unknown album {}", s.id, s.album));
        }
        let n = s.id.strip_prefix('s').and_then(|n| n.parse::<u64>().ok());
        if n.is_none_or(|n| n == 0 || n >= p.next_id.still) {
            v.push(format!(
                "still id {} is not s1 to s{}",
                s.id,
                p.next_id.still.saturating_sub(1)
            ));
        }
        if s.track == 0 || s.shot == 0 {
            v.push(format!("still {} has a track or a shot of 0", s.id));
        }
        let name = format!("still {}", s.id);
        held(v, &name, &s.picture, s.grab.raw());
    }
    let mut slots = HashSet::new();
    for m in &p.memories {
        if !m.slot.is_ascii_uppercase() || !slots.insert(m.slot) {
            v.push(format!("memory {} is not one slot from A to Z", m.slot));
        }
        let name = format!("memory {}", m.slot);
        held(v, &name, &m.picture, m.grab.raw());
    }
}

fn held(v: &mut Vec<String>, name: &str, picture: &str, grab: &Grab) {
    let Grab {
        layers,
        source: f,
        grade,
        timeline_grade,
        ..
    } = grab;
    let named = Path::new(picture).file_name() == Some(OsStr::new(picture));
    if picture.is_empty() || !named {
        v.push(format!("{name} has no file name: {picture:?}"));
    }
    if *layers == 0 {
        v.push(format!("{name} has 0 node stack layers"));
    }
    if !(f.first <= f.at && f.at <= f.last && f.origin.is_finite()) {
        v.push(format!(
            "{name}: its frame {} is not in its clip, {} to {}",
            f.at, f.first, f.last
        ));
    }
    for (which, g) in [("clip", grade), ("timeline", timeline_grade)] {
        if let Some(Err(e)) = g.as_ref().map(crate::ops::grade::checked) {
            v.push(format!("the {which} grade of {name}: {}", e.message));
        }
    }
    if (timeline_grade.as_ref())
        .is_some_and(|g| g.is_masked() || !g.layers.is_empty() || !g.kept_layers.is_empty())
    {
        v.push(format!(
            "the timeline grade of {name} has layers or a Magic Mask"
        ));
    }
    if timeline_grade.as_ref().is_some_and(|g| g.alpha.is_some()) {
        v.push(format!("the timeline grade of {name} has an Alpha Output"));
    }
}

fn shared(p: &Project, v: &mut Vec<String>) {
    let mut numbers = HashSet::new();
    for s in &p.shared_nodes {
        if !numbers.insert(s.number) {
            v.push(format!("duplicate shared node {}", s.number));
        }
        if s.number == 0 || s.number >= p.next_id.shared {
            v.push(format!(
                "shared node {} is not 1 to {}",
                s.number,
                p.next_id.shared.saturating_sub(1)
            ));
        }
        let node = s.node.raw();
        if node.tool.is_mixer() || *node != node.shared_part() {
            v.push(format!("shared node {} is not a lone corrector", s.number));
        }
        if node.label.is_empty() {
            v.push(format!("shared node {} has no label", s.number));
        }
        let same = |o: &SharedNode| o.number < s.number && o.node.raw().label == node.label;
        if p.shared_nodes.iter().any(same) {
            v.push(format!("shared node {} has the label of another", s.number));
        }
    }
    for g in &p.color_groups {
        copies(
            p,
            ("color group", &g.id),
            g.grades().map(|x| (x.raw(), x.fps())),
            v,
        );
    }
    for t in &p.timelines {
        let fps = t.own.map_or(p.settings.fps, |o| o.fps);
        let grades = t.grade.iter().map(|g| (g, fps));
        copies(p, ("timeline", &t.id), grades, v);
    }
    for m in &p.media {
        let versions = m.remote_versions.iter();
        let grades = versions.filter_map(|x| Some((x.raw().grade.as_ref()?, x.fps())));
        copies(p, ("media", &m.id), grades, v);
    }
}

fn copies<'a>(
    p: &Project,
    (kind, id): (&str, &str),
    grades: impl Iterator<Item = (&'a Grade, Rational)>,
    v: &mut Vec<String>,
) {
    for (d, fps) in grades.flat_map(|(g, fps)| g.every_node().map(move |d| (d, fps))) {
        let Some(n) = d.shared else { continue };
        match p.shared_nodes.iter().find(|s| s.number == n) {
            None => v.push(format!("{kind} {id} has a copy of no shared node {n}")),
            Some(s) if *vidcut_project::grade::shared_part(s, fps) != d.shared_part() => {
                v.push(format!("{kind} {id} has an old copy of shared node {n}"));
            }
            Some(_) => {}
        }
    }
}

fn timelines(p: &Project, v: &mut Vec<String>) {
    let mut ids = HashSet::new();
    for t in &p.timelines {
        if !ids.insert(t.id.as_str()) {
            v.push(format!("duplicate timeline {}", t.id));
        }
        let n = t.id.strip_prefix('t').and_then(|n| n.parse::<u64>().ok());
        if n.is_none_or(|n| n == 0 || n >= p.next_id.timeline) {
            v.push(format!(
                "timeline id {} is not t1 to t{}",
                t.id,
                p.next_id.timeline.saturating_sub(1)
            ));
        }
        if !t.bin.is_empty() && !p.bins.contains(&t.bin) {
            v.push(format!("timeline {} is in unknown bin {:?}", t.id, t.bin));
        }
        if t.name.trim().is_empty() {
            v.push(format!("timeline {} has no name", t.id));
        }
        if t.start_tc < 0 {
            v.push(format!("timeline {} starts before 00:00:00:00", t.id));
        }
        if let Some(why) = t.buses.as_deref().and_then(crate::ops::buses::problem) {
            v.push(format!("timeline {}: {why}", t.id));
        }
        let buses = t
            .buses
            .clone()
            .unwrap_or_else(|| vec![vidcut_project::model::Bus::first()]);
        if let Some(why) = crate::ops::vcas::problem(&t.vcas, &buses) {
            v.push(format!("timeline {}: {why}", t.id));
        }
        let tl_tracks = if p.checked_out_timeline() == Some(t.id.as_str()) {
            &p.tracks
        } else {
            &t.tracks
        };
        if let Some(why) =
            crate::ops::buses::monitor_problem(&buses, tl_tracks, t.monitor.as_deref())
        {
            v.push(format!("timeline {}: {why}", t.id));
        }
        if let Some(Err(e)) = t.grade.as_ref().map(crate::ops::grade::checked) {
            v.push(format!("timeline {}: {}", t.id, e.message));
        }
        if (t.grade.as_ref()).is_some_and(vidcut_project::model::Grade::is_masked) {
            v.push(format!("the grade of timeline {} has a Magic Mask", t.id));
        }
        if (t.grade.as_ref()).is_some_and(|g| g.alpha.is_some()) {
            v.push(format!(
                "the grade of timeline {} has an Alpha Output",
                t.id
            ));
        }
        if (t.grade.as_ref()).is_some_and(|g| !g.layers.is_empty() || !g.kept_layers.is_empty()) {
            v.push(format!(
                "the grade of timeline {} has node stack layers",
                t.id
            ));
        }
        if let Some(o) = t.own {
            if o.drop_frame && !o.fps.has_drop_frame() {
                v.push(format!("timeline {} counts drop-frame at {}", t.id, o.fps));
            }
            if vidcut_project::model::timeline_size(o.width, o.height) != (o.width, o.height) {
                v.push(format!("timeline {} is {}x{}", t.id, o.width, o.height));
            }
        }
        if let Some(r) = &t.offline_ref
            && p.media(&r.media).is_none()
        {
            v.push(format!(
                "timeline {} offline reference uses unknown media {}",
                t.id, r.media
            ));
        }
    }
    let mut recent: Vec<&str> = p.recent.iter().map(String::as_str).collect();
    recent.sort_unstable();
    let mut all: Vec<&str> = ids.into_iter().collect();
    all.sort_unstable();
    if recent != all {
        v.push("the recent timelines are not the timelines".into());
    }
    if !p.compound_path.is_empty() && !p.subtitles.is_empty() {
        v.push("an open compound clip holds subtitles".into());
    }
    if p.compound_path.is_empty() {
        if let Some(t) = p.timeline()
            && !(t.tracks.is_empty()
                && t.marks.is_empty()
                && t.markers.is_empty()
                && t.subtitles.is_empty())
        {
            v.push(format!("open timeline {} holds its own tracks", t.id));
        }
        return;
    }
    if let Some(oc) = p.compound_path.last()
        && let Some(k) = p.compound(&oc.compound)
        && !(k.tracks.is_empty() && k.marks.is_empty() && k.markers.is_empty())
    {
        v.push(format!("open compound {} holds its own tracks", k.name));
    }
    let mut open_seen = HashSet::new();
    for (i, oc) in p.compound_path.iter().enumerate() {
        if !open_seen.insert(oc.compound.as_str()) {
            v.push(format!("open compound {} is in path twice", oc.compound));
        }
        let Some(k) = p.compound(&oc.compound) else {
            v.push(format!("open compound {i} has unknown id {}", oc.compound));
            continue;
        };
        if k.name.trim().is_empty() {
            v.push(format!("open compound {i} has no name"));
        }
        match &oc.target {
            vidcut_project::model::CompoundTarget::Pooled { compound } => {
                if i != 0 || compound != &oc.compound || p.pooled_compound(compound).is_none() {
                    v.push(format!("open compound targets missing pooled {compound}"));
                }
            }
            vidcut_project::model::CompoundTarget::Clip { clip } => {
                let tracks: Option<&vidcut_project::model::Tracks> = if i == 0 {
                    p.timeline().map(|t| &t.tracks)
                } else {
                    p.compound(&p.compound_path[i - 1].compound)
                        .map(|pk| &pk.tracks)
                };
                let opens = |x: ClipRef<'_>| x.compound.as_deref() == Some(oc.compound.as_str());
                let ok = tracks.and_then(|ts| ts.clip(clip)).is_some_and(opens);
                if !ok {
                    v.push(format!("open compound targets missing clip {clip}"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::model::{Settings, Track, block_clip};

    #[test]
    fn edits_fit_rejects_shifted_clips_past_most_frames() {
        let mut before = Project::new(Settings::default());
        before.tracks = vec![Track {
            clips: vec![block_clip("c0".into(), (0, 10), None, None, true)].into(),
            ..Track::new("V1", TrackKind::Video)
        }]
        .into();
        let mut after = before.clone();
        after
            .tracks
            .clips_mut(0)
            .shift_range(0..1, vidcut_project::time::MOST_FRAMES + 5);
        assert!(!edits_fit(&before, &after));
    }

    #[test]
    fn after_edit_rejects_duplicate_ids_in_transitions_markers_cues_and_clips() {
        use vidcut_project::model::{Cue, Kept, Marker, SubtitleTrack, Transition};
        let mut base = Project::new(Settings::default());
        let mut c0 = block_clip("c0".into(), (0, 30), None, None, true);
        c0.markers.push(Marker {
            id: "mk1".into(),
            at: 5,
            ..Marker::default()
        });
        let c1 = block_clip("c1".into(), (30, 30), None, None, true);
        let mut t1 = Track::new("V1", TrackKind::Video);
        t1.clips = vec![c0, c1].into();
        t1.transitions.push(Transition {
            id: "x1".into(),
            from: Some("c0".into()),
            to: Some("c1".into()),
            before: 5,
            after: 5,
            otio: Kept::default(),
        });
        let mut t2 = Track::new("V2", TrackKind::Video);
        t2.clips = vec![block_clip("c2".into(), (0, 20), None, None, true)].into();
        base.tracks = vec![t1, t2].into();
        base.markers.push(Marker {
            id: "tm1".into(),
            at: 10,
            ..Marker::default()
        });
        base.subtitles = vec![SubtitleTrack {
            id: "S1".into(),
            cues: vec![Cue {
                id: "q1".into(),
                start: 0,
                duration: 10,
                text: "a".into(),
                ..Cue::default()
            }]
            .into(),
            ..SubtitleTrack::default()
        }]
        .into();

        let mut dup_x = base.clone();
        dup_x.tracks.track_mut(1).transitions.push(Transition {
            id: "x1".into(),
            from: Some("c2".into()),
            to: None,
            before: 4,
            after: 0,
            otio: Kept::default(),
        });
        assert!(!edits_fit(&base, &dup_x));
        assert!(!after_edit(&base, &dup_x).is_empty());

        let mut dup_m = base.clone();
        dup_m.markers.push(Marker {
            id: "mk1".into(),
            at: 20,
            ..Marker::default()
        });
        assert!(!edits_fit(&base, &dup_m));
        assert!(!after_edit(&base, &dup_m).is_empty());

        let mut dup_q = base.clone();
        dup_q.subtitles[0].cues.push(Cue {
            id: "q1".into(),
            start: 10,
            duration: 10,
            text: "b".into(),
            ..Cue::default()
        });
        assert!(!edits_fit(&base, &dup_q));
        assert!(!after_edit(&base, &dup_q).is_empty());

        let mut dup_cm = base.clone();
        dup_cm.tracks.clip_mut(1, 0).markers.push(Marker {
            id: "tm1".into(),
            at: 2,
            ..Marker::default()
        });
        assert!(!edits_fit(&base, &dup_cm));
        assert!(!after_edit(&base, &dup_cm).is_empty());
    }

    #[test]
    fn same_ground_holds_after_nesting_synced_on_timeline_edit() {
        let mut before = Project::new(Settings::default());
        let tl = before.new_timeline("Timeline 1".into(), String::new());
        before.add_timeline(tl);
        let mut t1 = Track::new("V1", TrackKind::Video);
        t1.clips = vec![block_clip("c0".into(), (0, 30), None, None, true)].into();
        before.tracks = vec![t1].into();
        before.next_id.clip = 2;
        vidcut_project::nesting::synced(&mut before);
        let mut after = before.clone();
        after.tracks.clip_mut(0, 0).enabled = false;
        vidcut_project::nesting::synced(&mut after);
        assert_ne!(before.nested, after.nested);
        assert!(same_ground(&before, &after));
        assert!(edits_fit(&before, &after));
    }
}
