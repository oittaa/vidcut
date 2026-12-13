use crate::model::MediaPool;
use crate::validate::{GAIN, PAN};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::model::{
    Clip, ClipAudio, Compound, Effects, Format, Generator, GradeVersions, Kept, Marker, Marks,
    Media, MediaInfo, Picture, Project, Transition,
};
use crate::ops::conform::{self, Rates};
use crate::ops::{self};
use crate::otio::{self, ImportedClip};
use crate::renumber::{self, Renumber as _};
use crate::request::{ImportMode, OneOrMany};
use crate::time::{Rational, TimeSpec, rescale};
use crate::validate;

use super::media::{
    PoolFiles, add_media, adopt_size, first_video_sets_format, set_drop_frame, still_secs,
};
use super::resolve::{ctx, resolve};
use super::*;

pub(super) struct Import<'a> {
    pub(super) path: Option<&'a Path>,
    pub(super) doc: Option<&'a Value>,
    pub(super) mode: ImportMode,
    pub(super) bin: &'a str,
    pub(super) name: Option<&'a str>,
    pub(super) search: &'a [PathBuf],
    pub(super) unpack: Option<&'a Path>,
    pub(super) write: bool,
    pub(super) flatten: bool,
    pub(super) adopt_rate: bool,
}

pub(super) type MediaIds = HashMap<(String, bool, Option<String>), String>;

pub(super) fn media_key(c: &otio::ImportedClip) -> (String, bool, Option<String>) {
    (
        c.media.url.clone(),
        c.media.sequence.is_some(),
        c.media_id.clone(),
    )
}

pub(super) fn find_media<'a>(
    p: &mut Project,
    clips: impl IntoIterator<Item = &'a otio::ImportedClip>,
    env: &dyn Env,
    dirs: &[PathBuf],
    hint: bool,
) -> Result<(MediaIds, Vec<String>)> {
    let mut ids = MediaIds::new();
    let mut media = Vec::new();
    let mut found: HashSet<String> = HashSet::new();
    let mut files = PoolFiles::of(p);
    let mut missing: Vec<&str> = Vec::new();
    for c in clips.into_iter().filter(|c| !c.is_block()) {
        let m = &c.media;
        if ids.contains_key(&media_key(c)) || missing.contains(&m.shown.as_str()) {
            continue;
        }
        let probe = |path: &Path| match m.sequence {
            Some(rate) => env.probe_sequence(path, rate),
            None => env.probe(path),
        };
        let probed = m
            .paths
            .iter()
            .find_map(|path| probe(path).ok())
            .or_else(|| {
                (!m.file_name.is_empty())
                    .then(|| {
                        env.find_file(dirs, std::ffi::OsStr::new(&m.file_name))
                            .iter()
                            .find_map(|path| probe(path).ok())
                    })
                    .flatten()
            });
        match probed {
            Some(probed) => {
                let still = still_secs(p, env)?;
                let (id, _) = add_media(p, &mut files, (probed, None), still);
                if found.insert(id.clone()) {
                    media.push(id.clone());
                }
                ids.insert(media_key(c), id);
            }
            None => missing.push(&m.shown),
        }
    }
    if !missing.is_empty() {
        return Err(Error::media(format!(
            "{} media file(s) not found: {}{}",
            missing.len(),
            missing.join(", "),
            if hint {
                "; pass `search` folders to look for them by name (subfolders too)"
            } else {
                ""
            }
        )));
    }
    Ok((ids, media))
}

pub(super) fn groups_to_rate(p: &mut Project, from: Rational) {
    let to = p.settings.fps;
    for g in &mut p.groups {
        g.start = rescale(g.start, from, to);
        for c in g.rows.iter_mut().flat_map(|r| &mut r.clips) {
            c.at = rescale(c.at, from, to);
            c.hidden = rescale(c.hidden, from, to);
            c.head = rescale(c.head, from, to);
            c.tail = rescale(c.tail, from, to);
        }
    }
}

pub(super) fn at_project_rate(p: &Project, t: &mut otio::Imported, ids: &MediaIds) {
    to_rate(p, t, ids, false);
}

pub(super) fn frames_kept(p: &Project, t: &mut otio::Imported, ids: &MediaIds) {
    to_rate(p, t, ids, true);
}

pub(super) fn kept_frames_note(from: Rational, to: Rational) -> String {
    let speed = crate::model::Speed::percent(to.as_f64() / from.as_f64());
    format!(
        "the {from} fps file keeps its frame numbers in the {to} fps timeline: it plays at {speed}% speed"
    )
}

pub(super) fn faster(
    speed: Option<&crate::model::Speed>,
    ratio: f64,
) -> (crate::model::Speed, i64, i64) {
    use crate::model::{Section, Speed};
    use crate::render::Pace;
    let old = speed.cloned().unwrap_or_else(|| Speed::constant(1.0));
    let sections: Vec<Section> = (old.sections.iter())
        .map(|s| Section {
            from: s.from * ratio,
            speed: s.speed * ratio,
            ..*s
        })
        .collect();
    let new = Speed {
        sections: sections.into(),
        skip: old.skip,
        effect: None,
    };
    let was = match speed {
        Some(_) => Pace::mapped(old.sections.clone(), old.skip).shown(),
        None => 0,
    };
    let now = Pace::mapped(new.sections.clone(), new.skip).shown();
    (new, was, now)
}

pub(super) fn on_grid(exact: f64, den: i64) -> (i64, f64) {
    let units = (exact * den as f64).round() as i64;
    (
        units.div_euclid(den),
        units.rem_euclid(den) as f64 / den as f64,
    )
}

pub(super) fn exact_parts(exact: f64, den: i64) -> (i64, f64) {
    const FINE: i64 = 1_000_000;
    let (whole, rest) = on_grid(exact, den);
    match (whole as f64 + rest - exact).abs() * (FINE as f64) < 1.0 {
        true => (whole, rest),
        false => on_grid(exact, FINE),
    }
}

fn renumbered(p: &Project, c: &mut ImportedClip, file: Option<Rational>, r: Rates) {
    let ImportedClip {
        key: _,
        id: _,
        media_id: _,
        track: _,
        media: _,
        name: _,
        start: _,
        duration: _,
        source_in: _,
        source_rest: _,
        counted: _,
        video: _,
        enabled: _,
        audio: _,
        stream: _,
        channels: _,
        sound_channels: _,
        sources: _,
        gain_db: _,
        gain_keys,
        muted: _,
        pan: _,
        pan_on: _,
        pan_keys,
        equalizer: _,
        dialogue_leveler: _,
        compressor: _,
        noise_reduction: _,
        reverb: _,
        audio_plugins: _,
        voice_isolation: _,
        fade_in,
        fade_out,
        elastic_wave: _,
        link: _,
        linked_at: _,
        color_group: _,
        versions,
        takes,
        remote_versions,
        effects,
        audio_effects,
        generator,
        title,
        title_from: _,
        adjustment: _,
        picture,
        compound: _,
        speed,
        retime: _,
        color: _,
        own_color: _,
        layer: _,
        markers: _,
    } = c;
    let by = r.on(file);
    renumber::channel(gain_keys, None, &by);
    renumber::channel(pan_keys, None, &by);
    conform::fades([fade_in, fade_out], r);
    for list in [effects, audio_effects] {
        let mut e = Effects {
            from: 0,
            list: std::mem::take(list).into_iter().map(Kept::from).collect(),
        };
        e.stretch(by.ratio(0));
        *list = e.list.into_iter().map(Kept::into_value).collect();
    }
    let local = versions.iter_mut().flat_map(GradeVersions::grades_mut);
    let remote = (remote_versions.iter_mut()).filter_map(|v| v.grade.as_mut());
    for g in local.chain(remote) {
        g.renumber(&by);
    }
    if let Some(t) = takes {
        conform::takes(p, t, r);
    }
    if let Some(reference) = generator {
        otio::generators::scale_keys(reference, |f| r.frame(f), by.ratio(0));
    }
    if let Some(t) = title {
        t.renumber(&by);
    }
    if let Some(picture) = picture {
        picture.renumber(&by);
        if file.is_none() {
            picture.keep_rate(r.from, r.to);
        }
    }
    if let Some(s) = speed {
        conform::speed(s, r);
    }
}

pub(super) fn to_rate(p: &Project, t: &mut otio::Imported, ids: &MediaIds, keep: bool) {
    let pool: HashMap<&str, &Media> = p.media.iter().map(|m| (m.id.as_str(), m)).collect();
    let (from, to) = (t.fps, p.fps());
    let keep = keep && from != to;
    let conv = |f: i64| match keep {
        true => f,
        false => rescale(f, from, to),
    };
    let ratio = to.as_f64() / from.as_f64();
    let scaled = from != to && !keep;
    let rates = Rates { from, to };
    for c in &mut t.clips {
        let m = match c.is_block() {
            true => None,
            false => pool.get(ids[&media_key(c)].as_str()).copied(),
        };
        let tc = match (m, c.counted) {
            (Some(m), otio::Counted::ByTimecode) if m.sequence.is_none() => m.timecode_at(from),
            (Some(m), otio::Counted::ByTimecode | otio::Counted::InFile) => m.skipped_at(from),
            _ => 0.0,
        };
        c.counted = otio::Counted::InItem;
        let (start, end) = (conv(c.start), conv(c.end()));
        let source = c.source_in - tc.round() as i64;
        let drift = c.linked_at.map(|at| conv(c.start - source - at));
        let plays = c.compound.is_some() || m.is_some_and(|m| !m.is_still());
        let paced = (keep && plays).then(|| faster(c.speed.as_ref(), ratio));
        let (was, now) = paced.as_ref().map_or((0, 0), |(_, was, now)| (*was, *now));
        let exact = ((c.source_in - was) as f64 + c.source_rest - tc) * ratio;
        let den = m.map_or(1, |m| to.over(m.rate(to)).den());
        (c.source_in, c.source_rest) = match (keep, paced.is_some(), den) {
            (true, false, _) => (source, 0.0),
            (true, true, den) => {
                let (whole, rest) = exact_parts(exact, den);
                (whole + now, rest)
            }
            (false, _, 1) => (conv(source), 0.0),
            (false, _, den) => on_grid(exact, den),
        };
        if let Some(ic) = c.compound.as_mut() {
            let shown = match keep {
                true => ((end - start) as f64 * ratio).ceil() as i64,
                false => end - start,
            };
            ic.frames = ic.frames.max(rescale(c.source_in + shown, to, ic.fps));
        }
        if let Some((speed, ..)) = paced {
            c.speed = (speed.scalar() != Some(1.0)).then_some(speed);
        }
        if scaled {
            renumbered(p, c, m.map(|m| m.rate(to)), rates);
        }
        for k in &mut c.markers {
            let shifted = k.at - tc.round() as i64;
            k.at = if scaled { conv(shifted) } else { shifted }.max(0);
            if scaled {
                k.duration = conv(k.duration).max(1);
            }
        }
        (c.start, c.duration) = (start, end - start);
        c.linked_at = drift.map(|d| start - c.source_in - d);
    }
    for x in &mut t.transitions {
        (x.before, x.after) = (conv(x.before), conv(x.after));
        if scaled {
            otio::transitions::scale_curve(&mut x.otio, conv, ratio);
        }
    }
    for k in &mut t.markers {
        (k.at, k.duration) = (conv(k.at), conv(k.duration).max(1));
    }
    if scaled {
        if let Some(g) = t.grade.as_mut() {
            g.renumber(&rates);
        }
        for track in &mut t.tracks {
            track.automation.retimed(conv);
        }
        for vca in &mut t.vcas {
            vca.automation.retimed(conv);
        }
    }
    t.marks = crate::model::Marks {
        mark_in: t.marks.mark_in.map(conv),
        mark_out: t.marks.mark_out.map(conv),
        audio: t.marks.audio.map(|a| crate::model::MarkPair {
            mark_in: a.mark_in.map(conv),
            mark_out: a.mark_out.map(conv),
        }),
    };
    t.fps = to;
}

pub(super) fn imported_picture(
    c: &otio::ImportedClip,
    takes: bool,
    size: [f64; 2],
    warnings: &mut Vec<String>,
) -> (Vec<Value>, Option<Picture>) {
    let (effects, picture) = match takes && c.has_picture() {
        false => (c.effects.clone(), c.picture.clone()),
        true => otio::picture::take(&c.effects, c.picture.as_ref(), c.key_origin()).unwrap_or_else(
            |names| {
                otio::note_kept(warnings, &names);
                (c.effects.clone(), None)
            },
        ),
    };
    let picture = picture.and_then(|pic| ops::picture::ungraded_usual(pic, size));
    (effects, picture)
}

pub(super) fn reach(most: i64, ok: impl Fn(i64) -> bool) -> i64 {
    let (mut low, mut high) = (0, most.max(0));
    while low < high {
        let mid = (low + high + 1) / 2;
        if ok(mid) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    low
}

pub(super) fn fit_frames(hi: i64, host_fps: Rational, own_fps: Rational) -> i64 {
    let mut f = rescale(hi, host_fps, own_fps);
    if own_fps != host_fps && rescale(f, own_fps, host_fps) < hi {
        f += 1;
    }
    f
}

pub(super) fn imported_compound_name(
    c: &otio::ImportedClip,
    ic: &otio::ImportedCompound,
) -> String {
    if !c.name.trim().is_empty() {
        return c.name.clone();
    }
    ic.stack["name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Compound Clip")
        .to_string()
}

pub(super) fn register_imported_compound(
    p: &mut Project,
    c: &otio::ImportedClip,
    ic: &otio::ImportedCompound,
    hi: i64,
    reuse: bool,
    seen: &mut HashMap<String, String>,
) -> String {
    let need = fit_frames(hi, p.fps(), ic.fps);
    let frames = ic.frames.max(need);
    if reuse
        && let Some(id) = ic
            .compound_id
            .as_ref()
            .filter(|id| p.compound(id).is_some())
            .cloned()
    {
        if let Some(k) = p.compound_mut(&id) {
            k.frames = k.frames.max(frames);
        }
        return id;
    }
    let key = &ic.sequence_id;
    if let Some(id) = seen.get(key).cloned() {
        if let Some(k) = p.compound_mut(&id) {
            k.frames = k.frames.max(frames);
        }
        return id;
    }
    let id = p.alloc_compound_id();
    p.compounds.push(Compound {
        id: id.clone(),
        name: imported_compound_name(c, ic),
        bin: String::new(),
        removed: true,
        sequence_id: ic.sequence_id.clone(),
        fps: ic.fps,
        drop_frame: ic.drop_frame,
        start_tc: ic.start_tc,
        frames,
        tracks: crate::model::Tracks::default(),
        marks: Marks::default(),
        markers: ic.markers.clone(),
        kept_otio: Some(ic.stack.clone()),
        multicam: ic.angle.is_some(),
        multicam_audio: ic.multicam_audio,
    });
    seen.insert(key.clone(), id.clone());
    id
}

pub(super) fn seeded_compounds(p: &Project) -> HashMap<String, String> {
    p.compounds
        .iter()
        .filter(|k| k.removed)
        .map(|k| (k.sequence_id.clone(), k.id.clone()))
        .collect()
}

pub(super) struct PlaceOpts<'a> {
    pub(super) offset: i64,
    pub(super) tracks: &'a HashMap<String, String>,
    pub(super) keep_ids: bool,
    pub(super) reuse_compounds: bool,
    pub(super) compounds: &'a mut HashMap<String, String>,
}

pub(super) fn imported_sound(info: &MediaInfo, c: &otio::ImportedClip) -> (u32, Vec<u32>) {
    let streams = info.audio.len() as u32;
    let fits = |stream: u32, ch: &u32| *ch < u32::from(info.stream_channels(stream));
    if let Some(stream) = c.stream.filter(|&s| s < streams) {
        let channels = c.channels.iter().copied().filter(|ch| fits(stream, ch));
        return (stream, channels.collect());
    }
    let found: Vec<(u32, u32)> = c
        .sources
        .iter()
        .filter_map(|&(track, ch)| info.of_sound_track(track as usize, ch))
        .collect();
    let Some(&(stream, _)) = found.first() else {
        return (0, Vec::new());
    };
    let channels: Vec<u32> = found
        .iter()
        .filter(|&&(s, _)| s == stream)
        .map(|&(_, ch)| ch)
        .collect();
    let all = (0..u32::from(info.stream_channels(stream))).collect::<Vec<_>>();
    match channels == all {
        true => (stream, Vec::new()),
        false => (stream, channels),
    }
}

pub(super) fn place_imported(
    p: &mut Project,
    t: &otio::Imported,
    ids: &MediaIds,
    opts: PlaceOpts<'_>,
    warnings: &mut Vec<String>,
) -> Result<(Vec<String>, Vec<String>)> {
    let PlaceOpts {
        offset,
        tracks,
        keep_ids,
        reuse_compounds,
        compounds: imported_compounds,
    } = opts;
    let color = |c: &otio::ImportedClip| match (&c.own_color, keep_ids) {
        (Some(own), true) => own.clone(),
        _ => c.color.clone(),
    };
    let mut taken: HashSet<String> = HashSet::new();
    if keep_ids {
        for t in &p.tracks {
            taken.extend(t.clips.iter().map(|c| c.id.clone()));
            taken.extend(t.transitions.iter().map(|x| x.id.clone()));
        }
    }
    let mut clip_id = |p: &mut Project, kept: &Option<String>| match kept
        .as_ref()
        .filter(|id| keep_ids && taken.insert(id.to_string()))
    {
        Some(id) => id.clone(),
        None => p.alloc_clip_id(),
    };
    let mut placed: HashSet<String> = HashSet::new();
    debug_assert_eq!(t.fps, p.fps(), "converted first (at_project_rate)");
    let track_of = |id: &str| tracks.get(id).cloned().unwrap_or_else(|| id.to_string());
    let carry = |list: &[Value], first: i64| {
        (!list.is_empty()).then(|| Effects {
            from: first,
            list: list.iter().cloned().map(Kept::from).collect(),
        })
    };

    let mut clips = Vec::new();
    let mut made: HashMap<usize, (String, String)> = HashMap::new();
    let mut links = ops::linked::Relink::new(p);
    for c in &t.clips {
        if c.is_block() {
            let (start, end) = (offset + c.start, offset + c.end());
            if end - start < 1 {
                continue;
            }
            let source_in = c.source_in;
            let title = c
                .title_from
                .as_ref()
                .and_then(|r| otio::titles::from_editor(r, p.height()))
                .zip(c.title.as_ref())
                .map(|(t, read)| otio::titles::with_keys_of(t, read))
                .or_else(|| c.title.clone());
            let takes = c.compound.is_some() || c.has_picture();
            let (effects, picture) = imported_picture(c, takes, p.frame_size(), warnings);
            let id = clip_id(p, &c.id);
            clips.push(id.clone());
            made.insert(c.key, (id.clone(), track_of(&c.track)));
            let clip_markers = ops::build_markers(
                p,
                c.markers
                    .iter()
                    .map(|k| ops::NewMarker {
                        kept: k.id.clone().filter(|_| keep_ids),
                        at: k.at,
                        duration: k.duration,
                        name: k.name.clone(),
                        color: Some(k.color.clone()),
                        note: k.note.clone(),
                        keywords: k.keywords.clone(),
                    })
                    .collect(),
            )?;
            let mut clip = Clip {
                id,
                media: String::new(),
                start,
                duration: end - start,
                source_in,
                phase: 0.0,
                video: c.video,
                audio: None,
                enabled: c.enabled,
                name: (!c.name.is_empty()).then(|| c.name.clone()),
                effects: carry(&effects, source_in),
                generator: c.generator.as_ref().map(|reference| {
                    otio::generators::read(reference, source_in).unwrap_or_else(|| {
                        Generator::Carried {
                            reference: reference.clone().into(),
                        }
                    })
                }),
                title,
                adjustment: c.adjustment,
                picture: picture.map(Into::into),
                compound: None,
                speed: c.speed.clone(),
                retime: c.retime,
                color: color(c),
                render_cache: crate::model::ClipCache::Auto,
                link: c
                    .link
                    .filter(|_| c.compound.is_some() || c.has_no_media())
                    .map(|l| links.of(l)),
                linked_at: None,
                color_group: c.color_group.clone().filter(|_| keep_ids),
                angle: c.compound.as_ref().and_then(|ic| ic.angle),
                versions: c.versions.clone(),
                takes: c.takes.clone().filter(|_| keep_ids),
                camera_raw: None,
                rendered: false,
                grade_modified: None,
                sound_channels: c.sound_channels.clone(),
                markers: clip_markers,
            };
            clip.linked_at = clip.link.and(c.linked_at);
            if !clip.takes_speed() {
                clip.speed = None;
            }
            let hi = clip.shown().1;
            if let Some(ic) = c.compound.as_ref() {
                clip.compound = Some(register_imported_compound(
                    p,
                    c,
                    ic,
                    hi,
                    reuse_compounds,
                    imported_compounds,
                ));
                if clip.name == p.clip_compound(&clip).map(|k| k.name.clone()) {
                    clip.name = None;
                }
            }
            put_imported(p, &track_of(&c.track), c.layer, clip);
            placed.insert(track_of(&c.track));
            continue;
        }
        let m = p.media(&ids[&media_key(c)]).expect("in the pool").clone();
        let frames = p.media_limit(&m);
        let label = if c.name.is_empty() { &m.name } else { &c.name };
        let mut start = offset + c.start;
        let end = offset + c.end();
        let mut source_in = c.source_in;
        let keys_from = c.key_origin();
        if c.video && m.info.video.is_none() {
            warnings.push(format!("{label}: {} has no video; left out", m.name));
            continue;
        }
        let still = m.is_still();
        if source_in < 0 && !still {
            warnings.push(format!(
                "{label}: {} frame(s) before the start of {} were left out",
                -source_in, m.name
            ));
            start -= source_in;
            source_in = 0;
        }
        let pace = c.pace();
        let inside = |k: i64| (0..frames).contains(&(source_in + pace.offset(k)));
        let duration = if still {
            (end - start).min(frames)
        } else {
            reach(end - start, |d| d < 1 || inside(d - 1))
        };
        if duration < end - start {
            let side = if pace.speed() < 0.0 {
                "before the start"
            } else {
                "past the end"
            };
            warnings.push(format!(
                "{label}: {} frame(s) {side} of {} were left out",
                end - start - duration.max(0),
                m.name
            ));
        }
        if duration < 1 {
            continue;
        }
        let (stream, channels) = imported_sound(&m.info, c);
        let audio = (c.audio && !m.info.audio.is_empty()).then(|| ClipAudio {
            stream,
            channels: channels.clone(),
            gain_db: c.gain_db.clamp(*GAIN.start(), *GAIN.end()),
            gain_keys: c
                .gain_keys
                .iter()
                .map(|k| crate::model::Keyframe {
                    frame: k.frame + keys_from,
                    ..*k
                })
                .collect(),
            muted: c.muted,
            pan: c.pan.clamp(*PAN.start(), *PAN.end()),
            pan_on: c.pan_on,
            pan_keys: c
                .pan_keys
                .iter()
                .map(|k| crate::model::Keyframe {
                    frame: k.frame + keys_from,
                    ..*k
                })
                .collect(),
            equalizer: c
                .equalizer
                .clone()
                .filter(|e| crate::equalizer::problem(e).is_none()),
            dialogue_leveler: c
                .dialogue_leveler
                .filter(|l| crate::leveler::problem(l).is_none()),
            compressor: c
                .compressor
                .filter(|k| crate::compressor::problem(k).is_none()),
            noise_reduction: c
                .noise_reduction
                .filter(|n| crate::noise_reduction::problem(n).is_none()),
            reverb: c.reverb.filter(|r| crate::reverb::problem(r).is_none()),
            plugins: c
                .audio_plugins
                .iter()
                .filter(|x| crate::plugins::problem(x).is_none())
                .cloned()
                .collect(),
            effects: carry(&c.audio_effects, c.source_in),
            voice_isolation: c
                .voice_isolation
                .filter(|v| ops::ISOLATION.contains(&v.amount)),
            fade_in: c.fade_in.filter(|f| crate::fades::problem(f).is_none()),
            fade_out: c.fade_out.filter(|f| crate::fades::problem(f).is_none()),
            elastic_wave: c.elastic_wave,
        });
        if audio.is_some() && !GAIN.contains(&c.gain_db) {
            warnings.push(format!(
                "{label}: gain {:.1} dB set to the nearest of -100..30 dB",
                c.gain_db
            ));
        }
        if !c.video && audio.is_none() {
            warnings.push(format!("{label}: {} has no audio; left out", m.name));
            continue;
        }
        let name = (!c.name.is_empty() && c.name != m.name && c.name != c.media.file_name)
            .then(|| c.name.clone());
        let takes = m.info.video.is_some();
        let (effects, picture) = imported_picture(c, takes, p.frame_size(), warnings);
        let effects = carry(&effects, c.source_in);
        let id = clip_id(p, &c.id);
        clips.push(id.clone());
        made.insert(c.key, (id.clone(), track_of(&c.track)));
        if let Some(i) = p.media.no(&m.id)
            && p.media[i].remote_versions.is_empty()
        {
            p.media[i].remote_versions = c.remote_versions.clone();
        }
        let own = picture.as_ref().and_then(|x| x.grade.as_ref());
        let versions =
            (c.versions.clone()).map(|v| ops::grade_versions::imported(p, &m.id, v, own));
        let clip_markers = ops::build_markers(
            p,
            c.markers
                .iter()
                .map(|k| ops::NewMarker {
                    kept: k.id.clone().filter(|_| keep_ids),
                    at: k.at,
                    duration: k.duration,
                    name: k.name.clone(),
                    color: Some(k.color.clone()),
                    note: k.note.clone(),
                    keywords: k.keywords.clone(),
                })
                .collect(),
        )?;
        let clip = Clip {
            id,
            media: m.id.clone(),
            start,
            duration,
            source_in,
            phase: c.source_rest,
            video: c.video,
            audio,
            enabled: c.enabled,
            name,
            effects,
            generator: None,
            title: None,
            adjustment: false,
            picture: picture.map(Into::into),
            compound: None,
            speed: c.speed.clone(),
            retime: c.retime,
            color: color(c),
            render_cache: crate::model::ClipCache::Auto,
            link: c.link.map(|l| links.of(l)),
            linked_at: c.link.and(c.linked_at),
            color_group: c.color_group.clone().filter(|_| keep_ids),
            angle: None,
            versions,
            takes: c.takes.clone().filter(|_| keep_ids),
            camera_raw: None,
            rendered: false,
            grade_modified: None,
            sound_channels: Vec::new(),
            markers: clip_markers,
        };
        put_imported(p, &track_of(&c.track), c.layer, clip);
        placed.insert(track_of(&c.track));
    }
    for id in &placed {
        if let Some(mut track) = p.rows_mut(id) {
            for k in 0..=track.layers.len() {
                track.row(k).sort();
            }
        }
    }
    ops::linked::link_blocks(p, &clips);
    let renamed_follows: HashMap<String, String> = t
        .clips
        .iter()
        .filter_map(|c| Some((c.id.clone()?, made.get(&c.key)?.0.clone())))
        .collect();
    ops::motion::remap_follows(p, &clips, t.grade.is_some(), &renamed_follows);
    if !t.has_audio_tracks {
        let pictures: Vec<String> = clips
            .iter()
            .filter(|id| {
                p.find_clip(id).is_some_and(|(ti, ci)| {
                    let c = &p.tracks.at(ti).clips[ci];
                    c.video && !c.is_block()
                })
            })
            .cloned()
            .collect();
        let sounds = ops::linked::with_sound(p, pictures.clone(), &ops::Source::default())?;
        clips.extend(sounds.into_iter().skip(pictures.len()));
    }
    for x in &t.transitions {
        let side = |k: Option<usize>| match k {
            None => Some(None),
            Some(k) => made.get(&k).map(Some),
        };
        let (Some(from), Some(to)) = (side(x.from), side(x.to)) else {
            continue;
        };
        let track = match (from, to) {
            (Some(f), Some(g)) if f.1 != g.1 => continue,
            (_, Some(g)) => &g.1,
            (Some(f), None) => &f.1,
            (None, None) => continue,
        };
        let id = match x
            .id
            .clone()
            .filter(|id| keep_ids && taken.insert(id.clone()))
        {
            Some(id) => id,
            None => p.alloc_transition_id(),
        };
        p.track_mut(track)
            .expect("made above")
            .transitions
            .push(Transition {
                id,
                from: from.map(|f| f.0.clone()),
                to: to.map(|g| g.0.clone()),
                before: x.before,
                after: x.after,
                otio: x.otio.clone().into(),
            });
    }
    let dropped = otio::transitions::prune(p);
    if dropped > 0 {
        warnings.push(otio::transitions::dropped(dropped));
    }
    let markers = t
        .markers
        .iter()
        .map(|k| ops::NewMarker {
            kept: k.id.clone().filter(|_| keep_ids),
            at: offset + k.at,
            duration: k.duration,
            name: k.name.clone(),
            color: Some(k.color.clone()),
            note: k.note.clone(),
            keywords: k.keywords.clone(),
        })
        .collect();
    let markers = ops::add_markers(p, markers)?;
    Ok((clips, markers))
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Lookup<'a> {
    pub(super) base: Option<&'a Path>,
    pub(super) dirs: &'a [PathBuf],
    pub(super) played: &'a [String],
}

pub(super) fn nested_media(
    p: &mut Project,
    clips: &[otio::ImportedClip],
    env: &dyn Env,
    at: Lookup,
) -> Result<MediaIds> {
    let among: Vec<&Media> = p
        .media
        .iter()
        .filter(|m| at.played.contains(&m.id))
        .collect();
    let mut ids: MediaIds = clips
        .iter()
        .filter(|c| !c.is_block())
        .filter_map(|c| {
            let m = otio::same_media(&c.media, &among)?;
            Some((media_key(c), m.id.clone()))
        })
        .collect();
    let others = clips.iter().filter(|c| !ids.contains_key(&media_key(c)));
    let (found, _) = find_media(p, others, env, at.dirs, false)?;
    ids.extend(found);
    Ok(ids)
}

pub(super) fn stack_imported(
    stack: &Value,
    video: Option<bool>,
    base: Option<&Path>,
    fallback_fps: Rational,
) -> Result<otio::Imported> {
    let kind = video.map(|v| if v { "Video" } else { "Audio" });
    let tracks: Vec<Value> = stack["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| kind.is_none_or(|k| t["kind"] == k))
        .cloned()
        .collect();
    let doc = json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": stack["name"],
        "global_start_time": {
            "OTIO_SCHEMA": "RationalTime.1",
            "value": 0.0,
            "rate": fallback_fps.as_f64(),
        },
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "children": tracks,
            "markers": stack["markers"],
        },
    });
    let mut t = otio::import(&doc, base)?;
    if video == Some(true) {
        t.has_audio_tracks = true;
        t.clips.retain(|c| c.video);
    }
    Ok(t)
}

pub(super) fn unpack_compound(
    p: &mut Project,
    cid: &str,
    env: &dyn Env,
    at: Lookup,
    depth: usize,
    imported_compounds: &mut HashMap<String, String>,
    warnings: &mut Vec<String>,
) -> Result<()> {
    let Some(k) = p.compound(cid).cloned() else {
        return Ok(());
    };
    if !k.tracks.is_empty() {
        return Ok(());
    }
    let Some(kept) = k.kept_otio.as_ref() else {
        return Ok(());
    };
    let mut t = stack_imported(kept, None, at.base, k.fps)?;
    if t.clips.is_empty() {
        return Ok(());
    }
    let mut played = otio::played_by(p, &k);
    for m in at.played {
        if !played.contains(m) {
            played.push(m.clone());
        }
    }
    let at = Lookup {
        played: &played,
        ..at
    };
    let ids = nested_media(p, &t.clips, env, at)?;
    let mut inner = Project::new(crate::model::Settings {
        fps: k.fps,
        drop_frame: k.counts_drop_frame(),
        ..p.flat_settings()
    });
    inner.media = std::mem::take(&mut p.media);
    inner.compounds = std::mem::take(&mut p.compounds);
    inner.next_id = p.next_id.clone();
    at_project_rate(&inner, &mut t, &ids);
    for s in &mut t.tracks {
        s.automation = Default::default();
        s.automation_armed = false;
    }
    let empty_tracks = HashMap::new();
    let ready = add_tracks(&mut inner, &t, true).and_then(|()| {
        place_imported(
            &mut inner,
            &t,
            &ids,
            PlaceOpts {
                offset: 0,
                tracks: &empty_tracks,
                keep_ids: false,
                reuse_compounds: false,
                compounds: imported_compounds,
            },
            warnings,
        )
    });
    p.media = std::mem::take(&mut inner.media);
    p.compounds = std::mem::take(&mut inner.compounds);
    p.next_id = inner.next_id;
    ready?;
    let children: Vec<String> = inner
        .tracks
        .iter()
        .flat_map(|tr| tr.clips)
        .filter_map(|c| c.compound.clone())
        .collect();
    let mut tracks = std::mem::take(&mut inner.tracks);
    tracks.retain(|tr| k.multicam || !tr.clips.is_empty());
    let inner_end = ops::compound::end_of(&tracks);
    if let Some(target) = p.compound_mut(cid) {
        target.tracks = tracks;
        target.frames = target.frames.max(inner_end);
        for m in inner.markers {
            let same = target.markers.iter().any(|x| {
                x.at == m.at
                    && x.duration == m.duration
                    && x.name == m.name
                    && x.color == m.color
                    && x.note == m.note
            });
            if !same {
                target.markers.push(m);
            }
        }
    }
    if depth > 0 {
        let mut seen = HashSet::new();
        for child_id in children {
            if seen.insert(child_id.clone())
                && let Err(e) = unpack_compound(
                    p,
                    &child_id,
                    env,
                    at,
                    depth - 1,
                    imported_compounds,
                    warnings,
                )
            {
                let label = p
                    .compound(&child_id)
                    .map(|ck| ck.name.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(child_id);
                warnings.push(format!(
                    "{label}: its clips weren't found, so it plays as a gap: {}",
                    e.message
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn fill_contents(
    p: &mut Project,
    ids: &[String],
    env: &dyn Env,
    at: Lookup,
    imported_compounds: &mut HashMap<String, String>,
    warnings: &mut Vec<String>,
) {
    let ids: HashSet<&String> = ids.iter().collect();
    let mut seen = HashSet::new();
    let pending: Vec<(String, String)> = p
        .tracks
        .iter()
        .flat_map(|t| t.clips)
        .filter(|c| ids.contains(&c.id))
        .filter_map(|c| {
            let cid = c.compound.as_ref()?;
            let k = p.compound(cid)?;
            (k.tracks.is_empty() && k.kept_otio.is_some() && seen.insert(cid.clone()))
                .then(|| (cid.clone(), p.clip_name(c).unwrap_or_else(|| c.id.clone())))
        })
        .collect();
    for (cid, label) in pending {
        if let Err(e) = unpack_compound(p, &cid, env, at, 8, imported_compounds, warnings) {
            warnings.push(format!(
                "{label}: its clips weren't found, so it plays as a gap: {}",
                e.message
            ));
        }
    }
}

pub(super) fn automation_pick(
    p: &Project,
    playhead: Option<i64>,
    at: Option<&OneOrMany<TimeSpec>>,
    range: Option<&crate::time::RangeSpec>,
) -> Result<ops::automation::Pick> {
    match (at, range) {
        (Some(_), Some(_)) => Err(Error::usage("give `at` or `range`, not both")),
        (None, Some(r)) => Ok(ops::automation::Pick::Range(ctx(p, playhead).range(r)?)),
        (Some(a), None) => {
            let mut frames = (a.to_vec().iter())
                .map(|t| resolve(p, t, playhead))
                .collect::<Result<Vec<_>>>()?;
            frames.sort_unstable();
            frames.dedup();
            Ok(ops::automation::Pick::At(frames))
        }
        (None, None) => Ok(ops::automation::Pick::All),
    }
}

pub(super) fn marked_span(
    p: &Project,
    playhead: Option<i64>,
    range: Option<&crate::time::RangeSpec>,
) -> Result<(i64, i64)> {
    match range {
        Some(range) => Ok(ctx(p, playhead).range(range)?),
        None => match (p.marks.mark_in, p.marks.mark_out) {
            (None, None) => Err(Error::usage("set In or Out, or give `range`")),
            (a, b) => Ok((a.unwrap_or(0), b.unwrap_or(p.end()))),
        },
    }
}

pub(super) fn decompose(
    p: &mut Project,
    id: &str,
    env: &dyn Env,
    (at, import): (Lookup, bool),
    imported_compounds: &mut HashMap<String, String>,
    warnings: &mut Vec<String>,
) -> Result<Vec<String>> {
    let (ti, ci) = p
        .find_clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if p.tracks.at(ti).locked && !import {
        return Err(Error::invalid(format!(
            "track {} is locked",
            p.tracks.at(ti).id
        )));
    }
    let cid = p.tracks.at(ti).clips[ci]
        .compound
        .clone()
        .ok_or_else(|| Error::invalid(format!("{id} isn't a compound clip")))?;
    if !import {
        for pid in ops::compound::block_of(p, id) {
            if let Some((pi, _)) = p.find_clip(&pid)
                && p.tracks.at(pi).locked
            {
                return Err(Error::invalid(format!(
                    "track {} is locked",
                    p.tracks.at(pi).id
                )));
            }
        }
    }
    if p.compound(&cid)
        .is_some_and(|k| k.tracks.is_empty() && k.kept_otio.is_some())
    {
        unpack_compound(p, &cid, env, at, 8, imported_compounds, warnings)?;
    }
    let (block, made) = ops::compound::unnest(p, id, ops::compound::Lay::InPlace, warnings)?;
    finish_decompose(id, &block, warnings);
    Ok(made)
}

pub(super) fn finish_decompose(id: &str, block: &Clip, warnings: &mut Vec<String>) {
    if let Some(e) = &block.effects {
        warnings.push(format!(
            "{id}'s own effects were dropped: {}",
            e.names().join(", ")
        ));
    }
    if block.picture.as_ref().is_some_and(|x| !x.is_usual()) {
        warnings.push(format!("{id}'s own picture settings were dropped"));
    }
}

pub(super) fn import_timeline(p: &mut Project, import: &Import, env: &dyn Env) -> Result<Value> {
    let Import {
        path,
        doc,
        mode,
        bin: timeline_bin,
        name: new_name,
        search,
        unpack,
        write,
        flatten,
        adopt_rate,
    } = *import;
    if mode == ImportMode::New && !ops::has_bin(p, timeline_bin) {
        return Err(Error::not_found(format!(
            "no bin {timeline_bin:?}; add it with bins.add"
        )));
    }
    if flatten && mode == ImportMode::Compound {
        return Err(Error::usage(
            "flatten decomposes compound clips: it can't import as one",
        ));
    }
    let (doc, file) = match (path, doc) {
        (Some(path), None) => {
            let file = env.open_timeline(path, unpack, write)?;
            let doc = serde_json::from_str::<Value>(&file.text).map_err(|e| {
                Error::usage(format!("{}: not an OTIO (JSON) file: {e}", path.display()))
            })?;
            (doc, Some(file))
        }
        (None, Some(doc)) => (doc.clone(), None),
        _ => {
            return Err(Error::usage(
                "timeline.import needs exactly one of `path` and `otio`",
            ));
        }
    };
    let base = file.as_ref().map(|f| f.base.as_path());
    let mut t = otio::import(&doc, base)?;
    let stem = path
        .and_then(Path::file_stem)
        .map(|s| s.to_string_lossy().into_owned());
    let name = match (t.name.as_str(), &stem) {
        ("", Some(stem)) => stem.clone(),
        (name, _) => name.to_string(),
    };
    let new_name = match (new_name.map(str::trim), &stem, t.name.trim()) {
        (Some(named), ..) => named.to_string(),
        (None, Some(stem), _) => stem.clone(),
        (None, None, "") => p.next_timeline_name(),
        (None, None, own) => own.to_string(),
    };
    if mode == ImportMode::New {
        ops::timelines::free_name(p, &new_name, None)?;
    }
    let meta = t.project.take();
    let wanted = meta
        .as_ref()
        .map(|meta| wanted_media(meta, &t, mode == ImportMode::Media));
    if mode == ImportMode::Compound {
        let warnings = std::mem::take(&mut t.warnings);
        t = otio::import(&otio::as_compound(&doc, &name)?, base)?;
        t.warnings = warnings;
    }
    let bundle = file.as_ref().and_then(|f| f.bundle.clone());
    let pool = meta
        .as_ref()
        .is_some_and(|m| mode == ImportMode::Media && !m.media.is_empty());
    let empties = matches!(mode, ImportMode::Replace | ImportMode::New) && t.warnings.is_empty();
    if t.clips.is_empty() && !pool && !empties {
        return Err(Error::invalid(format!(
            "nothing to import: the timeline has no clips{}",
            if t.warnings.is_empty() {
                String::new()
            } else {
                format!(" ({})", t.warnings.join("; "))
            }
        )));
    }
    let mut warnings = t.warnings.clone();
    if let Some(b) = bundle.as_ref().filter(|b| !b.unpacked) {
        warnings.push(format!(
            "the media weren't probed: a dry run doesn't unpack the bundle's {} file(s) into {}",
            b.files,
            b.folder.display()
        ));
        return Ok(json!({
            "name": name,
            "fps": t.fps,
            "clips": [],
            "media": [],
            "markers": [],
            "clips_in_file": t.clips.len(),
            "bundle": b,
            "warnings": warnings,
        }));
    }

    let mut dirs = search.to_vec();
    if let Some(b) = &bundle {
        dirs.push(b.folder.clone());
    }
    let at = Lookup {
        base,
        dirs: &dirs,
        ..Lookup::default()
    };
    let (ids, media) = match (&meta, &wanted) {
        (Some(meta), Some(wanted)) => {
            let bin = stem.as_deref().unwrap_or(&name).trim().replace('/', "-");
            let bin = if bin.is_empty() {
                "Imported".into()
            } else {
                bin
            };
            let kept = join_pool(p, meta, wanted, &bin)?;
            let mut ids = MediaIds::new();
            for c in t.clips.iter().filter(|c| !c.is_block()) {
                if let Some(id) = c.media_id.as_ref().and_then(|id| kept.get(id)) {
                    ids.insert(media_key(c), id.clone());
                }
            }
            let others = t.clips.iter().filter(|c| !ids.contains_key(&media_key(c)));
            let (found, mut media) = find_media(p, others, env, &dirs, search.is_empty())?;
            ids.extend(found);
            for id in kept.into_values() {
                if !media.contains(&id) {
                    media.push(id);
                }
            }
            (ids, media)
        }
        _ => find_media(p, &t.clips, env, &dirs, search.is_empty())?,
    };
    if mode == ImportMode::Media {
        let mut media = media;
        compound_media(p, &t, env, at, &mut media)?;
        return Ok(json!({
            "name": name,
            "fps": p.fps(),
            "clips": [],
            "media": media,
            "markers": [],
            "warnings": warnings,
        }));
    }

    let kept = p.timelines.is_empty() && p.compound_path.is_empty() && mode != ImportMode::New;
    if kept {
        p.keep_sheet();
    }
    if mode == ImportMode::Replace {
        for track in 0..p.tracks.len() {
            p.tracks.clips_mut(track).take();
        }
        p.markers.clear();
        p.marks = Default::default();
    }
    let made = mode == ImportMode::New;
    if made {
        ops::compound::close_all(p)?;
        let new = p.new_timeline(new_name, timeline_bin.to_string());
        p.add_timeline(new);
    }
    let empty = p.tracks.iter().all(|t| t.clips.is_empty());
    if empty {
        if p.settings.auto_format
            && let Some(v) = t
                .clips
                .iter()
                .filter(|c| !c.is_block())
                .find_map(|c| p.media(&ids[&media_key(c)])?.info.video.clone())
        {
            adopt_size(p, &v);
        }
        if p.compound_path.is_empty() {
            let drop = t.clips.iter().filter(|c| !c.is_block()).any(|c| {
                p.media(&ids[&media_key(c)])
                    .and_then(|m| m.info.timecode)
                    .is_some_and(|tc| tc.drop_frame)
            });
            let alone = p.timelines.len() <= usize::from(made) + usize::from(kept);
            let drop = drop && t.fps.has_drop_frame();
            match p.timeline_mut().and_then(|t| t.own.as_mut()) {
                Some(own) if adopt_rate => {
                    own.fps = t.fps;
                    own.drop_frame |= drop;
                }
                Some(_) => {}
                None if adopt_rate && alone => {
                    let rate = p.settings.fps;
                    p.settings.set_fps(t.fps);
                    p.settings.drop_frame |= drop;
                    groups_to_rate(p, rate);
                }
                None => {}
            }
            p.set_start_tc(t.start_tc);
            if let Some(grade) = t.grade.clone()
                && !grade.is_usual(p.frame_size())
                && let Some(open) = p.timeline_mut()
            {
                open.grade = Some(grade);
            }
            if let Some(buses) = t.buses.clone()
                && let Some(open) = p.timeline_mut()
            {
                open.buses = Some(buses);
                open.monitor = t.monitor.clone();
            }
            if !t.vcas.is_empty()
                && let Some(open) = p.timeline_mut()
            {
                open.vcas = t.vcas.clone();
                let vcas = t.vcas.as_slice();
                let gone = |on: &Option<String>| {
                    (on.as_deref()).is_some_and(|v| crate::model::Vca::position(vcas, v).is_none())
                };
                for b in open.buses.iter_mut().flatten().filter(|b| gone(&b.vca)) {
                    b.vca = None;
                }
                for x in p.tracks.heads_mut().filter(|x| gone(&x.vca)) {
                    x.vca = None;
                }
            }
            if t.automation
                && let Some(open) = p.timeline_mut()
            {
                open.automation = true;
            }
            if let Some(or) = t.offline_ref.clone() {
                let found = p
                    .media
                    .iter()
                    .find(|m| {
                        !m.removed
                            && m.matte.is_none()
                            && m.info.video.is_some()
                            && (or.paths.contains(&m.path)
                                || (!or.file_name.is_empty()
                                    && m.path
                                        .file_name()
                                        .is_some_and(|n| n == or.file_name.as_str())))
                    })
                    .map(|m| m.id.clone());
                let found = found.or_else(|| {
                    let probed = or
                        .paths
                        .iter()
                        .find_map(|path| env.probe(path).ok())
                        .or_else(|| {
                            (!or.file_name.is_empty())
                                .then(|| {
                                    env.find_file(&dirs, std::ffi::OsStr::new(&or.file_name))
                                        .iter()
                                        .find_map(|path| env.probe(path).ok())
                                })
                                .flatten()
                        })?;
                    let still = still_secs(p, env).ok()?;
                    let mut files = PoolFiles::of(p);
                    let (id, _) = add_media(p, &mut files, (probed, None), still);
                    Some(id)
                });
                let to_fps = p.fps();
                if let Some(media) = found
                    && let Some(open) = p.timeline_mut()
                {
                    let offset = crate::time::rescale(or.offset, t.fps, to_fps);
                    open.offline_ref = Some(crate::model::OfflineRef {
                        media,
                        offset,
                        offset_locked: or.offset_locked,
                    });
                }
            }
            p.settings.auto_format = false;
        }
    }
    if t.fps != p.fps() {
        warnings.push(kept_frames_note(t.fps, p.fps()));
    }
    ops::compound::check_imported_no_cycle(p, &t.clips)?;
    frames_kept(p, &mut t, &ids);
    let offset = if empty { 0 } else { p.end() };
    add_tracks(p, &t, empty)?;
    let mut imported_compounds = HashMap::new();
    let empty_tracks = HashMap::new();
    let (mut clips, markers) = place_imported(
        p,
        &t,
        &ids,
        PlaceOpts {
            offset,
            tracks: &empty_tracks,
            keep_ids: false,
            reuse_compounds: false,
            compounds: &mut imported_compounds,
        },
        &mut warnings,
    )?;
    let mut pending = compounds_among(p, &clips);
    while flatten && !pending.is_empty() {
        let mut next = Vec::new();
        for id in pending {
            if p.find_clip(&id).is_none() {
                continue;
            }
            let mut gone = vec![id.clone()];
            gone.extend(p.tied(&id));
            let made = decompose(
                p,
                &id,
                env,
                (at, true),
                &mut imported_compounds,
                &mut warnings,
            )?;
            clips.retain(|c| !gone.contains(c));
            next.extend(compounds_among(p, &made));
            clips.extend(made);
        }
        pending = next;
    }
    if mode == ImportMode::Compound || flatten && compounds_among(p, &clips).is_empty() {
        warnings.retain(|w| !w.starts_with(otio::COMPOUNDS_KEPT));
    }
    ops::compound::check_clips_no_cycle(p, &clips)?;
    fill_contents(p, &clips, env, at, &mut imported_compounds, &mut warnings);
    ops::nested::adopted(p, timeline_bin);
    if empty {
        let (i, o) = (t.marks.mark_in, t.marks.mark_out);
        if !matches!((i, o), (Some(i), Some(o)) if i >= o) {
            p.marks = crate::model::Marks {
                mark_in: i.filter(|&i| i >= 0),
                mark_out: o.filter(|&o| o > 0),
                audio: None,
            };
        }
    }
    let mut result = json!({
        "name": name,
        "fps": p.fps(),
        "clips": clips,
        "media": media,
        "markers": markers,
        "warnings": warnings,
    });
    if let Some(b) = bundle {
        result["bundle"] = json!(b);
    }
    Ok(result)
}

pub(super) fn compounds_among(p: &Project, ids: &[String]) -> Vec<String> {
    let all: HashSet<&str> = p
        .tracks
        .iter()
        .flat_map(|t| t.clips)
        .filter(|c| c.compound.is_some())
        .map(|c| c.id.as_str())
        .collect();
    ids.iter()
        .filter(|id| all.contains(id.as_str()))
        .cloned()
        .collect()
}

pub(super) fn same_file(r: &otio::MediaRef, m: &Media) -> bool {
    r.paths.contains(&m.path) && r.sequence.is_some() == m.sequence.is_some()
}

pub(super) fn wanted_media(
    meta: &otio::ProjectMeta,
    t: &otio::Imported,
    all: bool,
) -> HashSet<String> {
    let by_id: HashMap<&str, &Media> = meta.media.iter().map(|m| (m.id.as_str(), m)).collect();
    let mut agree: HashMap<&str, bool> = HashMap::new();
    let mut font_families: HashSet<String> = HashSet::new();
    for c in &t.clips {
        if let Some(title) = &c.title {
            otio::collect_title_fonts(title, &mut font_families);
        }
        if let Some(pic) = &c.picture {
            otio::collect_picture_fonts(pic, &mut font_families);
        }
        if !c.is_block()
            && let Some(m) = c.media_id.as_deref().and_then(|id| by_id.get(id))
        {
            let same = same_file(&c.media, m);
            agree
                .entry(&m.id)
                .and_modify(|a| *a &= same)
                .or_insert(same);
        }
    }
    for k in &meta.compounds {
        for c in k.tracks.iter().flat_map(|tr| tr.every_clip()) {
            if let Some(title) = &c.title {
                otio::collect_title_fonts(title, &mut font_families);
            }
            if let Some(pic) = &c.picture {
                otio::collect_picture_fonts(pic, &mut font_families);
            }
        }
    }
    for st in &meta.subtitles {
        otio::collect_subtitle_track_fonts(st, None, &mut font_families);
    }
    meta.media
        .iter()
        .filter(|m| {
            agree.get(m.id.as_str()).copied().unwrap_or(all)
                || m.font
                    .as_ref()
                    .is_some_and(|f| font_families.iter().any(|name| f.matches_family(name)))
        })
        .map(|m| m.id.clone())
        .collect()
}

pub(super) fn join_pool(
    p: &mut Project,
    meta: &otio::ProjectMeta,
    wanted: &HashSet<String>,
    bin: &str,
) -> Result<HashMap<String, String>> {
    let mut ids = HashMap::new();
    let mut files = PoolFiles::of(p);
    for m in meta.media.iter().filter(|m| wanted.contains(&m.id)) {
        let matte = (m.matte.as_ref()).map(|x| crate::model::Matte {
            of: x.of.as_ref().and_then(|of| ids.get(of).cloned()),
        });
        let same = match m.subclip {
            Some(s) => p
                .media
                .iter()
                .find(|x| x.path == m.path && x.subclip.is_some_and(|own| own.same_part(s))),
            None => files.find(p, (&m.path, &m.sequence), matte.as_ref()),
        };
        let bin = match m.bin.as_str() {
            "" => bin.to_string(),
            own => format!("{bin}/{own}"),
        };
        let id = match same {
            Some(x) if x.removed => {
                let id = x.id.clone();
                ops::add_bin(p, &bin)?;
                let x = p.media.get_mut(&id).expect("found");
                x.removed = false;
                x.bin = bin;
                id
            }
            Some(x) => x.id.clone(),
            None => {
                ops::add_bin(p, &bin)?;
                first_video_sets_format(p, &m.info);
                let id = p.alloc_media_id();
                let markers = (m.markers.iter())
                    .map(|k| Marker {
                        id: p.alloc_marker_id(),
                        ..k.clone()
                    })
                    .collect();
                let no = p.media.push(Media {
                    id: id.clone(),
                    markers,
                    bin,
                    proxy: None,
                    removed: false,
                    matte,
                    ..m.clone()
                });
                files.note(p, no);
                id
            }
        };
        ids.insert(m.id.clone(), id);
    }
    Ok(ids)
}

pub(super) fn compound_media(
    p: &mut Project,
    t: &otio::Imported,
    env: &dyn Env,
    at: Lookup,
    media: &mut Vec<String>,
) -> Result<()> {
    for c in &t.clips {
        let Some(k) = &c.compound else { continue };
        let inner = stack_imported(&k.stack, Some(c.video), at.base, k.fps)?;
        let (_, found) = find_media(p, &inner.clips, env, at.dirs, false)?;
        for id in found {
            if !media.contains(&id) {
                media.push(id);
            }
        }
        compound_media(p, &inner, env, at, media)?;
    }
    Ok(())
}

pub(super) fn put_imported(p: &mut Project, track: &str, layer: usize, clip: Clip) {
    let mut t = p.rows_mut(track).expect("made above");
    while t.layers.len() < layer {
        t.insert_layer(t.layers.len(), Vec::new());
    }
    t.row(layer).push(clip);
}

pub(super) fn add_tracks(p: &mut Project, t: &otio::Imported, settings: bool) -> Result<()> {
    let mut needed: Vec<&str> = t.clips.iter().map(|c| c.track.as_str()).collect();
    needed.extend(t.tracks.iter().map(|t| t.id.as_str()));
    needed.sort_by_key(|id| (!id.starts_with('V'), id[1..].parse::<usize>().unwrap_or(0)));
    needed.dedup();
    for id in needed {
        ops::ensure_track(p, id)?;
    }
    if settings {
        for s in &t.tracks {
            if let Some(track) = p.track_mut(&s.id) {
                track.locked = s.locked;
                track.muted = s.muted;
                track.solo = s.solo;
                track.solo_safe = s.solo_safe;
                track.format = s.format;
                track.volume_db = s.volume_db.clamp(
                    *crate::validate::FADER.start(),
                    *crate::validate::FADER.end(),
                );
                track.voice_isolation = s
                    .voice_isolation
                    .filter(|v| ops::ISOLATION.contains(&v.amount));
                track.video_enabled = s.video_enabled;
                track.render_cache = s.render_cache;
                track.sync_lock = s.sync_lock;
                track.auto_select = s.auto_select;
                track.color = s.color.clone();
                track.position_lock = s.position_lock;
                track.name = s.name.clone();
                track.dialogue_leveler = s.dialogue_leveler;
                track.duck = s.duck.clone();
                track.inserts.clone_from(&s.inserts);
                track.effects_in = s.effects_in;
                track.effects_order = s.effects_order;
                track.trim_db = s.trim_db;
                track.polarity = s.polarity;
                track.dynamics = s.dynamics.clone();
                track.equalizer = s.equalizer.clone();
                track.pan = s.pan;
                track.pan_on = s.pan_on;
                track.automation = s.automation.clone();
                track.automation_armed = s.automation_armed;
                track.monitor = s.monitor;
                track.adc = s.adc;
            }
        }
        let buses = p.buses().into_owned();
        let vcas = p.vcas().to_vec();
        for s in &t.tracks {
            if let Some(track) = p.track_mut(&s.id) {
                track.vca =
                    (s.vca.clone()).filter(|v| crate::model::Vca::position(&vcas, v).is_some());
                let mut outputs: Vec<String> = Vec::new();
                for o in &s.outputs {
                    let known = crate::model::Bus::position(&buses, o).is_some();
                    if known && !outputs.contains(o) && outputs.len() < crate::model::OUTPUTS_MOST {
                        outputs.push(o.clone());
                    }
                }
                track.outputs = outputs;
                track.sends = Vec::new();
                for send in &s.sends {
                    track.sends.push(send.clone());
                    if ops::buses::sends_problem(&buses, track).is_some() {
                        track.sends.pop();
                    }
                }
            }
        }
        crate::duck::tidy(p);
        crate::dynamics::tidy(p);
    }
    Ok(())
}

pub fn open_otio(
    doc: &Value,
    base: Option<&Path>,
    env: &dyn Env,
) -> Result<Option<(Project, Vec<String>)>> {
    let mut t = otio::import(doc, base)?;
    let Some(meta) = t.project.take() else {
        return Ok(None);
    };
    let mut p = Project::new(meta.settings);
    p.next_id = meta.next_id;
    p.media = MediaPool::of(meta.media).map_err(Error::invalid)?;
    p.bins = meta.bins;
    p.groups = meta.groups;
    p.color_groups = meta.color_groups;
    for g in &mut p.color_groups {
        g.grades_mut().for_each(crate::model::Grade::unshared);
    }
    p.tape_marks = meta.tape_marks;
    let mut timelines = meta.timelines;
    for t in &mut timelines {
        t.grade.iter_mut().for_each(crate::model::Grade::unshared);
    }
    p.timelines = timelines.into();
    p.recent = meta.recent;
    p.compounds = meta.compounds.into();
    if p.timeline().is_none() {
        let name = match t.name.trim() {
            "" => p.next_timeline_name(),
            own => own.to_string(),
        };
        let timeline = p.new_timeline(name, String::new());
        p.recent.insert(0, timeline.id.clone());
        p.timelines.push(timeline);
    }
    p.check_out();
    ops::nested::synced(&mut p);
    p.subtitles = meta.subtitles.into();
    p.set_start_tc(t.start_tc);
    let mut warnings = t.warnings.clone();
    let mut ids = MediaIds::new();
    for c in t.clips.iter().filter(|c| !c.is_block()) {
        let named = c.media_id.as_deref().and_then(|id| p.media(id));
        if let Some(m) = named.filter(|m| same_file(&c.media, m)) {
            ids.insert(media_key(c), m.id.clone());
        }
    }
    let others = t.clips.iter().filter(|c| !ids.contains_key(&media_key(c)));
    let (found, _) = find_media(&mut p, others, env, &[], false)?;
    ids.extend(found);
    if t.fps != p.fps() {
        warnings.push(kept_frames_note(t.fps, p.fps()));
    }
    frames_kept(&p, &mut t, &ids);
    add_tracks(&mut p, &t, true)?;
    let mut imported_compounds = seeded_compounds(&p);
    let empty_tracks = HashMap::new();
    let (clips, _) = place_imported(
        &mut p,
        &t,
        &ids,
        PlaceOpts {
            offset: 0,
            tracks: &empty_tracks,
            keep_ids: true,
            reuse_compounds: true,
            compounds: &mut imported_compounds,
        },
        &mut warnings,
    )?;
    fill_contents(
        &mut p,
        &clips,
        env,
        Lookup {
            base,
            ..Lookup::default()
        },
        &mut imported_compounds,
        &mut warnings,
    );
    p.marks = t.marks.clone();
    ops::nested::adopted(&mut p, "");
    ops::nested::synced(&mut p);
    ops::takes::kept(&mut p, &mut warnings);
    let problems = validate::violations(&p);
    if !problems.is_empty() {
        return Err(Error::invalid(format!(
            "the file's project is inconsistent: {}",
            problems.join("; ")
        )));
    }
    Ok(Some((p, warnings)))
}

pub fn project_from_otio(
    path: &Path,
    format: &Format,
    write: bool,
    env: &dyn Env,
) -> Result<(Project, Vec<String>)> {
    let file = env.open_timeline(path, None, write)?;
    let doc = serde_json::from_str::<Value>(&file.text)
        .map_err(|e| Error::usage(format!("{}: not an OTIO (JSON) file: {e}", path.display())))?;
    if otio::holds_project(&doc) {
        if !format.is_empty() {
            return Err(Error::usage(format!(
                "{} holds a vidcut project, with its own format: leave out the format",
                path.display()
            )));
        }
        if let Some(opened) = open_otio(&doc, Some(&file.base), env)? {
            return Ok(opened);
        }
    }
    let first = Format {
        drop_frame: None,
        ..format.clone()
    };
    let mut p = Project::new(first.settings()?);
    let import = Import {
        path: Some(path),
        doc: None,
        mode: ImportMode::New,
        bin: "",
        name: None,
        search: &[],
        unpack: None,
        write,
        flatten: false,
        adopt_rate: format.fps.is_none(),
    };
    let result = import_timeline(&mut p, &import, env)?;
    if let Some(d) = format.drop_frame {
        set_drop_frame(&mut p, d)?;
    }
    let mut warnings: Vec<String> =
        serde_json::from_value(result["warnings"].clone()).unwrap_or_default();
    let dropped = otio::transitions::prune(&mut p);
    if dropped > 0 {
        warnings.push(otio::transitions::dropped(dropped));
    }
    ops::nested::synced(&mut p);
    let problems = validate::violations(&p);
    if !problems.is_empty() {
        return Err(Error::internal(format!(
            "the imported project breaks invariants (a vidcut bug): {}",
            problems.join("; ")
        )));
    }
    Ok((p, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Fixture;
    use serde_json::json;

    #[test]
    fn to_rate_scales_track_and_vca_automation_when_not_kept() {
        let mut f = Fixture::new(&[(4.0, true)]);
        f.append("m1", 0, 50);
        f.ok(json!({"method": "vca.assign", "params": {"strip": "A1", "vca": "VCA1"}}));
        f.ok(json!({"method": "automation.button", "params": {"on": true}}));
        f.ok(json!({"method": "automation.add", "params": {
            "track": "A1", "param": "fader", "at": "10f", "value": -3.0
        }}));
        f.ok(json!({"method": "automation.add", "params": {
            "track": "VCA1", "param": "fader", "at": "10f", "value": -6.0
        }}));
        f.ok(json!({"method": "automation.add", "params": {
            "track": "VCA1", "param": "mute", "at": "20f", "value": 1.0
        }}));
        let doc = otio::export(f.editor.project(), "t", None, otio::Locations::Absolute).unwrap();
        let mut p = f.editor.project().clone();
        p.settings.set_fps(Rational::new(50, 1).unwrap());
        let mut kept = otio::import(&doc, None).unwrap();
        let ids: MediaIds = kept
            .clips
            .iter()
            .map(|c| (media_key(c), "m1".into()))
            .collect();
        frames_kept(&p, &mut kept, &ids);
        let a1_kept = kept.tracks.iter().find(|t| t.id == "A1").unwrap();
        assert_eq!(a1_kept.automation.fader[0].frame, 10);
        assert_eq!(kept.vcas[0].automation.fader[0].frame, 10);
        assert_eq!(kept.vcas[0].automation.mute[0].frame, 20);

        let mut scaled = otio::import(&doc, None).unwrap();
        at_project_rate(&p, &mut scaled, &ids);
        let a1_scaled = scaled.tracks.iter().find(|t| t.id == "A1").unwrap();
        assert_eq!(a1_scaled.automation.fader[0].frame, 20);
        assert_eq!(scaled.vcas[0].automation.fader[0].frame, 20);
        assert_eq!(scaled.vcas[0].automation.mute[0].frame, 40);
    }
}
