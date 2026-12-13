use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::Path;

use crate::edited;
use crate::model::TrackView;
use crate::model::{
    Clip, ClipAudio, Clips, Copied, Generator, Grab, Grade, Project, SharedNode, TrackKind,
};
use crate::time::Rational;

pub const GAIN: std::ops::RangeInclusive<f64> = -100.0..=30.0;
pub const FADER: std::ops::RangeInclusive<f64> = -100.0..=10.0;
pub const TRIM_DB: std::ops::RangeInclusive<f64> = -18.0..=24.0;
pub const PAN: std::ops::RangeInclusive<f64> = -100.0..=100.0;

pub fn fader_silent(volume_db: f64) -> bool {
    volume_db <= *FADER.start()
}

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
        || t.outputs != [crate::model::FIRST_BUS]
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

fn sound_of_video(t: TrackView<'_>, c: &Clip, v: &mut Vec<String>) {
    if t.kind == TrackKind::Video && (c.audio.is_some() || !c.video) {
        v.push(format!(
            "{}: a clip on video track {} has sound or no picture",
            c.id, t.id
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
    if let Some(why) = a.equalizer.as_ref().and_then(crate::equalizer::problem) {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = a
        .dialogue_leveler
        .as_ref()
        .and_then(crate::leveler::problem)
    {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = a.compressor.as_ref().and_then(crate::compressor::problem) {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = a
        .noise_reduction
        .as_ref()
        .and_then(crate::noise_reduction::problem)
    {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = a.reverb.as_ref().and_then(crate::reverb::problem) {
        v.push(format!("{}: {why}", c.id));
    }
    for plugin in &a.plugins {
        if let Some(why) = crate::plugins::problem(plugin) {
            v.push(format!("{}: {why}", c.id));
        }
    }
    if let Some(why) = crate::keyframes::problem(&a.gain_keys) {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = crate::keyframes::pan_problem(&a.pan_keys) {
        v.push(format!("{}: {why}", c.id));
    }
    for f in a.fade_in.iter().chain(&a.fade_out) {
        if let Some(why) = crate::fades::problem(f) {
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
        if k.sequence_id.trim().is_empty() {
            v.push(format!("compound {} has no sequence_id", k.id));
        }
        if k.removed && !k.bin.is_empty() {
            v.push(format!("removed compound {} is in bin {:?}", k.id, k.bin));
        }
        if !k.bin.is_empty() && !p.bins.contains(&k.bin) {
            v.push(format!("{} is in unknown bin {:?}", k.id, k.bin));
        }
        if k.drop_frame && !k.fps.has_drop_frame() {
            v.push(format!("compound {} counts drop-frame at {}", k.id, k.fps));
        }
        if k.start_tc < 0 {
            v.push("compound clip starts before 00:00:00:00".into());
        }
        if k.frames < 0 {
            v.push(format!(
                "compound {} has negative length {}",
                k.id, k.frames
            ));
        }
        for t in &k.tracks {
            sound_on_video(t, v);
            t.clips.iter().for_each(|c| sound_of_video(t, c, v));
            if let Some(vca) = &t.vca {
                v.push(format!("track {} of compound {} is on {vca}", t.id, k.id));
            }
        }
        for c in k.tracks.iter().flat_map(|t| t.clips) {
            if let Some(cid) = &c.compound {
                match p.compound(cid) {
                    None => v.push(format!("{}: unknown compound {cid}", c.id)),
                    Some(child) => {
                        let (lo, hi) = c.shown();
                        let frames = crate::time::rescale(child.frames, child.fps, k.fps);
                        if lo < 0 || hi > frames {
                            v.push(format!(
                                "{}: source {lo}..{hi} outside its compound (0..{frames})",
                                c.id
                            ));
                        }
                    }
                }
            } else if !c.is_block() && p.media(&c.media).is_none() {
                v.push(format!("{}: unknown media {}", c.id, c.media));
            }
        }
    }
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
        for c in p.compound_tracks(k).iter().flat_map(|t| t.clips) {
            for inner in c.compound_refs() {
                compound_cycle(p, inner, state, v);
            }
        }
    }
    state.insert(cid, 2);
}

pub fn violations(p: &Project) -> Vec<String> {
    let mut v = Vec::new();
    let mut ids = HashSet::new();
    apart_from_clips(p, &mut ids, &mut v);
    for (i, t) in p.tracks.iter().enumerate() {
        for layer in t.over() {
            if layer.is_empty() {
                v.push(format!("an empty layer on {}", t.id));
            }
            let mut end: Option<i64> = None;
            for c in layer.iter() {
                names(c, &mut ids, &mut v);
                over_clip(p, t, c, &mut v);
                if end.is_some_and(|e| c.start < e) {
                    v.push(format!(
                        "{} overlaps the previous clip of its layer on {}",
                        c.id, t.id
                    ));
                }
                end = Some(c.end());
            }
        }
        let mut end: Option<i64> = None;
        for c in &t.clips {
            names(c, &mut ids, &mut v);
            if end.is_some_and(|e| c.start < e) {
                v.push(format!("{} overlaps the previous clip on {}", c.id, t.id));
            }
            end = Some(c.end());
            low_clip(p, i, c, &mut v);
        }
    }
    compounds(p, &mut v);
    let groups = color_group_ids(p);
    for (tracks, fps) in p.sets() {
        for c in tracks.iter().flat_map(|t| t.clips) {
            graded(p, &groups, (c, fps), &mut v);
        }
    }
    v
}

pub fn after_edit(before: &Project, p: &Project) -> Vec<String> {
    if !(same_ground(before, p) && edits_fit(before, p)) {
        return violations(p);
    }
    debug_assert_eq!(violations(p), Vec::<String>::new());
    Vec::new()
}

fn same_ground(a: &Project, b: &Project) -> bool {
    let own = |p: &Project| p.timeline().map(|t| t.own);
    let nested = |p: &Project| -> Vec<(String, Rational, i64)> {
        let shown = p.nested.iter();
        shown.map(|k| (k.id.clone(), k.fps, k.frames)).collect()
    };
    a.media.same(&b.media)
        && a.open_id() == b.open_id()
        && a.compound_path == b.compound_path
        && own(a) == own(b)
        && a.settings == b.settings
        && a.bins == b.bins
        && a.color_groups == b.color_groups
        && a.shared_nodes == b.shared_nodes
        && a.compounds == b.compounds
        && nested(a) == nested(b)
}

fn edits_fit(before: &Project, p: &Project) -> bool {
    let (mut v, mut ids) = (Vec::new(), HashSet::new());
    apart_from_clips(p, &mut ids, &mut v);
    if !v.is_empty() || ids.iter().any(|id| p.tracks.find(id).is_some()) {
        return false;
    }
    let places: HashMap<&str, usize> = (p.tracks.iter().enumerate())
        .map(|(i, t)| (t.head.id.as_str(), i))
        .collect();
    let mut new_markers = HashSet::new();
    for e in p.tracks.edited(&before.tracks) {
        let Some(now) = e.now else {
            continue;
        };
        let c = now.clip;
        let Some((i, row, at)) = places.get(now.track).and_then(|&i| {
            let row = p.tracks.at(i).row(now.layer)?;
            Some((i, row, row.position_of(c)?))
        }) else {
            return false;
        };
        if !apart(row, at) || p.tracks.nos(&c.id).count() != 1 {
            return false;
        }
        names(c, &mut ids, &mut v);
        let old = e.was.map_or(&[][..], |was| &was.clip.markers);
        let new = (c.markers.iter()).filter(|k| !old.iter().any(|o| o.id == k.id));
        new_markers.extend(new.map(|k| k.id.as_str()));
        match now.layer {
            0 => low_clip(p, i, c, &mut v),
            _ => over_clip(p, p.tracks.at(i), c, &mut v),
        }
        let held: Vec<&str> = e
            .was
            .map_or(Vec::new(), |was| was.clip.compound_refs().collect());
        if c.compound_refs().any(|id| !held.contains(&id)) || !v.is_empty() {
            return false;
        }
    }
    let clips = p.tracks.iter().flat_map(|t| t.every_clip());
    let held = |c: &Clip| {
        let markers = c.markers.iter();
        markers
            .filter(|k| new_markers.contains(k.id.as_str()))
            .count()
    };
    if !new_markers.is_empty() && clips.map(held).sum::<usize>() != new_markers.len() {
        return false;
    }
    let groups = color_group_ids(p);
    for e in edited::clips(before, p) {
        graded(p, &groups, (e.now, edited::rate(p, e.held)), &mut v);
    }
    v.is_empty()
}

fn apart(row: Clips<'_>, at: usize) -> bool {
    let c = row.at(at);
    let last = at.checked_sub(1).and_then(|at| row.get(at));
    last.is_none_or(|l| l.end() <= c.start) && row.get(at + 1).is_none_or(|n| c.end() <= n.start)
}

fn names<'a>(c: &'a Clip, ids: &mut HashSet<&'a str>, v: &mut Vec<String>) {
    for id in std::iter::once(&c.id).chain(c.markers.iter().map(|k| &k.id)) {
        if !ids.insert(id.as_str()) {
            v.push(format!("duplicate id {id}"));
        }
    }
}

fn over_clip(p: &Project, t: TrackView<'_>, c: &Clip, v: &mut Vec<String>) {
    if c.duration < 1 || c.start < 0 {
        v.push(format!(
            "{}: {}..{} on a layer of {}",
            c.id,
            c.start,
            c.end(),
            t.id
        ));
    }
    if !c.media.is_empty() && p.media(&c.media).is_none() {
        v.push(format!("{}: unknown media {}", c.id, c.media));
    }
}

fn low_clip(p: &Project, i: usize, c: &Clip, v: &mut Vec<String>) {
    let t = p.tracks.at(i);
    sound_of_video(t, c, v);
    if c.duration < 1 {
        v.push(format!("{}: duration {} < 1", c.id, c.duration));
    }
    if c.start < 0 {
        v.push(format!("{}: starts before 0 ({})", c.id, c.start));
    }
    copies(p, ("clip", &c.id), c.grades().map(|g| (g, p.fps())), v);
    if let Some(e) = crate::ops::picture::violation(p, i, c) {
        v.push(e);
    }
    if let Some(e) = crate::ops::motion::violation(c) {
        v.push(e);
    }
    if let Some(a) = &c.audio {
        v.extend(sound_problems(c, a));
    }
    if c.is_block() {
        let video = (c.is_generator() && !c.is_offline()) || t.kind == TrackKind::Video;
        let kinds = [
            c.generator.is_some(),
            c.title.is_some(),
            c.compound.is_some(),
            c.adjustment,
        ]
        .into_iter()
        .filter(|&b| b)
        .count();
        let sound = c.compound.is_some() && !video;
        let mixed = (c.audio.as_ref()).map(|a| a.stream == 0 && a.channels.is_empty());
        let sounds = mixed == sound.then_some(true);
        if !c.media.is_empty() || !sounds || c.video != video || kinds != 1 {
            v.push(format!(
                "{}: a block with media, other audio or no place",
                c.id
            ));
        }
        if let Some(title) = &c.title {
            if t.kind != TrackKind::Video {
                v.push(format!("{}: a title on audio track {}", c.id, t.id));
            }
            if let Err(e) = crate::ops::titles::checked(title) {
                v.push(format!("{}: {}", c.id, e.message));
            }
        }
        if c.adjustment && t.kind != TrackKind::Video {
            v.push(format!(
                "{}: an adjustment clip on audio track {}",
                c.id, t.id
            ));
        }
        if c.speed.is_some() && !c.takes_speed() {
            v.push(format!("{}: a clip with no source media has a speed", c.id));
        }
        if let Some(Generator::FourColorGradient(g)) = &c.generator
            && let Some(why) = g.problem()
        {
            v.push(format!("{}: {why}", c.id));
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
    match p.media(&c.media) {
        None => v.push(format!("{}: unknown media {}", c.id, c.media)),
        Some(m) => {
            let frames = p.media_limit(m);
            if c.video && m.info.video.is_none() {
                v.push(format!("{}: video clip of audio-only media {}", c.id, m.id));
            }
            let (lo, hi) = c.shown();
            let have = p.media_range(m, c);
            if c.video && (lo < have.start || hi > have.end) {
                v.push(format!(
                    "{}: source {lo}..{hi} outside media {} ({}..{})",
                    c.id, m.id, have.start, have.end
                ));
            }
            if let Some(a) = &c.audio {
                if a.stream as usize >= m.info.audio.len() {
                    v.push(format!(
                        "{}: no audio stream {} in {}",
                        c.id, a.stream, m.id
                    ));
                }
                let held = u32::from(m.info.stream_channels(a.stream));
                if let Some(ch) = a.channels.iter().find(|&&ch| ch >= held) {
                    v.push(format!(
                        "{}: no channel {ch} in audio stream {} of {}",
                        c.id, a.stream, m.id
                    ));
                }
                let (s, e) = c.heard().sound_span().unwrap_or((0.0, 1.0));
                if s < -1e-6 || e > frames as f64 + 1e-6 {
                    v.push(format!(
                        "{}: audio source {}..{} outside media {} (0..{frames})",
                        c.id,
                        s.floor(),
                        e.ceil(),
                        m.id
                    ));
                }
            }
            if !c.video && c.audio.is_none() {
                v.push(format!("{}: has neither video nor audio", c.id));
            }
        }
    }
    if t.kind == TrackKind::Audio && c.video {
        v.push(format!("{}: video clip on audio track {}", c.id, t.id));
    }
}

fn sized(what: &str, (width, height): (u32, u32), v: &mut Vec<String>) {
    if crate::model::timeline_size(width, height) != (width, height) {
        v.push(format!("{what} is {width}x{height}"));
    }
}

fn apart_from_clips<'a>(p: &'a Project, ids: &mut HashSet<&'a str>, v: &mut Vec<String>) {
    let layers = &p.settings.node_stack_layers;
    let most = crate::ops::grade::NODE_STACK_LAYERS;
    if layers.is_empty() || layers.len() > most || layers.iter().any(|n| n.trim().is_empty()) {
        v.push(format!(
            "the project needs 1 to {most} named node stack layers"
        ));
    }
    if p.settings.apply_keys == crate::model::ApplyKeys::CurrentFrame {
        v.push("apply_keys is `none`, `source_timecode` or `start_frames`".into());
    }
    sized("the project", (p.settings.width, p.settings.height), v);
    let preserved = crate::ops::grade::PRESERVED_NODES;
    if p.settings.preserve_nodes > preserved {
        v.push(format!("preserve_nodes is from 0 to {preserved}"));
    }
    let names = &p.settings.version_names;
    if names.len() > crate::ops::grade_versions::VERSION_NAMES {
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
    let mut seen_tracks = HashSet::new();
    let buses = p.buses();
    for b in buses.iter() {
        if let Some(d) = &b.dynamics
            && let Err(e) = crate::dynamics::checked_bus_source(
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
            && crate::model::Vca::position(p.vcas(), vca).is_none()
        {
            v.push(format!(
                "track {} is on {vca}, which the timeline does not have",
                t.id
            ));
        }
        if !FADER.contains(&t.volume_db) {
            v.push(format!(
                "track {} volume {} dB outside -100..10 dB",
                t.id, t.volume_db
            ));
        }
        if !TRIM_DB.contains(&t.trim_db) {
            v.push(format!(
                "track {} trim {} dB outside -18..24 dB",
                t.id, t.trim_db
            ));
        }
        if !PAN.contains(&t.pan) {
            v.push(format!("track {} pan {} outside -100..100", t.id, t.pan));
        }
        if let Some(why) = t.automation.problem() {
            v.push(format!("track {}: {why}", t.id));
        }
        if let Some(d) = &t.duck
            && let Err(e) = crate::duck::checked(p, &t.id, d)
        {
            v.push(format!("track {}: {}", t.id, e.message));
        }
        if let Some(why) = t.dynamics.as_ref().and_then(crate::dynamics::problem) {
            v.push(format!("track {}: {why}", t.id));
        }
        if let Some(why) = crate::ops::inserts::problem(t) {
            v.push(format!("track {}: {why}", t.id));
        }
        if let Some(d) = &t.dynamics
            && let Err(e) = crate::dynamics::checked_source(p, &t.id, d.sidechain.source.as_deref())
        {
            v.push(format!("track {}: {}", t.id, e.message));
        }
        if let Some(why) = t
            .dialogue_leveler
            .as_ref()
            .and_then(crate::leveler::problem)
        {
            v.push(format!("track {}: {why}", t.id));
        }
        if let Some(why) = t
            .equalizer
            .as_ref()
            .and_then(crate::equalizer::track::problem)
        {
            v.push(format!("track {}: {why}", t.id));
        }
        for x in &t.head.transitions {
            if !ids.insert(x.id.as_str()) {
                v.push(format!("duplicate id {}", x.id));
            }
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
    if p.track("V1").is_none() {
        v.push("no track V1".into());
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
    for k in p
        .markers
        .iter()
        .chain(p.media.iter().flat_map(|m| &m.markers))
    {
        if !ids.insert(k.id.as_str()) {
            v.push(format!("duplicate id {}", k.id));
        }
    }
    for (i, t) in p.subtitles.iter().enumerate() {
        if t.id != format!("S{}", i + 1) {
            v.push(format!("subtitle track {} in place {}", t.id, i + 1));
        }
        if p.subtitles[..i].iter().any(|o| o.shown) && t.shown {
            v.push(format!("{} is shown with another subtitle track", t.id));
        }
        if let Err(e) = crate::ops::subtitles::checked_style(&t.style) {
            v.push(format!("{}: {}", t.id, e.message));
        }
        let mut prev = None;
        for c in &t.cues {
            if !ids.insert(c.id.as_str()) {
                v.push(format!("duplicate id {}", c.id));
            }
            if c.duration < 1 {
                v.push(format!("{}: duration {} < 1", c.id, c.duration));
            }
            if c.start < 0 {
                v.push(format!("{}: starts before 0 ({})", c.id, c.start));
            }
            if let Err(e) = crate::ops::subtitles::checked_words(&c.text, c.duration, &c.times()) {
                v.push(format!("{}: {}", c.id, e.message));
            }
            for w in &c.words {
                if let Some(s) = &w.style
                    && let Err(e) = crate::ops::subtitles::checked_style(s)
                {
                    v.push(format!("{}: {}", c.id, e.message));
                }
            }
            if let Err(e) = crate::ops::subtitles::checked_color(c.color.as_deref(), "cue") {
                v.push(format!("{}: {}", c.id, e.message));
            }
            if prev.is_some_and(|s| c.start < s) {
                v.push(format!("{}: out of order on {}", c.id, t.id));
            }
            prev = Some(c.start);
        }
    }
    for (person, color) in &p.speakers.colors {
        if let Err(e) = crate::ops::subtitles::checked_color(Some(color), "person's") {
            v.push(format!("{person}: {}", e.message));
        }
    }
    if let (Some(i), Some(o)) = (p.marks.mark_in, p.marks.mark_out)
        && i >= o
    {
        v.push(format!("timeline In {i} is not before Out {o}"));
    }
    if let (Some(i), Some(o)) = (p.tape_marks.mark_in, p.tape_marks.mark_out)
        && i >= o
    {
        v.push(format!("tape In {i} is not before Out {o}"));
    }
    timelines(p, v);
    stills(p, v);
    color_groups(p, v);
    shared(p, v);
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

fn color_group_ids(p: &Project) -> HashSet<&str> {
    p.color_groups.iter().map(|g| g.id.as_str()).collect()
}

fn graded(p: &Project, groups: &HashSet<&str>, (c, fps): (&Clip, Rational), v: &mut Vec<String>) {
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
            Some(s) if *crate::ops::shared::part(s, fps) != d.shared_part() => {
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
            .unwrap_or_else(|| vec![crate::model::Bus::first()]);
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
        if (t.grade.as_ref()).is_some_and(crate::model::Grade::is_masked) {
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
            sized(&format!("timeline {}", t.id), (o.width, o.height), v);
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
    for t in &p.timelines {
        if !t.tracks.iter().any(|x| x.id == crate::ops::MAIN) {
            v.push(format!("timeline {} has no V1 track", t.id));
        }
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
            crate::model::CompoundTarget::Pooled { compound } => {
                if i != 0 || compound != &oc.compound || p.pooled_compound(compound).is_none() {
                    v.push(format!("open compound targets missing pooled {compound}"));
                }
            }
            crate::model::CompoundTarget::Clip { clip } => {
                let tracks: Option<&crate::model::Tracks> = if i == 0 {
                    p.timeline().map(|t| &t.tracks)
                } else {
                    p.compound(&p.compound_path[i - 1].compound)
                        .map(|pk| &pk.tracks)
                };
                let opens = |x: &Clip| x.compound.as_deref() == Some(oc.compound.as_str());
                let ok = tracks.and_then(|ts| ts.low_clip(clip)).is_some_and(opens);
                if !ok {
                    v.push(format!("open compound targets missing clip {clip}"));
                }
            }
        }
    }
}

pub fn everywhere(p: &Project) -> Vec<String> {
    let mut v = violations(p);
    let mut base = p.clone();
    if !base.compound_path.is_empty() {
        match crate::ops::compound::close_all(&mut base) {
            Ok(()) => v.extend(
                violations(&base)
                    .into_iter()
                    .map(|e| format!("closed: {e}")),
            ),
            Err(e) => {
                v.push(format!("close: {}", e.message));
                return v;
            }
        }
    }
    let open = base.open_id();
    for t in base
        .timelines
        .iter()
        .filter(|t| Some(t.id.as_str()) != open)
    {
        let mut q = base.clone();
        if q.open_timeline(&t.id).is_ok() {
            v.extend(violations(&q).into_iter().map(|e| format!("{}: {e}", t.id)));
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::violations;
    use crate::test_support::Fixture;

    #[test]
    fn gains_out_of_range_make_a_project_inconsistent() {
        let mut f = Fixture::new(&[(10.0, true)]);
        f.append("m1", 0, 25);
        let mut p = f.editor.project().clone();
        assert!(violations(&p).is_empty());
        p.tracks.content_mut(1, 0).audio.as_mut().unwrap().gain_db = 1000.0;
        let a1 = p.track_mut("A1").unwrap();
        a1.volume_db = f64::NAN;
        let v = violations(&p).join("; ");
        assert!(v.contains("gain 1000 dB outside -100..30 dB"), "{v}");
        assert!(v.contains("track A1 volume NaN dB"), "{v}");
    }

    #[test]
    fn a_compound_clip_of_unknown_media_makes_a_project_inconsistent() {
        let mut f = Fixture::new(&[(4.0, true)]);
        let a = f.append("m1", 0, 50);
        f.ok(json!({"method": "edit.compound", "params": {"clips": [a]}}));
        let mut p = f.editor.project().clone();
        let cid = p.tracks.at(0).clips[0].compound.clone().unwrap();
        let mut inner = p.compound_mut(&cid).unwrap().tracks.clip_mut(0, 0);
        inner.media = "gone".into();
        let want = format!("{}: unknown media gone", inner.id);
        drop(inner);
        assert_eq!(violations(&p), vec![want]);
    }

    #[test]
    fn a_pooled_compound_clip_in_an_unknown_bin_makes_a_project_inconsistent() {
        let mut f = Fixture::new(&[(4.0, true)]);
        f.append("m1", 0, 60);
        f.ok(json!({"method": "media.compound", "params": {"range": "10f..40f"}}));
        let mut p = f.editor.project().clone();
        p.compounds[0].bin = "gone".into();
        let want = format!("{} is in unknown bin \"gone\"", p.compounds[0].id);
        assert_eq!(violations(&p), vec![want]);
    }

    #[test]
    fn negative_compound_start_tc_is_reported() {
        let mut f = Fixture::new(&[(4.0, true)]);
        f.append("m1", 0, 60);
        f.ok(json!({"method": "media.compound", "params": {"range": "10f..40f"}}));
        let mut p = f.editor.project().clone();
        p.compounds[0].start_tc = -1;
        assert_eq!(
            violations(&p),
            vec!["compound clip starts before 00:00:00:00".to_string()]
        );
    }

    #[test]
    fn pooled_compound_drop_frame_at_non_drop_fps_is_reported() {
        let mut f = Fixture::new(&[(4.0, true)]);
        f.append("m1", 0, 60);
        f.ok(json!({"method": "media.compound", "params": {"range": "10f..40f"}}));
        let mut p = f.editor.project().clone();
        p.compounds[0].drop_frame = true;
        assert!(
            violations(&p)
                .iter()
                .any(|e| e.contains("counts drop-frame"))
        );
    }

    #[test]
    fn unknown_compound_id_on_clip_is_reported() {
        let mut f = Fixture::new(&[(4.0, true)]);
        f.append("m1", 0, 50);
        let mut p = f.editor.project().clone();
        p.tracks.clip_mut(0, 0).media.clear();
        p.tracks.clip_mut(0, 0).audio = None;
        p.tracks.clip_mut(0, 0).compound = Some("k99".into());
        assert!(
            violations(&p)
                .iter()
                .any(|e| e.contains("unknown compound k99"))
        );
    }

    #[test]
    fn cyclic_compounds_are_reported() {
        let mut f = Fixture::new(&[(4.0, true)]);
        let a = f.append("m1", 0, 30);
        let inner = f.ok(json!({"method": "edit.compound", "params": {"clips": [a]}}));
        let inner_id = inner.result["clips"][0].as_str().unwrap().to_string();
        f.ok(json!({"method": "edit.compound", "params": {"clips": [inner_id]}}));
        let mut p = f.editor.project().clone();
        let outer_kid = p.compounds[1].id.clone();
        let mut c = p.compounds[0].tracks.clip_mut(0, 0);
        c.media.clear();
        c.audio = None;
        c.compound = Some(outer_kid);
        drop(c);
        assert!(violations(&p).iter().any(|e| e.contains("holds itself")));
    }
}
