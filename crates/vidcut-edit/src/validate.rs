use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::Path;
use vidcut_project::model::{MediaId, SheetId, Timed, TimelineId};

use crate::values;
use vidcut_project::edited::{self, Held, Of};
use vidcut_project::fader::{GAIN, PAN};
use vidcut_project::lookup;
use vidcut_project::model::{
    Canvas, Clip, ClipAudio, ClipId, Clips, ColorGroupId, Contents, Copied, CueId, Draft, Edited,
    Grab, Grade, MarkerId, Media, Project, SharedNode, SubtitleTrack, Timeline, TrackId, TrackKind,
    TrackView, TransitionId,
};
use vidcut_project::nesting;
use vidcut_project::shared::SharedVec;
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
        v.push(format!("video track {} has a sound setting", t.place()));
    }
}

fn sound_of_video(t: TrackView<'_>, c: &Clip, v: &mut Vec<String>) {
    if t.kind == TrackKind::Video && (c.audio.is_some() || !c.video) {
        v.push(format!(
            "{}: a clip on video track {} has sound or no picture",
            c.id,
            t.place()
        ));
    }
}

pub(crate) fn sound_problems(c: &Clip, a: &ClipAudio) -> Vec<String> {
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
        if !ids.insert(k.id) {
            v.push(format!("duplicate compound {}", k.id));
        }
        if p.find_timeline(k.id).is_some() {
            v.push(format!("compound {} has the id of a timeline", k.id));
        }
        if !(1..p.next_id.timeline).contains(&k.id.number()) {
            v.push(format!(
                "compound id {} is not t1 to t{}",
                k.id,
                p.next_id.timeline.saturating_sub(1)
            ));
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
    let mut state: HashMap<TimelineId, u8> = HashMap::new();
    let ids = (p.compounds.iter().map(|k| k.id)).chain(p.timelines.iter().map(|t| t.id));
    for id in ids {
        compound_cycle(p, id, &mut state, v);
    }
}

fn compound_cycle(
    p: &Project,
    cid: TimelineId,
    state: &mut HashMap<TimelineId, u8>,
    v: &mut Vec<String>,
) {
    match state.get(&cid).copied() {
        Some(1) => {
            v.push(format!("compound {cid} holds itself"));
            return;
        }
        Some(_) => return,
        None => {}
    }
    state.insert(cid, 1);
    if let Some(k) = p.played(cid) {
        for inner in k.contents().tracks.compounds_held() {
            compound_cycle(p, inner, state, v);
        }
    }
    state.insert(cid, 2);
}

struct Known {
    markers: HashSet<MarkerId>,
    groups: HashSet<ColorGroupId>,
}

struct Names<'k> {
    known: &'k HashSet<MarkerId>,
    markers: HashSet<MarkerId>,
    transitions: HashSet<TransitionId>,
    cues: HashSet<CueId>,
    clips: HashSet<ClipId>,
}

impl<'k> Names<'k> {
    fn besides(known: &'k HashSet<MarkerId>) -> Self {
        Self {
            known,
            markers: HashSet::new(),
            transitions: HashSet::new(),
            cues: HashSet::new(),
            clips: HashSet::new(),
        }
    }

    fn marker(&mut self, id: MarkerId, v: &mut Vec<String>) {
        if self.known.contains(&id) || !self.markers.insert(id) {
            v.push(format!("duplicate id {id}"));
        }
    }

    fn transition(&mut self, id: TransitionId, v: &mut Vec<String>) {
        if !self.transitions.insert(id) {
            v.push(format!("duplicate id {id}"));
        }
    }

    fn cue(&mut self, id: CueId, v: &mut Vec<String>) {
        if !self.cues.insert(id) {
            v.push(format!("duplicate id {id}"));
        }
    }

    fn clip(&mut self, c: &Clip, v: &mut Vec<String>) {
        if !self.clips.insert(c.id) {
            v.push(format!("duplicate id {}", c.id));
        }
        for k in &c.markers {
            self.marker(k.id, v);
        }
    }
}

pub fn violations(p: &Project, sheet_id: &SheetId) -> Vec<String> {
    let mut v = Vec::new();
    let known = whole(p, &mut v);
    cycles(p, &mut v);
    sheet(p, sheet_id, Names::besides(&known.markers), &known, &mut v);
    let renamed_to_open = HashSet::new();
    edited::each_closed(p, sheet_id, |q, sheet_id| {
        let (names, name) = match sheet_id {
            SheetId::Draft => (&known.markers, "draft".to_string()),
            SheetId::Timeline(id) => (&known.markers, id.to_string()),
            SheetId::Compound(id) => (&renamed_to_open, id.to_string()),
        };
        let mut inside = Vec::new();
        sheet(q, sheet_id, Names::besides(names), &known, &mut inside);
        v.extend(inside.into_iter().map(|e| format!("{name}: {e}")));
    });
    v
}

fn sheet(
    p: &Project,
    sheet_id: &SheetId,
    mut names: Names<'_>,
    known: &Known,
    v: &mut Vec<String>,
) {
    heads(p, sheet_id, v);
    lists(p, sheet_id, &mut names, v);
    for (i, t) in p.tracks(sheet_id).iter().enumerate() {
        for (layer, row) in t.rows().enumerate() {
            if layer > 0 && row.is_empty() {
                v.push(format!("an empty layer on {}", t.place()));
            }
            let mut end: Option<i64> = None;
            for c in &row {
                names.clip(&c, v);
                if end.is_some_and(|e| c.start < e) {
                    v.push(format!(
                        "{} overlaps the previous clip on {}",
                        c.id,
                        t.place()
                    ));
                }
                end = Some(c.end());
                clip(p, sheet_id, (i, c), None, known, v);
            }
        }
    }
}

pub fn after_edit(before: &Project, sheet_id: &SheetId, p: &Project) -> Vec<String> {
    if !(same_ground(before, sheet_id, p) && edits_fit(before, sheet_id, p)) {
        return violations(p, sheet_id);
    }
    debug_assert_eq!(violations(p, sheet_id), Vec::<String>::new());
    Vec::new()
}

pub fn same_ground(a: &Project, sheet_id: &SheetId, b: &Project) -> bool {
    let own = |p: &Project| -> Vec<(TimelineId, Option<Canvas>, Rational, bool)> {
        let own = |t: &Timeline| (t.id, t.own, t.sheet.fps, t.sheet.drop_frame);
        p.timelines.iter().map(own).collect()
    };
    a.open_sheet() == *sheet_id
        && b.open_sheet() == *sheet_id
        && a.media.same(&b.media)
        && a.settings == b.settings
        && a.bins == b.bins
        && a.color_groups == b.color_groups
        && a.shared_nodes == b.shared_nodes
        && own(a) == own(b)
        && lengths(a) == lengths(b)
        && closed_kept(a, b, sheet_id)
}

fn lengths(p: &Project) -> Vec<(TimelineId, Rational, i64, bool)> {
    let held: HashSet<TimelineId> = edited::tracks(p)
        .flat_map(|(_, t)| t.compounds_held())
        .collect();
    let compounds = (p.compounds.iter()).map(|k| (k.id, k.sheet.fps, k.frames, k.multicam));
    let ends = nesting::lengths(p);
    let timelines = (p.timelines.iter()).map(|t| (t.id, t.sheet.fps, ends[&t.id].0, false));
    (compounds.chain(timelines))
        .filter(|(id, ..)| held.contains(id))
        .collect()
}

fn closed_kept(a: &Project, b: &Project, sheet_id: &SheetId) -> bool {
    let was: HashMap<Option<Of>, Contents<'_>> =
        edited::contents(a).map(|(_, of, s)| (of, s)).collect();
    let open = sheet_id.of();
    let same = |(_, of, s): (Held, Option<Of>, Contents<'_>)| {
        was.get(&of).is_some_and(|w| {
            s.tracks.same(w.tracks)
                && s.marks == w.marks
                && kept(s.markers, w.markers)
                && kept(s.subtitles, w.subtitles)
        })
    };
    edited::contents(b)
        .filter(|(_, of, _)| *of != open)
        .all(same)
}

fn kept<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    std::ptr::eq(a, b) || a == b
}

fn edits_fit(before: &Project, sheet_id: &SheetId, p: &Project) -> bool {
    let mut v = Vec::new();
    let known = whole(p, &mut v);
    heads(p, sheet_id, &mut v);
    if !v.is_empty() {
        return false;
    }
    let of = sheet_id.of();
    let Some((_, _, was)) = edited::contents(before).find(|s| s.1 == of) else {
        return false;
    };
    let places: HashMap<TrackId, usize> = (p.tracks(sheet_id).iter().enumerate())
        .map(|(i, t)| (t.id, i))
        .collect();
    let edited = p.tracks(sheet_id).edited(was.tracks);
    let names_of = |c: &'_ Clip, id: MarkerId| c.markers.iter().any(|k| k.id == id);
    let mut names = Names::besides(&known.markers);
    let named = |e: &Edited<'_>| {
        let Some(now) = e.now.map(|x| x.clip.clip) else {
            return false;
        };
        let was = e.was.map(|x| x.clip.clip);
        let marked = |was: &Clip| now.markers.iter().any(|k| !names_of(was, k.id));
        was.is_none_or(|was| was.id != now.id || marked(was))
    };
    if !same_lists(before, sheet_id, p) || edited.iter().any(named) {
        lists(p, sheet_id, &mut names, &mut v);
        if !v.is_empty() {
            return false;
        }
    }
    let mut new_markers = HashSet::new();
    for e in edited {
        let Some(now) = e.now else {
            continue;
        };
        let c = now.clip;
        let Some((i, row, at)) = places.get(&now.track).and_then(|&i| {
            let row = p.tracks(sheet_id).at(i).row(now.layer)?;
            Some((i, row, row.position_of(c)?))
        }) else {
            return false;
        };
        if !apart(row, at) || p.tracks(sheet_id).nos(c.id).count() != 1 {
            return false;
        }
        names.clip(&c, &mut v);
        let old = e.was.map_or(&[][..], |was| &was.clip.clip.markers);
        let new = (c.markers.iter()).filter(|k| !old.iter().any(|o| o.id == k.id));
        new_markers.extend(new.map(|k| k.id));
        clip(
            p,
            sheet_id,
            (i, c),
            e.was.map(|was| was.clip.clip),
            &known,
            &mut v,
        );
        let held: Vec<TimelineId> = e
            .was
            .map_or(Vec::new(), |was| was.clip.compound_refs().collect());
        if c.compound_refs().any(|id| !held.contains(&id)) || !v.is_empty() {
            return false;
        }
    }
    let held = |c: Timed<&Clip>| {
        let markers = c.clip.markers.iter();
        markers.filter(|k| new_markers.contains(&k.id)).count()
    };
    new_markers.is_empty()
        || p.tracks(sheet_id).every_clip().map(held).sum::<usize>() == new_markers.len()
}

fn apart(row: Clips<'_>, at: usize) -> bool {
    let c = row.at(at);
    let last = at.checked_sub(1).and_then(|at| row.get(at));
    last.is_none_or(|l| l.end() <= c.start) && row.get(at + 1).is_none_or(|n| c.end() <= n.start)
}

fn clip(
    p: &Project,
    sheet_id: &SheetId,
    (i, c): (usize, Timed<&Clip>),
    was: Option<&Clip>,
    known: &Known,
    v: &mut Vec<String>,
) {
    let t = p.tracks(sheet_id).at(i);
    sound_of_video(t, &c, v);
    graded(p, &known.groups, (&c, p.fps()), v);
    let own = values::clip(c, was);
    if !own.is_empty() {
        v.extend(own);
        return;
    }
    if c.start < 0 {
        v.push(format!("{}: starts before 0 ({})", c.id, c.start));
    }
    copies(p, ("clip", c.id), c.grades().map(|g| (g, p.fps())), v);
    if let Some(e) = crate::ops::picture::violation(p, sheet_id, i, &c) {
        v.push(e);
    }
    if c.is_block() {
        let video = (c.is_generator() && !c.is_offline()) || t.kind == TrackKind::Video;
        if c.video != video {
            v.push(format!("{}: a block with no place on {}", c.id, t.place()));
        }
        if c.title().is_some() && t.kind != TrackKind::Video {
            v.push(format!("{}: a title on audio track {}", c.id, t.place()));
        }
        if c.is_adjustment() && t.kind != TrackKind::Video {
            v.push(format!(
                "{}: an adjustment clip on audio track {}",
                c.id,
                t.place()
            ));
        }
        if let Some(cid) = c.compound() {
            match p.played(cid) {
                None => v.push(format!("{}: unknown compound {cid}", c.id)),
                Some(k) if k.frames(p) <= 0 => {
                    v.push(format!("{}: compound {cid} has no frames", c.id));
                }
                Some(k) => {
                    let frames = k.frames(p);
                    let play = vidcut_project::pace::ClipPlay::of(p, &c);
                    let audio_ok = !(c.video && c.audio.is_some() && c.unretimed())
                        || vidcut_project::pace::ClipPlay::heard_of(p, &c)
                            .fits_clamped(c.duration, frames as f64);
                    if !play.fits_clamped(c.duration, frames as f64) || !audio_ok {
                        let (lo, hi) = play.shown_range(c.duration, None);
                        v.push(format!(
                            "{}: compound {cid} has frames 0..{frames}, not {lo}..{hi}",
                            c.id
                        ));
                    }
                }
            }
        }
        return;
    }
    match p.clip_media(&c) {
        None => v.push(format!(
            "{}: unknown media {}",
            c.id,
            c.media().map(|m| m.to_string()).unwrap_or_default()
        )),
        Some(m) => {
            let lacks = lacks(p, m, c);
            v.extend(lacks.map(|what| format!("{}: {} {what}", c.id, m.id)));
            if !c.video && c.audio.is_none() {
                v.push(format!("{}: has neither video nor audio", c.id));
            }
        }
    }
    if t.kind == TrackKind::Audio && c.video {
        v.push(format!("{}: video clip on audio track {}", c.id, t.place()));
    }
}

fn lacks(p: &Project, m: &Media, c: Timed<&Clip>) -> Option<String> {
    let fps = p.fps();
    if c.video {
        if m.info.video.is_none() {
            return Some("has no picture".into());
        }
        if m.is_still() {
            let (lo, hi) = c.shown();
            let have = p.media_range(m, &c);
            if lo < have.start || hi > have.end {
                return Some(format!(
                    "has frames {}..{}, not {lo}..{hi}",
                    have.start, have.end
                ));
            }
        } else {
            let (_, limit) = p.media_limit_at(m, fps);
            if limit <= vidcut_project::pace::TIME_EPS {
                return Some("has no frames".into());
            }
            let play = vidcut_project::pace::ClipPlay::of(p, &c);
            if !play.fits_clamped(c.duration, limit) {
                let (lo, hi) = play.shown_range(c.duration, None);
                let end = limit.ceil() as i64;
                return Some(format!("has frames 0..{end}, not {lo}..{hi}"));
            }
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
    if m.is_still() {
        let (lo, hi) = c.shown();
        let have = p.media_range(m, &c);
        return (lo < have.start || hi > have.end)
            .then(|| format!("has frames {}..{}, not {lo}..{hi}", have.start, have.end));
    }
    let (_, limit) = p.media_limit_at(m, fps);
    if limit <= vidcut_project::pace::TIME_EPS {
        return Some("has no frames".into());
    }
    let play = vidcut_project::pace::ClipPlay::heard_of(p, &c);
    (!play.fits_clamped(c.duration, limit)).then(|| {
        let (s, e) = play.shown_range(c.duration, None);
        let end = limit.ceil() as i64;
        format!("has frames 0..{end}, not {s}..{e}")
    })
}

fn relink_lacks(p: &Project, old: &Media, new: &Media, c: Timed<&Clip>) -> Option<String> {
    if let Some(why) = lacks(p, new, c) {
        return Some(why);
    }
    if new.is_still() {
        return None;
    }
    let fps = p.fps();
    let (_, old_limit) = p.media_limit_at(old, fps);
    let (_, new_limit) = p.media_limit_at(new, fps);
    let old_rate = if old.is_sound() || old.is_still() {
        Rational::ONE
    } else {
        old.rate(p.settings.fps).over(fps)
    };
    let old_play =
        |x: &Clip| vidcut_project::pace::ClipPlay::new(x.source_in, x.phase, x.pace(), old_rate);
    if c.video {
        let old_clip_play = old_play(&c);
        let new_clip_play = vidcut_project::pace::ClipPlay::of(p, &c);
        if (0..c.duration).any(|k| {
            old_clip_play.frame_overlaps(k, old_limit)
                && !new_clip_play.frame_overlaps(k, new_limit)
        }) {
            let (lo, hi) = new_clip_play.shown_range(c.duration, None);
            let end = new_limit.ceil() as i64;
            return Some(format!("has frames 0..{end}, not {lo}..{hi}"));
        }
    }
    c.audio.as_ref()?;
    let heard = c.heard();
    let old_audio_play = old_play(&heard);
    let new_audio_play = vidcut_project::pace::ClipPlay::heard_of(p, &c);
    (0..c.duration)
        .any(|k| {
            old_audio_play.frame_overlaps(k, old_limit)
                && !new_audio_play.frame_overlaps(k, new_limit)
        })
        .then(|| {
            let (s, e) = new_audio_play.shown_range(c.duration, None);
            let end = new_limit.ceil() as i64;
            format!("has frames 0..{end}, not {s}..{e}")
        })
}

pub fn lacking(p: &Project, sheet_id: &SheetId, old: &Media, media: MediaId) -> Option<String> {
    let first = |p: &Project, sheet_id: &SheetId| {
        let m = p.media(media)?;
        let mut users = (p.tracks(sheet_id).every_clip()).filter(|c| c.media() == Some(media));
        let (c, what) = users.find_map(|c| Some((c, relink_lacks(p, old, m, c)?)))?;
        Some(format!("{what}, and {} on {} uses it", c.id, p.open_name()))
    };
    let mut found = first(p, sheet_id);
    edited::each_closed(p, sheet_id, |q, sheet_id| {
        found = found.take().or_else(|| first(q, sheet_id))
    });
    found
}

fn whole(p: &Project, v: &mut Vec<String>) -> Known {
    let mut media = HashSet::new();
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
        if !media.insert(m.id) {
            v.push(format!("duplicate id {}", m.id));
        }
        if let Some(why) = crate::ops::grade_versions::store_problem(&m.remote_versions) {
            v.push(format!("{}: {why}", m.id));
        }
    }
    let mut groups = HashSet::new();
    for g in &p.groups {
        if !groups.insert(g.id) {
            v.push(format!("duplicate id {}", g.id));
        }
        if !g.bin.is_empty() && !p.bins.contains(&g.bin) {
            v.push(format!("group {} is in unknown bin {:?}", g.id, g.bin));
        }
        let mut held = HashSet::new();
        for c in g.clips() {
            if p.media(c.media).is_none() {
                v.push(format!("group {} uses unknown media {}", g.id, c.media));
            }
            if !held.insert(c.media) {
                v.push(format!("group {} holds {} twice", g.id, c.media));
            }
            if c.head < 0 || c.tail < 0 {
                v.push(format!(
                    "group {} gives {} a negative head or tail",
                    g.id, c.media
                ));
            }
        }
        for &media in &g.dropped {
            if p.media(media).is_none() {
                v.push(format!("group {} drops unknown media {media}", g.id));
            }
            if held.contains(&media) {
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
        let of = m.matte.as_ref().and_then(|x| x.of);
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
    let mut markers = HashSet::new();
    for k in p.media.iter().flat_map(|m| &m.markers) {
        if !markers.insert(k.id) {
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
    let groups = p.color_groups.iter().map(|g| g.id).collect();
    Known { markers, groups }
}

fn heads(p: &Project, sheet_id: &SheetId, v: &mut Vec<String>) {
    let mut seen_tracks = HashSet::new();
    let buses = p.buses();
    let tracks = p.tracks(sheet_id);
    for b in buses.iter() {
        if let Some(d) = &b.dynamics
            && let Err(e) = vidcut_project::dynamics::checked_bus_strip(
                tracks,
                &buses,
                &b.id(),
                d.sidechain.source.as_ref(),
            )
        {
            v.push(format!("bus {}: {}", b.id(), e.message));
        }
    }
    for (i, t) in tracks.iter().enumerate() {
        let id = t.place();
        if !seen_tracks.insert(t.id) {
            v.push(format!("duplicate track {id}"));
        }
        if i > 0 && t.kind == TrackKind::Video && tracks.at(i - 1).kind == TrackKind::Audio {
            v.push(format!("video track {id} after audio tracks"));
        }
        sound_on_video(t, v);
        if t.kind == TrackKind::Audio
            && p.compound_path.is_empty()
            && let Some(why) = crate::ops::buses::outputs_problem(&buses, &t.outputs, None)
        {
            v.push(format!("track {id}: {why}"));
        }
        if t.kind == TrackKind::Audio
            && p.compound_path.is_empty()
            && let Some(why) = crate::ops::buses::sends_problem(&buses, t.head)
        {
            v.push(format!("track {id}: {why}"));
        }
        if let Some(vca) = &t.vca
            && vidcut_project::model::Vca::position(p.vcas(), vca).is_none()
        {
            v.push(format!(
                "track {id} is on {vca}, which the timeline does not have"
            ));
        }
        v.extend(values::track(t));
        if let Some(d) = &t.duck
            && let Err(e) = vidcut_project::duck::checked(tracks, t.id, d)
        {
            v.push(format!("track {id}: {}", e.message));
        }
        if let Some(d) = &t.dynamics
            && let Err(e) = vidcut_project::dynamics::checked_track_source(
                tracks,
                t.id,
                d.sidechain.source.as_ref(),
            )
        {
            v.push(format!("track {id}: {}", e.message));
        }
        if !t.layers.is_empty() && t.kind != TrackKind::Audio {
            v.push(format!("video track {id} has layers"));
        }
    }
    if p.compound_path.is_empty() && p.track(sheet_id, "V1").is_none() {
        v.push("no track V1".into());
    }
    if let (Some(i), Some(o)) = (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out)
        && i >= o
    {
        v.push(format!("timeline In {i} is not before Out {o}"));
    }
}

fn lists(p: &Project, sheet_id: &SheetId, names: &mut Names<'_>, v: &mut Vec<String>) {
    for x in p.tracks(sheet_id).iter().flat_map(|t| &t.head.transitions) {
        names.transition(x.id, v);
    }
    for k in p.markers(sheet_id) {
        names.marker(k.id, v);
    }
    let mut seen_subtitles = HashSet::new();
    for (i, t) in p.subtitles(sheet_id).iter().enumerate() {
        let id = SubtitleTrack::place(i);
        if !seen_subtitles.insert(t.id) {
            v.push(format!("duplicate subtitle track {id}"));
        }
        if p.subtitles(sheet_id)[..i].iter().any(|o| o.shown) && t.shown {
            v.push(format!("{id} is shown with another subtitle track"));
        }
        if let Err(e) = lookup::subtitles::checked_style(&t.style) {
            v.push(format!("{id}: {}", e.message));
        }
        let mut prev = None;
        for c in &t.cues {
            names.cue(c.id, v);
            v.extend(values::cue(c));
            if c.start < 0 {
                v.push(format!("{}: starts before 0 ({})", c.id, c.start));
            }
            if prev.is_some_and(|s| c.start < s) {
                v.push(format!("{}: out of order on {id}", c.id));
            }
            prev = Some(c.start);
        }
    }
}

fn same_lists(a: &Project, sheet_id: &SheetId, b: &Project) -> bool {
    let transitions = |p: &Project| {
        p.tracks(sheet_id)
            .iter()
            .map(|t| t.transitions.len())
            .sum::<usize>()
    };
    SharedVec::ptr_eq(a.markers(sheet_id), b.markers(sheet_id))
        && std::ptr::eq(a.subtitles(sheet_id), b.subtitles(sheet_id))
        && transitions(a) == transitions(b)
        && b.tracks(sheet_id).iter().all(|t| {
            let was = a.tracks(sheet_id).by_id(t.id);
            was.is_some_and(|w| t.transitions.unlike(&w.head.transitions).is_empty())
        })
}

fn color_groups(p: &Project, v: &mut Vec<String>) {
    let mut ids = HashSet::new();
    for g in &p.color_groups {
        if !ids.insert(g.id) {
            v.push(format!("duplicate color group {}", g.id));
        }
        let n = g.id.number();
        if n == 0 || n >= p.next_id.color_group {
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
    groups: &HashSet<ColorGroupId>,
    (c, fps): (&Clip, Rational),
    v: &mut Vec<String>,
) {
    if let Some(g) = c.color_group.filter(|g| !groups.contains(g)) {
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
        if !ids.insert(a.id) {
            v.push(format!("duplicate album {}", a.id));
        }
        let n = a.id.project();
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
        if !ids.insert(s.id) {
            v.push(format!("duplicate still {}", s.id));
        }
        if p.album(s.album).is_none() {
            v.push(format!("still {} is in unknown album {}", s.id, s.album));
        }
        let n = s.id.project();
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
        let fps = t.sheet.fps;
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
    (kind, id): (&str, impl std::fmt::Display),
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
    if !p.timelines.is_empty() && p.draft != Draft::default() {
        v.push("the draft holds edits while the project has timelines".to_string());
    }
    let mut ids = HashSet::new();
    for t in &p.timelines {
        if !ids.insert(t.id) {
            v.push(format!("duplicate timeline {}", t.id));
        }
        if !(1..p.next_id.timeline).contains(&t.id.number()) {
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
        if t.sheet.start_tc < 0 {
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
        if let Some(why) =
            crate::ops::buses::monitor_problem(&buses, &t.sheet.tracks, t.monitor.as_ref())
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
        if t.sheet.drop_frame && !t.sheet.fps.has_drop_frame() {
            v.push(format!(
                "timeline {} counts drop-frame at {}",
                t.id, t.sheet.fps
            ));
        }
        let usual = (p.settings.fps, p.settings.drop_frame);
        if t.own.is_none() && (t.sheet.fps, t.sheet.drop_frame) != usual {
            v.push(format!(
                "timeline {} uses the project settings at {} fps, not {}",
                t.id, t.sheet.fps, p.settings.fps
            ));
        }
        if let Some(o) = t.own
            && vidcut_project::model::timeline_size(o.width, o.height) != (o.width, o.height)
        {
            v.push(format!("timeline {} is {}x{}", t.id, o.width, o.height));
        }
        if let Some(r) = &t.offline_ref
            && p.media(r.media).is_none()
        {
            v.push(format!(
                "timeline {} offline reference uses unknown media {}",
                t.id, r.media
            ));
        }
    }
    let mut recent = p.recent.clone();
    recent.sort_unstable();
    let mut all: Vec<TimelineId> = ids.into_iter().collect();
    all.sort_unstable();
    if recent != all {
        v.push("the recent timelines are not the timelines".into());
    }
    if p.compound_path.is_empty() {
        return;
    }
    let mut open_seen = HashSet::new();
    for (i, oc) in p.compound_path.iter().enumerate() {
        if !open_seen.insert(oc.compound) {
            v.push(format!("open compound {} is in path twice", oc.compound));
        }
        let Some(k) = p.played(oc.compound) else {
            v.push(format!("open compound {i} has unknown id {}", oc.compound));
            continue;
        };
        if k.name().trim().is_empty() {
            v.push(format!("open compound {i} has no name"));
        }
        match oc.target {
            vidcut_project::model::CompoundTarget::Pooled { compound } => {
                if i != 0 || compound != oc.compound || p.pooled_compound(compound).is_none() {
                    v.push(format!("open compound targets missing pooled {compound}"));
                }
            }
            vidcut_project::model::CompoundTarget::Clip { clip } => {
                let tracks: Option<&vidcut_project::model::Tracks> = if i == 0 {
                    Some(p.timeline().map_or(&p.draft.tracks, |t| &t.sheet.tracks))
                } else {
                    p.played(p.compound_path[i - 1].compound)
                        .map(|pk| &pk.sheet().tracks)
                };
                let opens = |x: Timed<&Clip>| x.compound() == Some(oc.compound);
                let ok = tracks.and_then(|ts| ts.clip(clip)).is_some_and(opens);
                if !ok {
                    v.push(format!("open compound targets missing clip {clip}"));
                }
            }
        }
    }
}
