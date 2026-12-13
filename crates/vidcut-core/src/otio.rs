use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::model::{
    Clip, ClipFilter, Compound, Files, ImageSequence, Kept, Keyframe, Marker, Marks, Media,
    MediaPool, Project, Section, Settings, Speed, Timeline, TimelineSettings, Title, Track,
    TrackKind, TrackView, Tracks, Vca,
};
use crate::renumber::Moved;
use crate::store::{absolute_elsewhere, is_drive, windows_absolute};
use crate::time::{MOST_FRAMES, Rational, near};
use crate::values;

mod clip;
pub mod effects;
pub mod generators;
pub mod picture;
#[cfg(test)]
mod tests;
pub mod titles;
pub mod transitions;

pub use clip::{Counted, ImportedClip, ImportedCompound, MediaRef};

const VIDCUT: &str = "vidcut";
const EDITOR: &str = "Resolve_OTIO";
const MULTICAM: &str = "Multicam Clip";
const TIMELINE_CLIP: &str = "Timeline Clip";
pub const COMPOUNDS_KEPT: &str =
    "compound clips and nested timelines kept as blocks, playing their clips";
const EFFECTS_KEPT: &str = "clip effects kept on their clips but not shown or played";

fn read_json<T: DeserializeOwned>(v: &Value) -> Option<T> {
    (!v.is_null()).then(|| T::deserialize(v).ok()).flatten()
}

pub fn note_kept(warnings: &mut Vec<String>, names: &[String]) {
    let head = format!("{EFFECTS_KEPT}: ");
    let at = warnings.iter().position(|w| w.starts_with(&head));
    let mut all: Vec<String> = at.map_or_else(Vec::new, |i| {
        warnings[i][head.len()..]
            .split(", ")
            .map(String::from)
            .collect()
    });
    for n in names {
        if !all.contains(n) {
            all.push(n.clone());
        }
    }
    if all.is_empty() {
        return;
    }
    let note = format!("{head}{}", all.join(", "));
    match at {
        Some(i) => warnings[i] = note,
        None => warnings.push(note),
    }
}

fn with(mut small: Value, big: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    for (key, value) in big {
        small[key] = value;
    }
    small
}

fn rt(value: f64, rate: f64) -> Value {
    json!({ "OTIO_SCHEMA": "RationalTime.1", "rate": rate, "value": value })
}

fn range(start: f64, duration: f64, rate: f64) -> Value {
    json!({
        "OTIO_SCHEMA": "TimeRange.1",
        "start_time": rt(start, rate),
        "duration": rt(duration, rate),
    })
}

fn gap(frames: i64, rate: f64) -> Value {
    json!({
        "OTIO_SCHEMA": "Gap.1",
        "name": "",
        "source_range": range(0.0, frames as f64, rate),
        "effects": [],
        "markers": [],
        "enabled": true,
        "metadata": {},
    })
}

fn otio_color(c: &str) -> &'static str {
    match c {
        "red" | "rose" => "RED",
        "pink" | "fuchsia" => "PINK",
        "yellow" | "lemon" | "sand" | "cream" => "YELLOW",
        "green" | "mint" => "GREEN",
        "cyan" | "sky" => "CYAN",
        "purple" | "lavender" => "PURPLE",
        "cocoa" => "ORANGE",
        _ => "BLUE",
    }
}

fn our_color(c: &str) -> &'static str {
    match c.to_ascii_uppercase().as_str() {
        "RED" => "red",
        "PINK" | "MAGENTA" => "pink",
        "ORANGE" => "cocoa",
        "YELLOW" => "yellow",
        "GREEN" => "green",
        "CYAN" => "cyan",
        "PURPLE" => "purple",
        "WHITE" => "cream",
        _ => "blue",
    }
}

fn otio_clip_color(name: &str) -> Option<Value> {
    let (n, [r, g, b]) = crate::ops::CLIP_COLORS.iter().find(|(n, _)| *n == name)?;
    let mut title = n.to_string();
    title[..1].make_ascii_uppercase();
    let x = |v: &u8| f64::from(*v) / 255.0;
    Some(json!({
        "OTIO_SCHEMA": "Color.1",
        "name": title,
        "r": x(r),
        "g": x(g),
        "b": x(b),
        "a": 1.0,
    }))
}

fn clip_color(item: &Value) -> Option<String> {
    let c = &item["color"];
    let name = c["name"].as_str().unwrap_or("").to_ascii_lowercase();
    let colors = crate::ops::CLIP_COLORS;
    if let Some((n, _)) = colors.iter().find(|(n, _)| *n == name) {
        return Some(n.to_string());
    }
    let rgb = [&c["r"], &c["g"], &c["b"]].map(|v| v.as_f64().map(|v| v * 255.0));
    let [Some(r), Some(g), Some(b)] = rgb else {
        return None;
    };
    let off = |[x, y, z]: &[u8; 3]| {
        (f64::from(*x) - r).powi(2) + (f64::from(*y) - g).powi(2) + (f64::from(*z) - b).powi(2)
    };
    colors
        .iter()
        .min_by(|a, b| off(&a.1).total_cmp(&off(&b.1)))
        .map(|(n, _)| n.to_string())
}

#[derive(Debug, Clone, Copy)]
pub enum Locations<'a> {
    Absolute,
    Bundle(&'a HashMap<String, String>),
}

fn start_tc(m: &Media, fps: Rational) -> f64 {
    m.info.timecode.map_or(0.0, |tc| tc.frames_at(fps).round())
}

fn media_reference(p: &Project, m: &Media, locations: Locations, rate: f64) -> Value {
    let fps = p.fps();
    let frames = p.file_frames(m) as f64;
    let bundled = match locations {
        Locations::Bundle(names) => names.get(&m.id).cloned(),
        Locations::Absolute => None,
    };
    if let Some(s) = &m.sequence {
        let (base, s) = match bundled {
            Some(at) => bundled_sequence(&at, s),
            None => {
                let mut dir = m
                    .path
                    .parent()
                    .unwrap_or(Path::new("/"))
                    .to_string_lossy()
                    .into_owned();
                if !dir.ends_with(['/', std::path::MAIN_SEPARATOR]) {
                    dir.push(std::path::MAIN_SEPARATOR);
                }
                (dir, s.clone())
            }
        };
        let (prefix, padding, suffix) = s.parts();
        let pictures = m.info.video.as_ref().map_or(fps, |v| v.fps).as_f64();
        return json!({
            "OTIO_SCHEMA": "ImageSequenceReference.1",
            "name": m.name,
            "available_range": range(0.0, s.count as f64, pictures),
            "available_image_bounds": null,
            "target_url_base": base,
            "name_prefix": prefix,
            "name_suffix": suffix,
            "start_frame": s.first,
            "frame_step": 1,
            "rate": pictures,
            "frame_zero_padding": padding,
            "missing_frame_policy": "error",
            "metadata": {},
        });
    }
    let available = if m.is_still() {
        range(0.0, 1.0, rate)
    } else {
        range(start_tc(m, fps), frames, rate)
    };
    json!({
        "OTIO_SCHEMA": "ExternalReference.1",
        "name": m.name,
        "target_url": bundled.unwrap_or_else(|| m.path.to_string_lossy().into_owned()),
        "available_range": available,
        "available_image_bounds": null,
        "metadata": {},
    })
}

fn bundled_sequence(location: &str, s: &ImageSequence) -> (String, ImageSequence) {
    match location.rsplit_once('/') {
        Some((dir, pattern)) if !pattern.is_empty() => (
            format!("{dir}/"),
            ImageSequence {
                pattern: pattern.to_string(),
                ..s.clone()
            },
        ),
        _ => (location.to_string(), s.clone()),
    }
}

fn written_compound(p: &Project, k: &Compound, locations: Locations) -> Compound {
    let Locations::Bundle(names) = locations else {
        return k.clone();
    };
    let mut out = k.clone();
    if let Some(kept) = out.kept_otio.as_mut() {
        let bundled: Vec<&Media> = (p.compound_files(k).into_iter())
            .filter(|id| names.contains_key(*id))
            .filter_map(|id| p.media(id))
            .collect();
        bundle_nested(kept.make_mut(), &bundled, names, k.fps);
    }
    out
}

fn written(m: &Media, locations: Locations) -> Media {
    let at = match locations {
        Locations::Bundle(names) => names.get(&m.id),
        Locations::Absolute => None,
    };
    match (at, &m.sequence) {
        (Some(at), Some(s)) => {
            let (dir, s) = bundled_sequence(at, s);
            Media {
                path: PathBuf::from(dir).join(s.name(s.first)),
                sequence: Some(s),
                ..m.clone()
            }
        }
        (Some(path), None) => Media {
            path: PathBuf::from(path),
            ..m.clone()
        },
        (None, _) => m.clone(),
    }
}

pub fn exported(c: &Clip, a: i64, b: i64) -> bool {
    c.start.max(a) < c.end().min(b)
}

fn with_picture(c: &Clip, effects: Vec<Value>, g: i64, source: i64) -> Vec<Value> {
    let out = match &c.picture {
        None if crate::ops::picture::has_picture(c) => picture::with_link(effects, g, source),
        None => effects,
        Some(x) => {
            let mut out = crate::ops::picture::working((**x).clone());
            out.distortion = x.distortion;
            out.distortion_keys = x.distortion_keys.clone();
            out.lens_correction_off = x.lens_correction_off;
            let kept = effects
                .into_iter()
                .filter(|e| !picture::is_placing(e))
                .collect();
            picture::joined(kept, picture::effects(&out, g, source))
        }
    };
    picture::with_retime(out, c.retime)
}

fn collect_text_fonts(text: &str, out: &mut HashSet<String>) {
    for span in crate::rich::spans(text) {
        if let Some(face) = span
            .look
            .face
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out.insert(face.to_lowercase());
        }
    }
}

fn collect_title_fonts(t: &crate::model::Title, out: &mut HashSet<String>) {
    if let Some(font) = t
        .style
        .font
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.insert(font.to_lowercase());
    }
    collect_text_fonts(&t.text, out);
}

fn collect_subtitle_track_fonts(
    st: &crate::model::SubtitleTrack,
    span: Option<(i64, i64)>,
    out: &mut HashSet<String>,
) {
    if let Some((a, b)) = span
        && !st.cues.iter().any(|q| q.start.max(a) < q.end().min(b))
    {
        return;
    }
    let add = |s: &Option<String>, out: &mut HashSet<String>| {
        if let Some(f) = s.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            out.insert(f.to_lowercase());
        }
    };
    add(&st.style.font, out);
    for q in &st.cues {
        if let Some((a, b)) = span
            && q.start.max(a) >= q.end().min(b)
        {
            continue;
        }
        if let Some(s) = &q.style {
            add(&s.font, out);
        }
        for w in &q.words {
            if let Some(s) = &w.style {
                add(&s.font, out);
            }
        }
        collect_text_fonts(&q.text, out);
    }
}

fn collect_picture_fonts(pic: &crate::model::Picture, out: &mut HashSet<String>) {
    if let Some(comp) = &pic.composition {
        for n in &comp.nodes {
            if let crate::model::Tool::TextPlus(t) = &n.tool {
                let mut add = |s: Option<&str>| {
                    if let Some(font) = s.map(str::trim).filter(|f| !f.is_empty()) {
                        out.insert(font.to_lowercase());
                    }
                };
                add(t.font.as_deref());
                for m in &t.modifiers {
                    if let crate::model::TextModifier::CharacterLevelStyling(cls) = m {
                        for s in cls
                            .styles
                            .iter()
                            .chain(cls.style_keys.iter().flat_map(|k| k.styles.iter()))
                        {
                            add(s.font.as_deref());
                        }
                    }
                }
                collect_text_fonts(&t.text, out);
            }
        }
    }
}

fn collect_clip_fonts<'a>(
    p: &'a Project,
    c: &'a Clip,
    files: Files,
    out: &mut HashSet<String>,
    seen: &mut HashSet<&'a str>,
) {
    if let Some(t) = &c.title {
        collect_title_fonts(t, out);
    }
    if let Some(pic) = &c.picture {
        collect_picture_fonts(pic, out);
    }
    if let Some(k) = p.clip_compound(c)
        && seen.insert(k.id.as_str())
    {
        for child in clips_for(files, p.compound_tracks(k)) {
            collect_clip_fonts(p, child, files, out, seen);
        }
    }
}

fn clips_for(files: Files, tracks: &Tracks) -> Vec<&Clip> {
    match files {
        Files::Held => tracks.iter().flat_map(TrackView::every_clip).collect(),
        Files::Played => tracks.iter().flat_map(TrackView::playing).collect(),
    }
}

pub fn used_media(p: &Project, span: Option<(i64, i64)>) -> Vec<String> {
    media_for(p, Files::Held, span)
}

pub fn played_media(p: &Project, span: Option<(i64, i64)>) -> Vec<String> {
    media_for(p, Files::Played, span)
}

fn media_for(p: &Project, files: Files, span: Option<(i64, i64)>) -> Vec<String> {
    let (a, b) = span.unwrap_or((0, p.end()));
    let mut clips = clips_for(files, &p.tracks);
    clips.retain(|c| exported(c, a, b));
    files_of(p, files, &clips, span)
}

fn files_of<'a>(
    p: &'a Project,
    files: Files,
    clips: &[&'a Clip],
    span: Option<(i64, i64)>,
) -> Vec<String> {
    let mut families = HashSet::new();
    let mut seen = HashSet::new();
    for c in clips {
        collect_clip_fonts(p, c, files, &mut families, &mut seen);
    }
    for st in p.subtitles.iter() {
        collect_subtitle_track_fonts(st, span, &mut families);
    }
    let named = |m: &&Media| {
        (m.font.as_ref()).is_some_and(|f| families.iter().any(|name| f.matches_family(name)))
    };
    let fonts = (p.media.iter().filter(|m| !m.removed))
        .filter(named)
        .map(|m| m.id.as_str());
    let nested = p.compounds_held(clips.iter().copied());
    let offline = (p.timelines.iter())
        .filter(|t| nested.contains(t.id.as_str()))
        .filter_map(|t| t.offline_ref.as_ref())
        .chain(p.offline_ref())
        .filter(|_| files == Files::Held)
        .map(|r| r.media.as_str());
    let mut listed = HashSet::new();
    (p.files_for(files, clips.iter().copied()).into_iter())
        .chain(fonts)
        .chain(offline)
        .filter(|id| listed.insert(*id))
        .map(str::to_string)
        .collect()
}

pub(crate) fn pool_of<'a>(
    p: &'a Project,
    clips: &[&'a Clip],
    span: Option<(i64, i64)>,
) -> HashSet<String> {
    let mut pool: HashSet<String> = files_of(p, Files::Held, clips, span).into_iter().collect();
    let owners: Vec<String> = (p.media.iter().filter(|m| pool.contains(&m.id)))
        .filter_map(|m| m.matte.as_ref()?.of.clone())
        .collect();
    pool.extend(owners);
    pool
}

pub fn same_media<'a>(r: &MediaRef, among: &[&'a Media]) -> Option<&'a Media> {
    let kind = || {
        among
            .iter()
            .copied()
            .filter(|m| m.subclip.is_none() && m.sequence.is_some() == r.sequence.is_some())
    };
    if let Some(m) = kind().find(|m| r.paths.contains(&m.path)) {
        return Some(m);
    }
    let mut named = kind().filter(|m| m.path.file_name().is_some_and(|n| *n == *r.file_name));
    match (named.next(), named.next()) {
        (Some(m), None) => Some(m),
        _ => None,
    }
}

fn bundle_nested(
    v: &mut Value,
    bundled: &[&Media],
    names: &HashMap<String, String>,
    fps: Rational,
) {
    let s = schema(v);
    let found = if s.starts_with("ExternalReference") {
        v["target_url"]
            .as_str()
            .and_then(|url| locate(url, None, fps))
            .map(|r| ("target_url", r))
    } else if s.starts_with("ImageSequenceReference") {
        sequence_ref(v, None, fps)
            .ok()
            .map(|r| ("target_url_base", r))
    } else {
        None
    };
    if let Some((key, r)) = found {
        let m = same_media(&r, bundled);
        match (
            m.and_then(|m| names.get(&m.id)),
            m.and_then(|m| m.sequence.as_ref()),
        ) {
            (Some(to), Some(s)) if key == "target_url_base" => {
                let (base, s) = bundled_sequence(to, s);
                let (prefix, padding, suffix) = s.parts();
                v["target_url_base"] = json!(base);
                v["name_prefix"] = json!(prefix);
                v["name_suffix"] = json!(suffix);
                v["frame_zero_padding"] = json!(padding);
            }
            (Some(to), _) => v[key] = json!(to),
            (None, _) => {}
        }
        return;
    }
    match v {
        Value::Object(o) => o
            .values_mut()
            .for_each(|x| bundle_nested(x, bundled, names, fps)),
        Value::Array(a) => a
            .iter_mut()
            .for_each(|x| bundle_nested(x, bundled, names, fps)),
        _ => {}
    }
}

fn speed_of(
    effect: Value,
    item: &Value,
    fps: Rational,
    ramps: bool,
    unplayed: &mut Vec<String>,
) -> Speed {
    let mut speed = Speed {
        effect: None,
        ..Speed::constant(1.0)
    };
    if let Some(x) = effect["time_scalar"].as_f64() {
        speed = Speed::constant(x);
    } else {
        let placed = ramp(&effect, fps.as_f64())
            .filter(|_| ramps)
            .and_then(|sections| {
                let skip = ramp_skip(&sections, exact_start(item, fps)?)?;
                Some((sections, skip))
            });
        match placed {
            Some((sections, skip)) => {
                speed.sections = sections.into();
                speed.skip = skip;
            }
            None => warn(
                unplayed,
                schema(&effect).split('.').next().unwrap_or("speed"),
            ),
        }
    }
    let plain = speed.scalar().map(|x| crate::ops::time_effect(None, x));
    speed.effect = (plain.as_ref() != Some(&effect)).then(|| effect.into());
    speed
}

fn ramp(effect: &Value, fps: f64) -> Option<Vec<Section>> {
    let keys = effect["metadata"][EDITOR]["Key Frames"].as_array()?;
    let mut points = Vec::new();
    for k in keys {
        let k = k.as_array()?;
        let handle = |i: usize| k.get(i).and_then(Value::as_f64);
        let ease = match (k.get(2).and_then(Value::as_bool), handle(3), handle(5)) {
            (Some(true), Some(a), Some(c)) if a < 0.0 || c > 0.0 => {
                Some([a.min(0.0) * fps, c.max(0.0) * fps])
            }
            _ => None,
        };
        points.push((k.first()?.as_f64()? * fps, k.get(1)?.as_f64()? * fps, ease));
    }
    if points.first().map(|p| (p.0, p.1)) != Some((0.0, 0.0)) || points.len() < 2 {
        return None;
    }
    let ends: Vec<f64> = points.iter().map(|p| p.0).collect();
    for (j, p) in points.iter_mut().enumerate().skip(1) {
        if let (Some([a, c]), Some(&next)) = (&mut p.2, ends.get(j + 1)) {
            *a = a.max(ends[j - 1] - p.0);
            *c = c.min(next - p.0);
        }
    }
    let mut out: Vec<Section> = Vec::new();
    for w in points.windows(2) {
        let ((u0, s0, ease), (u1, s1, _)) = (w[0], w[1]);
        let speed = match u1 == u0 {
            true => 1.0,
            false => ((s1 - s0) / (u1 - u0) * 1e9).round() / 1e9,
        };
        if u1 < u0 || !speed.is_finite() {
            return None;
        }
        let at = u0.round() as i64;
        if out.last().is_some_and(|s| s.at > at) {
            return None;
        }
        out.push(Section {
            at,
            from: s0 + (at as f64 - u0) * speed,
            speed,
            ease: ease.filter(|_| !out.is_empty()),
        });
    }
    Some(out)
}

fn ramp_skip(map: &[Section], at: f64) -> Option<i64> {
    for (i, s) in map.iter().enumerate() {
        let next = map.get(i + 1).map_or(f64::INFINITY, |n| n.at as f64);
        if s.speed == 0.0 {
            if (s.from - at).abs() < 1e-6 {
                return Some(s.at);
            }
            continue;
        }
        let u = s.at as f64 + (at - s.from) / s.speed;
        if (i == 0 || u >= s.at as f64 - 1e-6) && u < next - 1e-6 {
            return Some(u.round() as i64);
        }
    }
    None
}

fn exact_start(item: &Value, fps: Rational) -> Option<f64> {
    let (v, r) = time(&item["source_range"]["start_time"])?;
    if schema(item).starts_with("Stack") {
        return Some(v / r * fps.as_f64());
    }
    let (bv, br) = time(&media_reference_of(item)["available_range"]["start_time"])?;
    Some((v / r - bv / br) * fps.as_f64())
}

fn kept_ramp(c: &Clip, effect: &Value, fps: f64) -> bool {
    let pace = c.pace();
    c.source_in == pace.shown() && ramp(effect, fps).is_some_and(|s| s[..] == pace.map[..])
}

fn ramp_effect(c: &Clip, end: Option<i64>, fps: f64) -> Value {
    let pace = c.pace();
    let map = &pace.map;
    let d = (c.source_in - pace.shown()) as f64;
    let abs = |u: f64| d + pace.position(u);
    let lo = pace.skip.min(map[0].at) as f64;
    let mut keys = vec![(0.0, 0.0, None)];
    let first = map[0];
    let zero = first.at as f64 - (d + first.from) / first.speed;
    let shown = map.get(1).map_or(pace.skip, |s| pace.skip.min(s.at)) as f64;
    let origin = if first.speed > 0.0 && zero <= shown {
        zero
    } else {
        keys.push((1.0, abs(lo), None));
        lo - 1.0
    };
    for (i, s) in map.iter().enumerate().skip(1) {
        let ease = pace
            .bend(i)
            .map(|[a, c]| [a, a * map[i - 1].speed, c, c * s.speed]);
        let (u, source) = (s.at as f64 - origin, d + s.from);
        if (u, source) != (0.0, 0.0) {
            keys.push((u, source, ease));
        }
    }
    let last = map[map.len() - 1];
    let clip_end = (pace.skip + c.duration) as f64;
    let u_end = match end.filter(|_| last.speed > 0.0) {
        Some(n) => last.at as f64 + (n as f64 - last.speed - d - last.from) / last.speed,
        None => clip_end,
    }
    .max(last.at as f64 + 1.0);
    keys.push((u_end - origin, abs(u_end), None));
    let (out, src, _) = keys[keys.len() - 1];
    let eased = keys.iter().any(|k| k.2.is_some());
    json!({
        "OTIO_SCHEMA": "TimeEffect.1",
        "metadata": {
            EDITOR: {
                "Key Frames": keys
                    .iter()
                    .map(|(o, s, e)| {
                        let [a, b, c, d] = e.unwrap_or_default().map(|x| x / fps);
                        json!([o / fps, s / fps, e.is_some(), a, b, c, d])
                    })
                    .collect::<Vec<_>>(),
                "Retime Mode": if eased { "SPEED" } else { "NONE" },
                "Speed Ratio": if out > 0.0 { src / out } else { 1.0 },
            }
        },
        "name": "",
        "effect_name": "",
    })
}

fn scalar(speed: Option<&Speed>) -> f64 {
    speed.and_then(Speed::scalar).unwrap_or(1.0)
}

fn first_shown(start: i64, len: i64, speed: Option<&Speed>) -> (i64, i64) {
    if let Some(s) = speed.filter(|s| s.scalar().is_none()) {
        let pace = crate::render::Pace::mapped(s.sections.clone(), s.skip);
        return (pace.shown(), s.skip);
    }
    let speed = scalar(speed);
    if speed >= 0.0 {
        return (start, 0);
    }
    let bottom = start as f64 + (len - 1) as f64 * -speed;
    let first = crate::render::source_frame(bottom);
    let phase = (bottom - first as f64).max(0.0);
    let skip = (0..1000)
        .find(|&k| (crate::render::Pace::of(speed, k).phase() - phase).abs() < 1e-6)
        .unwrap_or(0);
    (first, skip)
}

fn written_start(c: &Clip, s: i64, len: i64) -> f64 {
    if c.unretimed() {
        return c.source_in as f64 + c.phase + (s - c.start) as f64;
    }
    let first = c.source_at(s);
    match c.constant_speed() {
        None => c.source_in as f64 + c.phase + c.pace().exact(s - c.start),
        Some(x) if x < 0.0 => {
            let top = first as f64 + c.pace().after(s - c.start).sound(0.0);
            (top + c.phase + len as f64 * x).round()
        }
        Some(_) => first as f64 + c.phase,
    }
}

fn media_in(p: &Project, c: &Clip, m: Option<&Media>, s: i64) -> Option<f64> {
    let x = c.constant_speed()?;
    if x >= 0.0 {
        return None;
    }
    let top = c.source_at(s) as f64 + c.pace().after(s - c.start).sound(0.0);
    let frames = p.media_limit(m?) as f64;
    Some((frames - top) / -x / p.fps().as_f64())
}

fn with_speed(c: &Clip, end: Option<i64>, fps: f64, mut effects: Vec<Value>) -> Vec<Value> {
    if let Some(speed) = &c.speed {
        let effect = match (speed.scalar(), &speed.effect) {
            (Some(_), Some(e)) => (**e).clone(),
            (Some(x), None) => crate::ops::time_effect(None, x),
            (None, Some(e)) if kept_ramp(c, e, fps) => (**e).clone(),
            (None, _) => ramp_effect(c, end, fps),
        };
        effects.insert(0, effect);
    }
    effects
}

pub fn export(
    p: &Project,
    name: &str,
    span: Option<(i64, i64)>,
    locations: Locations,
) -> Result<Value> {
    export_drawn(p, name, span, locations, &|_| titles::Drawn::default())
}

pub fn export_drawn(
    p: &Project,
    name: &str,
    span: Option<(i64, i64)>,
    locations: Locations,
    drawn: &dyn Fn(&Title) -> titles::Drawn,
) -> Result<Value> {
    export_with(p, name, span, locations, drawn, &mut HashMap::new())
}

fn export_with(
    p: &Project,
    name: &str,
    span: Option<(i64, i64)>,
    locations: Locations,
    drawn: &dyn Fn(&Title) -> titles::Drawn,
    stacks: &mut HashMap<String, Value>,
) -> Result<Value> {
    let (a, b) = span.unwrap_or((0, p.end()));
    if b <= a {
        return Err(Error::invalid("nothing to export: the range is empty"));
    }
    let project = match span {
        None if p.compound_path.is_empty() => whole(p, locations),
        _ => part(p, name, (a, b), locations)?,
    };
    let tracks = tracks_of(p, (a, b), span, locations, drawn, stacks)?;
    let ours = json!({ "fps": p.fps(), "project": project });
    Ok(with(
        json!({
            "OTIO_SCHEMA": "Timeline.1",
            "name": name,
            "global_start_time": rt((p.start_tc() + a) as f64, p.fps().as_f64()),
        }),
        [
            ("tracks", tracks),
            (
                "metadata",
                with(
                    json!({ EDITOR: { "Resolve OTIO Meta Version": "1.0" } }),
                    [(VIDCUT, ours)],
                ),
            ),
        ],
    ))
}

fn whole(p: &Project, locations: Locations) -> Project {
    let mut out = p.clone();
    (out.rev, out.edited) = (0, None);
    out.tracks = Tracks::default();
    out.markers.clear();
    out.media
        .iter_mut()
        .for_each(|m| *m = written(m, locations));
    out.compounds = (p.compounds.iter())
        .map(|k| written_compound(p, k, locations))
        .collect();
    out
}

fn part(p: &Project, name: &str, (a, b): (i64, i64), locations: Locations) -> Result<Project> {
    let clips: Vec<&Clip> = (p.tracks.iter())
        .flat_map(TrackView::every_clip)
        .filter(|c| exported(c, a, b))
        .collect();
    let compounds = p.compounds_held(clips.iter().copied());
    let pool = pool_of(p, &clips, Some((a, b)));
    let inner = (compounds.iter())
        .filter_map(|id| p.compound(id))
        .flat_map(|k| p.compound_tracks(k).iter().flat_map(TrackView::every_clip));
    let open = p.timeline().filter(|_| p.compound_path.is_empty());
    let nested: Vec<&Timeline> = (p.timelines.iter())
        .filter(|t| compounds.contains(t.id.as_str()))
        .collect();
    let filters = (nested.iter().copied().chain(open)).filter_map(|t| match &t.clip_filter {
        ClipFilter::Grouped { group } => Some(group.as_str()),
        _ => None,
    });
    let groups: HashSet<&str> = (clips.iter().copied())
        .chain(inner)
        .filter_map(|c| c.color_group.as_deref())
        .chain(filters)
        .collect();
    let media = (p.media.iter())
        .filter(|m| pool.contains(&m.id))
        .map(|m| written(m, locations))
        .collect();
    let mut next_id = p.next_id.clone();
    let id = open.map_or_else(
        || {
            next_id.timeline += 1;
            format!("t{}", next_id.timeline - 1)
        },
        |t| t.id.clone(),
    );
    let mut grade = p.timeline_grade().cloned();
    grade.iter_mut().for_each(|g| g.renumber(&Moved(-a)));
    let timeline = Timeline {
        id: id.clone(),
        name: name.to_string(),
        bin: open.map(|t| t.bin.clone()).unwrap_or_default(),
        start_tc: p.start_tc() + a,
        own: (p.format() != TimelineSettings::of(&p.settings)).then(|| p.format()),
        grade,
        render: open.map(|t| t.render).unwrap_or_default(),
        clip_filter: open.map(|t| t.clip_filter.clone()).unwrap_or_default(),
        buses: open.and_then(|t| t.buses.clone()),
        monitor: open.and_then(|t| t.monitor.clone()),
        vcas: (p.vcas().iter())
            .map(|v| Vca {
                automation: v.automation.cut((a, b)),
                ..v.clone()
            })
            .collect(),
        automation: open.is_some_and(|t| t.automation),
        nested_end: None,
        offline_ref: p.offline_ref().cloned(),
        tracks: Tracks::default(),
        marks: Marks::default(),
        markers: Default::default(),
        subtitles: Default::default(),
    };
    let timelines: Vec<Timeline> = std::iter::once(timeline)
        .chain(nested.into_iter().cloned())
        .collect();
    Ok(Project {
        rev: 0,
        edited: None,
        media: MediaPool::of(media).map_err(Error::internal)?,
        tracks: Tracks::default(),
        compounds: (p.compounds.iter())
            .filter(|k| compounds.contains(k.id.as_str()))
            .map(|k| written_compound(p, k, locations))
            .collect(),
        nested: Default::default(),
        compound_path: Vec::new(),
        marks: p.marks.within((a, b)),
        tape_marks: Default::default(),
        markers: Default::default(),
        subtitles: crate::ops::subtitles::within(&p.subtitles, (a, b)),
        recent: timelines.iter().map(|t| t.id.clone()).collect(),
        timelines: timelines.into(),
        next_id,
        bins: p.bins.clone(),
        groups: Vec::new(),
        speakers: p.speakers.clone(),
        queue: Vec::new(),
        stills: Vec::new(),
        shared_nodes: p.shared_nodes.clone(),
        albums: Project::new(p.settings.clone()).albums,
        color_groups: (p.color_groups.iter())
            .filter(|g| groups.contains(g.id.as_str()))
            .cloned()
            .collect(),
        memories: Vec::new(),
        settings: p.settings.clone(),
    })
}

fn tracks_of(
    p: &Project,
    (a, b): (i64, i64),
    span: Option<(i64, i64)>,
    locations: Locations,
    drawn: &dyn Fn(&Title) -> titles::Drawn,
    stacks: &mut HashMap<String, Value>,
) -> Result<Value> {
    let heard = crate::ops::layers::heard(p);
    let (whole, p) = (p, heard.as_ref().unwrap_or(p));
    let rate = p.fps().as_f64();
    let bundled: Vec<&Media> = match locations {
        Locations::Bundle(names) => {
            let clips = (whole.tracks.iter())
                .flat_map(TrackView::every_clip)
                .filter(|c| c.compound.is_some() && exported(c, a, b));
            (p.files_held(clips).into_iter())
                .filter(|id| names.contains_key(*id))
                .filter_map(|id| p.media(id))
                .collect()
        }
        Locations::Absolute => Vec::new(),
    };
    let items = clip::Items {
        project: p,
        from: a,
        rate,
        locations,
        bundled,
        drawn,
        links: ties(p, a, b),
    };
    let (mut video_tracks, mut audio_tracks) = (Vec::new(), Vec::new());
    let mut layered: HashMap<&str, Vec<Value>> = HashMap::new();
    let over: Vec<(&str, Tracks)> = (whole.tracks.iter())
        .map(|t| (t.head.id.as_str(), crate::ops::layers::rows(t)))
        .collect();
    let mut row = |t: TrackView<'_>| -> Result<Vec<Value>> {
        let edits = transitions::Edits::of(t);
        let mut row = Vec::new();
        let mut end = a;
        for c in &t.clips {
            let (s, e) = (c.start.max(end), c.end().min(b));
            if e <= s {
                continue;
            }
            if s > end {
                row.push(gap(s - end, rate));
            }
            row.extend(transitions::head(p, &edits, c, s, &row, rate));
            row.push(items.item(c, (s, e), stacks)?);
            row.extend(transitions::tail(p, &edits, c, e, rate));
            end = e;
        }
        transitions::close(&mut row, rate);
        Ok(row)
    };
    for (id, rows) in &over {
        for t in rows.iter() {
            let made = otio_track("", TrackKind::Audio, row(t)?, true, json!({}));
            layered.entry(id).or_default().push(made);
        }
    }
    for t in &p.tracks {
        let mut own = t.bare();
        own.transitions.clear();
        if span.is_some() {
            own.automation = own.automation.cut((a, b));
        }
        let mut meta = with(json!({}), [("track", json!(own))]);
        if let Some(rows) = layered.remove(t.head.id.as_str()) {
            meta["layers"] = Value::Array(rows);
        }
        let (into, kind, on) = match t.kind {
            TrackKind::Video => (&mut video_tracks, "Video", t.video_enabled),
            TrackKind::Audio => (&mut audio_tracks, "Audio", !t.muted),
        };
        let editor = match t.kind {
            TrackKind::Video => json!({ "Locked": t.locked }),
            TrackKind::Audio => json!({
                "Locked": t.locked,
                "SoloOn": t.solo,
                "Audio Type": audio_type(t.format),
            }),
        };
        let name = (t.name.clone()).unwrap_or_else(|| format!("{kind} {}", into.len() + 1));
        let meta = with(json!({}), [(VIDCUT, meta), (EDITOR, editor)]);
        into.push(otio_track(&name, t.kind, row(t)?, on, meta));
    }
    let markers: Vec<Value> = p
        .markers
        .iter()
        .filter(|k| span.is_none() || (a..b).contains(&k.at))
        .map(|k| {
            let length = match span {
                Some(_) => k.duration.min(b - k.at),
                None => k.duration,
            };
            otio_marker(k, (k.at - a) as f64, length, rate)
        })
        .collect();
    Ok(with(
        json!({
            "OTIO_SCHEMA": "Stack.1",
            "name": "tracks",
            "source_range": null,
            "effects": [],
            "enabled": true,
            "metadata": {},
        }),
        [
            (
                "children",
                Value::Array(video_tracks.into_iter().chain(audio_tracks).collect()),
            ),
            ("markers", Value::Array(markers)),
        ],
    ))
}

fn otio_track(name: &str, kind: TrackKind, children: Vec<Value>, on: bool, meta: Value) -> Value {
    with(
        json!({
            "OTIO_SCHEMA": "Track.1",
            "name": name,
            "kind": match kind {
                TrackKind::Video => "Video",
                TrackKind::Audio => "Audio",
            },
            "source_range": null,
            "effects": [],
            "markers": [],
            "enabled": on,
        }),
        [("children", Value::Array(children)), ("metadata", meta)],
    )
}

fn otio_marker(k: &Marker, at: f64, length: i64, rate: f64) -> Value {
    json!({
        "OTIO_SCHEMA": "Marker.2",
        "name": k.name,
        "comment": k.note,
        "color": otio_color(&k.color),
        "marked_range": range(at, length as f64, rate),
        "metadata": {
            VIDCUT: { "marker": k },
            EDITOR: { "Note": k.note },
        },
    })
}

const UNSUPPORTED: &str = "Unsupported";

fn audio_type(f: crate::model::TrackFormat) -> String {
    use crate::model::TrackFormat as F;
    match f {
        F::Lrc => "3.0".into(),
        F::Lcr | F::Lrcs | F::Lcrs | F::Quad | F::FiveFilm | F::SevenFilm => UNSUPPORTED.into(),
        _ => f.title(),
    }
}

fn audio_type_read(s: &str) -> Option<crate::model::TrackFormat> {
    use crate::model::TrackFormat as F;
    match s {
        "3.0" => Some(F::Lrc),
        UNSUPPORTED => Some(F::Adaptive(16)),
        _ => F::parse(s).filter(|f| audio_type(*f) == s),
    }
}

fn compound_of(item: &Value, host_fps: Rational) -> ImportedCompound {
    let own = read_json(&item["metadata"][VIDCUT]["compound"])
        .filter(|k: &Compound| values::compound(k).is_empty());
    let fps = (own.as_ref().map(|k| k.fps))
        .or_else(|| {
            item["metadata"][EDITOR]["Sequence Fps"]
                .as_f64()
                .and_then(|r| rational(r).ok())
        })
        .unwrap_or(host_fps);
    let inner = item["children"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            t["children"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|i| !schema(i).starts_with("Transition"))
                .map(|i| item_len(i, fps))
                .sum::<i64>()
        })
        .max()
        .unwrap_or(0);
    let source_end = match (
        time(&item["source_range"]["start_time"]),
        time(&item["source_range"]["duration"]),
    ) {
        (Some((sv, sr)), Some((dv, dr))) => frames(sv, sr, fps) + frames(dv, dr, fps),
        _ => 0,
    };
    let sequence_id = item["metadata"][EDITOR]["Sequence ID"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let stack = clean_stack(item);
    ImportedCompound {
        fps,
        frames: inner.max(source_end),
        sequence_id: sequence_id.unwrap_or_else(|| stack_id(&stack)),
        stack: stack.into(),
        own,
    }
}

fn clean_stack(item: &Value) -> Value {
    let mut stack = item.clone();
    if let Some(o) = stack.as_object_mut() {
        for key in ["source_range", "effects", "markers"] {
            o.remove(key);
        }
    }
    if let Some(m) = stack
        .pointer_mut(&format!("/metadata/{EDITOR}"))
        .and_then(Value::as_object_mut)
    {
        m.remove("Link Group ID");
        m.remove("Channels");
    }
    if let Some(m) = stack["metadata"].as_object_mut() {
        m.remove(VIDCUT);
    }
    stack
}

fn stack_for(
    p: &Project,
    k: &Compound,
    drawn: &dyn Fn(&Title) -> titles::Drawn,
    stacks: &mut HashMap<String, Value>,
) -> Result<Value> {
    let tracks = p.compound_tracks(k);
    if tracks.is_empty()
        && k.marks.is_empty()
        && let Some(kept) = &k.kept_otio
    {
        return Ok((**kept).clone());
    }
    let frames = k.frames.max(crate::ops::compound::end_of(tracks));
    let mut inner = Project::new(Settings {
        fps: k.fps,
        drop_frame: k.counts_drop_frame(),
        ..p.flat_settings()
    });
    inner.tracks = tracks.clone();
    inner.marks = k.marks.clone();
    inner.media = p.media.clone();
    inner.compounds = p
        .compounds
        .iter()
        .filter(|other| other.id != k.id)
        .cloned()
        .collect();
    inner.nested = p.nested.clone();
    let mut stack = if !tracks.is_empty() && frames > 0 {
        tracks_of(
            &inner,
            (0, frames),
            Some((0, frames)),
            Locations::Absolute,
            drawn,
            stacks,
        )?
    } else {
        json!({
            "OTIO_SCHEMA": "Stack.1",
            "name": k.name,
            "children": [],
            "markers": [],
            "enabled": true,
        })
    };
    stack["name"] = json!(k.name);
    let mut meta = k
        .kept_otio
        .as_ref()
        .and_then(|kept| kept["metadata"].as_object())
        .cloned()
        .unwrap_or_default();
    meta.remove(VIDCUT);
    stack["metadata"] = Value::Object(meta);
    stack["metadata"][EDITOR]["Sequence Type"] = json!(compound_kind(p, k));
    stack["metadata"][EDITOR]["Sequence Fps"] = json!(k.fps.as_f64());
    if let Some(o) = stack.as_object_mut() {
        for key in ["source_range", "effects", "markers"] {
            o.remove(key);
        }
    }
    stack["metadata"][EDITOR]["Sequence ID"] = json!(&k.sequence_id);
    Ok(stack)
}

fn stacked(
    p: &Project,
    k: &Compound,
    drawn: &dyn Fn(&Title) -> titles::Drawn,
    stacks: &mut HashMap<String, Value>,
) -> Result<Value> {
    if let Some(made) = stacks.get(&k.id) {
        return Ok(made.clone());
    }
    let made = stack_for(p, k, drawn, stacks)?;
    stacks.insert(k.id.clone(), made.clone());
    Ok(made)
}

fn is_multicam(item: &Value) -> bool {
    schema(item).starts_with("Stack")
        && item["metadata"][EDITOR]["Sequence Type"] == MULTICAM
        && angle_of(item).is_none()
}

fn angle_of(item: &Value) -> Option<u32> {
    let n = item["metadata"][VIDCUT]["clip"]["angle"].as_u64()?;
    let multicam = item["metadata"][EDITOR]["Sequence Type"] == MULTICAM;
    u32::try_from(n).ok().filter(|n| multicam && *n > 0)
}

fn multicam_name(item: &Value) -> Option<String> {
    let at = angle_of(item)? as usize - 1;
    let name = item["name"].as_str()?;
    let tracks = item["children"].as_array()?;
    ["Video", "Audio"].into_iter().find_map(|kind| {
        let t = tracks.iter().filter(|t| t["kind"] == kind).nth(at)?;
        let angle = t["name"].as_str()?;
        let shown = name.strip_suffix(angle)?.strip_suffix(" - ")?;
        Some(shown.to_string())
    })
}

fn plain_reference(item: &Value) -> Option<Value> {
    let r = media_reference_of(item);
    let mut plain = if is_multicam(item) {
        generators::no_media()
    } else if schema(r).starts_with("MissingReference")
        && r["metadata"][EDITOR]["Media Url"].is_null()
    {
        r.clone()
    } else {
        return None;
    };
    generators::keep_channels(&mut plain, &item["metadata"][EDITOR]);
    Some(plain)
}

fn ties(p: &Project, a: i64, b: i64) -> HashMap<&str, i64> {
    let mut by_link: HashMap<u32, Vec<&Clip>> = HashMap::new();
    for c in p
        .tracks
        .iter()
        .flat_map(|t| t.clips)
        .filter(|c| exported(c, a, b))
    {
        if let Some(l) = c.link {
            by_link.entry(l).or_default().push(c);
        }
    }
    by_link
        .into_iter()
        .filter(|(_, list)| list.len() > 1)
        .flat_map(|(l, list)| list.into_iter().map(move |c| (c.id.as_str(), i64::from(l))))
        .collect()
}

pub(crate) fn is_compound_stack(v: &Value) -> bool {
    schema(v).starts_with("Stack") && !is_multicam(v)
}

pub(crate) fn stack_holds_any(v: &Value, ids: &std::collections::HashSet<String>) -> bool {
    let matched = match v["metadata"][EDITOR]["Sequence ID"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    {
        Some(s) => ids.contains(s),
        None => is_compound_stack(v) && ids.contains(&stack_id(&clean_stack(v))),
    };
    if matched {
        return true;
    }
    v["children"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|ch| stack_holds_any(ch, ids))
}

pub(crate) fn stack_id(stack: &Value) -> String {
    let h = crate::fingerprint::short_digest(stack.to_string().as_bytes());
    format!(
        "{{{}-{}-{}-{}-{}}}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

pub(crate) fn is_timeline_stack(v: &Value) -> bool {
    v["metadata"][EDITOR]["Sequence Type"] == TIMELINE_CLIP
}

pub fn compound_kind(p: &Project, k: &Compound) -> String {
    match &k.kept_otio {
        _ if k.multicam => MULTICAM,
        _ if p.nested.iter().any(|n| n.id == k.id) => TIMELINE_CLIP,
        Some(kept) => kept["metadata"][EDITOR]["Sequence Type"]
            .as_str()
            .filter(|n| !n.is_empty())
            .unwrap_or("compound"),
        None => "Compound Clip",
    }
    .to_string()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportedTransition {
    pub id: Option<String>,
    pub sound: bool,
    pub from: Option<usize>,
    pub to: Option<usize>,
    pub before: i64,
    pub after: i64,
    pub otio: Value,
}

fn track_head(otio: &Value, id: &str, kind: TrackKind, warnings: &mut Vec<String>) -> Track {
    let editor = &otio["metadata"][EDITOR];
    let enabled = otio["enabled"].as_bool().unwrap_or(true);
    let shown = otio["name"].as_str().filter(|n| !default_track_name(n));
    let own = otio["metadata"][VIDCUT].get("track").and_then(|v| {
        let read = Track::deserialize(v);
        if let Err(e) = &read {
            warn(
                warnings,
                &format!("what vidcut wrote on track {id} couldn't be read ({e})"),
            );
        }
        read.ok().filter(|t| t.kind == kind)
    });
    let mut t = own.unwrap_or_else(|| {
        let mut t = Track::new(id, kind);
        t.locked = editor["Locked"].as_bool().unwrap_or(false);
        t.name = shown.map(str::to_string);
        if kind == TrackKind::Audio {
            t.solo = editor["SoloOn"].as_bool().unwrap_or(false);
            t.format = (editor["Audio Type"].as_str())
                .and_then(audio_type_read)
                .unwrap_or_default();
        }
        t
    });
    t.id = id.to_string();
    if t.name.as_deref() != otio["name"].as_str() {
        t.name = shown.map(str::to_string);
    }
    match kind {
        TrackKind::Video => t.video_enabled = enabled,
        TrackKind::Audio => t.muted = !enabled,
    }
    t
}

fn default_track_name(name: &str) -> bool {
    let name = name.trim();
    let numbered = |prefix: &str| {
        name.strip_prefix(prefix)
            .is_some_and(|n| !n.is_empty() && n.trim_start().bytes().all(|b| b.is_ascii_digit()))
    };
    name.is_empty() || ["Video", "Audio", "V", "A"].into_iter().any(numbered)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    pub name: String,
    pub fps: Rational,
    pub start_tc: i64,
    pub clips: Vec<ImportedClip>,
    pub transitions: Vec<ImportedTransition>,
    pub tracks: Vec<Track>,
    pub markers: Vec<Marker>,
    pub own: bool,
    pub has_audio_tracks: bool,
    pub project: Option<Project>,
    pub warnings: Vec<String>,
}

fn schema(v: &Value) -> &str {
    v["OTIO_SCHEMA"].as_str().unwrap_or("")
}

fn time(v: &Value) -> Option<(f64, f64)> {
    let (value, rate) = (v["value"].as_f64()?, v["rate"].as_f64()?);
    (value.is_finite() && rate.is_finite() && rate > 0.0).then_some((value, rate))
}

fn rational(rate: f64) -> Result<Rational> {
    let exact = |den: i64| {
        let num = (rate * den as f64).round();
        (num >= 1.0 && (num / den as f64 - rate).abs() < 1e-6)
            .then(|| Rational::new(num as i64, den).ok())
            .flatten()
    };
    exact(1)
        .or_else(|| exact(1001))
        .or_else(|| Rational::snap_standard(rate))
        .or_else(|| exact(100))
        .or_else(|| exact(1000))
        .ok_or_else(|| Error::usage(format!("unsupported frame rate {rate}")))
}

fn frames(value: f64, rate: f64, fps: Rational) -> i64 {
    exact_frames(value, rate, fps).round() as i64
}

fn exact_frames(value: f64, rate: f64, fps: Rational) -> f64 {
    within_sums(match rational(rate) {
        Ok(r) if r == fps => value,
        _ => value * fps.as_f64() / rate,
    })
}

fn within_sums(frames: f64) -> f64 {
    let past = 2.0 * MOST_FRAMES as f64;
    frames.clamp(-past, past)
}

fn check_near(clips: &[ImportedClip], markers: &[Marker], start_tc: i64) -> Result<()> {
    let far = |what: String| {
        Error::invalid(format!(
            "{what} is past the limit of {MOST_FRAMES} frames in this OTIO file"
        ))
    };
    near(start_tc).map_err(|_| far("the start timecode".into()))?;
    for k in markers {
        (near(k.at).and(near(k.at.saturating_add(k.duration))))
            .map_err(|_| far(format!("marker {:?}", k.name)))?;
    }
    for c in clips {
        for at in [c.clip.start, c.clip.source_in] {
            (near(at).and(near(at.saturating_add(c.clip.duration))))
                .map_err(|_| far(format!("the time of clip {:?} on {}", c.label(), c.track)))?;
        }
    }
    Ok(())
}

fn exact_between(from: (f64, f64), to: (f64, f64), fps: Rational) -> f64 {
    if from.1 == to.1 {
        exact_frames(to.0 - from.0, to.1, fps)
    } else {
        within_sums((to.0 / to.1 - from.0 / from.1) * fps.as_f64())
    }
}

fn find_timeline(v: &Value) -> Option<&Value> {
    if schema(v).starts_with("Timeline.") {
        return Some(v);
    }
    v["children"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(find_timeline)
}

fn is_clip(item: &Value) -> bool {
    schema(item).starts_with("Clip.")
}

fn media_reference_of(item: &Value) -> &Value {
    if item.get("media_references").is_some() {
        let key = item["active_media_reference_key"]
            .as_str()
            .unwrap_or("DEFAULT_MEDIA");
        &item["media_references"][key]
    } else {
        &item["media_reference"]
    }
}

fn item_len(item: &Value, fps: Rational) -> i64 {
    if let Some((v, r)) = time(&item["source_range"]["duration"]) {
        return frames(v, r, fps);
    }
    if is_clip(item) {
        return time(&media_reference_of(item)["available_range"]["duration"])
            .map_or(0, |(v, r)| frames(v, r, fps));
    }
    let s = schema(item);
    let children = item["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| !schema(c).starts_with("Transition"))
        .map(|c| item_len(c, fps));
    if s.starts_with("Track") {
        children.sum()
    } else if s.starts_with("Stack") {
        children.max().unwrap_or(0)
    } else {
        0
    }
}

fn percent_decoded(s: &str) -> Option<String> {
    let hex = |b: u8| (b as char).to_digit(16);
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(windows)]
fn is_local_absolute(s: &str) -> bool {
    windows_absolute(s) || s.starts_with("//")
}

#[cfg(not(windows))]
fn is_local_absolute(s: &str) -> bool {
    s.starts_with('/')
}

#[cfg(windows)]
fn native(s: &str) -> PathBuf {
    PathBuf::from(s.replace('/', "\\"))
}

#[cfg(not(windows))]
fn native(s: &str) -> PathBuf {
    PathBuf::from(s)
}

fn bracketed(name: &str) -> Option<String> {
    let open = name.rfind('[')?;
    let close = open + name[open..].find(']')?;
    let (first, last) = name[open + 1..close].split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(first) && digits(last))
        .then(|| format!("{}{first}{}", &name[..open], &name[close + 1..]))
}

fn locate(url: &str, base: Option<&Path>, fps: Rational) -> Option<MediaRef> {
    let written = url.trim();
    if written.is_empty() {
        return None;
    }
    let (first, second) = match written.strip_prefix("file:") {
        Some(rest) => {
            let path = match rest.strip_prefix("//") {
                None => rest,
                Some(r) if r.starts_with('/') => r,
                Some(r) => match r.strip_prefix("localhost") {
                    Some(r) if r.starts_with('/') => r,
                    _ if windows_absolute(r) => r,
                    _ => return None,
                },
            };
            let path = path
                .strip_prefix('/')
                .filter(|p| windows_absolute(p))
                .unwrap_or(path);
            (percent_decoded(path), Some(path.to_string()))
        }
        None if written.find("://").is_some_and(|i| i > 1) => return None,
        None => (Some(written.to_string()), percent_decoded(written)),
    };
    let mut forms: Vec<String> = Vec::new();
    for f in [first, second].into_iter().flatten() {
        if !forms.contains(&f) {
            forms.push(f);
        }
    }
    let mut shown = forms.first()?.clone();
    let mut file_name = shown.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    let mut sequence = None;
    if let Some(first) = bracketed(&file_name) {
        for f in &mut forms {
            let dir = f.len() - f.rsplit(['/', '\\']).next().unwrap_or("").len();
            if let Some(name) = bracketed(&f[dir..]) {
                f.replace_range(dir.., &name);
            }
        }
        file_name = first;
        shown = forms[0].clone();
        sequence = Some(fps);
    }
    let mut paths: Vec<PathBuf> = Vec::new();
    for f in &forms {
        let local = is_local_absolute(f);
        if !local && !absolute_elsewhere(f) {
            if let Some(b) = base {
                paths.push(b.join(native(f)));
                #[cfg(not(windows))]
                if f.contains('\\') {
                    paths.push(b.join(f.replace('\\', "/")));
                }
            }
            continue;
        }
        if local {
            paths.push(native(f));
        }
        #[cfg(windows)]
        if !local {
            paths.push(PathBuf::from(f));
        }
        if let Some(b) = base {
            let parts: Vec<&str> = f
                .split(['/', '\\'])
                .filter(|s| !s.is_empty() && !is_drive(s))
                .collect();
            for k in (1..=parts.len().min(3)).rev() {
                let near = parts[parts.len() - k..]
                    .iter()
                    .fold(b.to_path_buf(), |p, s| p.join(s));
                paths.push(near);
            }
        }
    }
    let mut unique: Vec<PathBuf> = Vec::new();
    for p in paths {
        if !unique.contains(&p) {
            unique.push(p);
        }
    }
    Some(MediaRef {
        url: written.to_string(),
        shown,
        paths: unique,
        file_name,
        sequence,
    })
}

fn sequence_ref(r: &Value, base: Option<&Path>, fps: Rational) -> Result<MediaRef> {
    let bad = |why: &str| Error::media(format!("an image sequence {why}"));
    let url_base = r["target_url_base"]
        .as_str()
        .ok_or_else(|| bad("has no folder"))?;
    if r["frame_step"].as_i64().unwrap_or(1) != 1 {
        return Err(bad("skips numbers (frame_step)"));
    }
    let start = r["start_frame"].as_i64().unwrap_or(1);
    let padding = r["frame_zero_padding"].as_u64().unwrap_or(0) as usize;
    if padding > crate::model::FRAME_PAD_MAX {
        return Err(bad("pads the frame number too much"));
    }
    let first = format!(
        "{}{start:0padding$}{}",
        r["name_prefix"].as_str().unwrap_or(""),
        r["name_suffix"].as_str().unwrap_or("")
    );
    let mut url = url_base.to_string();
    if !url.is_empty() && !url.ends_with(['/', '\\']) {
        url.push('/');
    }
    url.push_str(&first);
    let rate = r["rate"].as_f64().and_then(|x| rational(x).ok());
    let mut m = locate(&url, base, fps).ok_or_else(|| bad(&format!("at {url_base:?}")))?;
    m.sequence = Some(rate.unwrap_or(fps));
    Ok(m)
}

fn clip_source(
    item: &Value,
    fps: Rational,
    base: Option<&Path>,
) -> Result<(MediaRef, f64, Counted)> {
    let reference = media_reference_of(item);
    let name = item["name"].as_str().unwrap_or("");
    let s = schema(reference);
    let unsupported =
        |url: &str| Error::media(format!("clip {name:?}: unsupported media URL {url:?}"));
    let media = if s.starts_with("ExternalReference") {
        let url = reference["target_url"].as_str().unwrap_or("");
        locate(url, base, fps).ok_or_else(|| unsupported(url))?
    } else if s.starts_with("ImageSequenceReference") {
        sequence_ref(reference, base, fps)
            .map_err(|e| Error::media(format!("clip {name:?}: {}", e.message)))?
    } else if let Some(url) = reference["metadata"][EDITOR]["Media Url"]
        .as_str()
        .filter(|_| s.starts_with("MissingReference"))
    {
        locate(url, base, fps).ok_or_else(|| unsupported(url))?
    } else {
        return Err(Error::media(format!(
            "clip {name:?} has no media file ({})",
            match s {
                "" => "no reference",
                s => s,
            }
        )));
    };
    let available = time(&reference["available_range"]["start_time"]);
    Ok(
        match (time(&item["source_range"]["start_time"]), available) {
            (Some(start), Some(base)) => (
                media,
                exact_between(base, start, fps),
                Counted::InFile { skipped: 0.0 },
            ),
            (Some((v, r)), None) => (media, exact_frames(v, r, fps), Counted::ByTimecode),
            (None, _) => (media, 0.0, Counted::InItem),
        },
    )
}

fn link_group(item: &Value) -> Option<i64> {
    item["metadata"][EDITOR]["Link Group ID"].as_i64()
}

fn editor_sources(item: &Value) -> Vec<(u32, u32)> {
    item["metadata"][EDITOR]["Channels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let track = u32::try_from(c["Source Track ID"].as_u64()?).ok()?;
            let ch = u32::try_from(c["Source Channel ID"].as_u64()?).ok()?;
            Some((track, ch))
        })
        .collect()
}

struct Between<'a> {
    item: &'a Value,
    prev: Option<usize>,
    next: usize,
}

fn walk<'a>(
    track: &'a Value,
    fps: Rational,
    warnings: &mut Vec<String>,
) -> (Vec<(i64, i64, &'a Value)>, Vec<Between<'a>>) {
    let mut out = Vec::new();
    let mut between = Vec::new();
    let mut t = 0;
    for item in track["children"].as_array().into_iter().flatten() {
        let s = schema(item);
        if s.starts_with("Transition") {
            between.push(Between {
                item,
                prev: out.len().checked_sub(1),
                next: out.len(),
            });
            continue;
        }
        if s.starts_with("Track") {
            warn(warnings, "nested tracks were left out (gaps instead)");
        } else if !s.starts_with("Gap") && !s.starts_with("Stack") && !is_clip(item) {
            warn(warnings, &format!("{s} items were left out (gaps instead)"));
        }
        let len = item_len(item, fps);
        out.push((t, len, item));
        t += len;
    }
    (out, between)
}

fn transitions_of(
    between: Vec<Between>,
    keys: &[Option<usize>],
    sound: bool,
    fps: Rational,
    out: &mut Vec<ImportedTransition>,
) {
    for b in between {
        let key = |i: Option<usize>| i.and_then(|i| keys.get(i).copied().flatten());
        let (from, to) = (key(b.prev), key(Some(b.next)));
        if from.is_none() && to.is_none() {
            continue;
        }
        let mut otio = b.item.clone();
        let mut offset = |k: &str| {
            let read = otio.as_object_mut().and_then(|o| o.remove(k));
            read.and_then(|x| time(&x))
                .map_or(0, |(v, r)| frames(v, r, fps))
        };
        let (before, after) = (offset("in_offset"), offset("out_offset"));
        if let Some(metadata) = otio.get_mut("metadata").and_then(Value::as_object_mut)
            && let Some(ours) = metadata.get_mut(VIDCUT).and_then(Value::as_object_mut)
        {
            ours.remove("transition");
            if ours.is_empty() {
                metadata.remove(VIDCUT);
            }
        }
        out.push(ImportedTransition {
            id: our_str(b.item, "transition"),
            sound,
            from,
            to,
            before,
            after,
            otio,
        });
    }
}

fn warn(warnings: &mut Vec<String>, w: &str) {
    if !warnings.iter().any(|x| x == w) {
        warnings.push(w.to_string());
    }
}

fn timeline_rate(tl: &Value, tracks: &[&Value]) -> Option<f64> {
    let mut counts: Vec<(f64, usize)> = Vec::new();
    for item in tracks
        .iter()
        .flat_map(|t| t["children"].as_array().into_iter().flatten())
    {
        if let Some((_, r)) = time(&item["source_range"]["duration"]) {
            match counts.iter_mut().find(|(x, _)| (x - r).abs() < 1e-6) {
                Some((_, n)) => *n += 1,
                None => counts.push((r, 1)),
            }
        }
    }
    let most = counts.iter().max_by_key(|(_, n)| *n).map(|(r, _)| *r);
    most.or_else(|| time(&tl["global_start_time"]).map(|(_, r)| r))
}

pub fn as_compound(doc: &Value, name: &str) -> Result<Value> {
    let tl = find_timeline(doc).ok_or_else(|| Error::usage("no Timeline in this OTIO file"))?;
    let tracks: Vec<&Value> = tl["tracks"]["children"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    let fps = file_rate(tl, &tracks)?;
    let mut stack = tl["tracks"].clone();
    stack["name"] = json!(name);
    stack["source_range"] = range(0.0, item_len(&tl["tracks"], fps) as f64, fps.as_f64());
    let track = |kind: &str| {
        json!({
            "OTIO_SCHEMA": "Track.1",
            "kind": kind,
            "children": [stack.clone()],
        })
    };
    let children: Vec<Value> = ["Video", "Audio"]
        .into_iter()
        .filter(|kind| tracks.iter().any(|t| t["kind"] == *kind))
        .map(track)
        .collect();
    Ok(json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": name,
        "global_start_time": tl["global_start_time"],
        "tracks": { "OTIO_SCHEMA": "Stack.1", "children": children },
        "metadata": { VIDCUT: { "fps": fps } },
    }))
}

fn file_rate(tl: &Value, tracks: &[&Value]) -> Result<Rational> {
    let ours = tl["metadata"][VIDCUT]["fps"]
        .as_str()
        .and_then(|s| s.parse::<Rational>().ok());
    match ours {
        Some(r) => Ok(r),
        None => rational(
            timeline_rate(tl, tracks)
                .ok_or_else(|| Error::usage("this OTIO file has no frame rate"))?,
        ),
    }
}

pub fn holds_project(doc: &Value) -> bool {
    doc["metadata"][VIDCUT]["project"].is_object()
}

fn our_str(item: &Value, key: &str) -> Option<String> {
    item["metadata"][VIDCUT][key].as_str().map(String::from)
}

pub fn import(doc: &Value, base: Option<&Path>) -> Result<Imported> {
    let tl = find_timeline(doc).ok_or_else(|| Error::usage("no Timeline in this OTIO file"))?;
    let tracks: Vec<&Value> = tl["tracks"]["children"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    let fps = file_rate(tl, &tracks)?;
    let start_tc = time(&tl["global_start_time"]).map_or(0, |(v, r)| frames(v, r, fps));
    let mut reader = clip::Reader {
        fps,
        base,
        unplayed: Vec::new(),
        titles: Vec::new(),
        warnings: Vec::new(),
    };

    let mut clips: Vec<ImportedClip> = Vec::new();
    let mut found = Vec::new();
    let mut heads: Vec<Track> = Vec::new();
    for (kind, named, short) in [
        (TrackKind::Video, "Video", "V"),
        (TrackKind::Audio, "Audio", "A"),
    ] {
        for (n, t) in tracks.iter().filter(|t| t["kind"] == named).enumerate() {
            let id = format!("{short}{}", n + 1);
            heads.push(track_head(t, &id, kind, &mut reader.warnings));
            let rows: Vec<&Value> = match t["metadata"][VIDCUT]["layers"].as_array() {
                Some(rows) if !rows.is_empty() => rows.iter().collect(),
                _ => vec![t],
            };
            for (layer, row) in rows.into_iter().enumerate() {
                let (items, between) = walk(row, fps, &mut reader.warnings);
                let mut keys = vec![None; items.len()];
                for (i, (start, len, item)) in items.into_iter().enumerate() {
                    let place = clip::Place {
                        key: clips.len(),
                        track: &id,
                        layer,
                        video: kind == TrackKind::Video,
                        start,
                        len,
                    };
                    match reader.item(item, &place) {
                        Ok(Some(c)) => {
                            keys[i] = Some(clips.len());
                            clips.push(c);
                        }
                        Ok(None) => {}
                        Err(e) => (reader.warnings).push(format!("{}; left as a gap", e.message)),
                    }
                }
                transitions_of(between, &keys, kind == TrackKind::Audio, fps, &mut found);
            }
        }
    }
    let clip::Reader {
        unplayed,
        titles: mut read_titles,
        mut warnings,
        ..
    } = reader;
    clips.sort_by(|x, y| (&x.track, x.layer, x.clip.start).cmp(&(&y.track, y.layer, y.clip.start)));
    let mut gone = 0;
    let mut kept: Vec<ImportedClip> = Vec::new();
    for c in clips {
        if kept.last().is_some_and(|k| {
            (&k.track, k.layer) == (&c.track, c.layer) && k.clip.end() > c.clip.start
        }) {
            gone += 1;
            continue;
        }
        kept.push(c);
    }
    let mut clips = kept;
    clips.sort_by_key(|c| c.clip.start);
    if gone > 0 {
        warnings.push(format!(
            "{gone} clip(s) that overlapped others on their track were left out"
        ));
    }
    let own = clips.iter().any(|c| c.own);
    if !own && clips.iter().all(|c| c.link.is_none()) {
        let mut next = 0;
        for i in 0..clips.len() {
            if clips[i].clip.video || clips[i].is_block() {
                continue;
            }
            let Some(j) = clips.iter().position(|v| {
                v.clip.video
                    && !v.is_block()
                    && v.media.url == clips[i].media.url
                    && (v.clip.start, v.clip.duration)
                        == (clips[i].clip.start, clips[i].clip.duration)
            }) else {
                continue;
            };
            let link = *clips[j].link.get_or_insert_with(|| {
                next += 1;
                next
            });
            clips[i].link = Some(link);
        }
    }
    let carried = clips.iter().flat_map(|c| {
        let sound = c.clip.audio.as_ref().and_then(|a| a.effects.as_ref());
        (c.clip.effects.iter()).chain(sound).flat_map(|e| e.names())
    });
    note_kept(&mut warnings, &carried.collect::<Vec<_>>());
    let (mut made, mut no_media): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for c in (clips.iter()).filter(|c| c.clip.generator.is_some() && !c.has_picture()) {
        let list = match c.clip.is_offline() {
            true => &mut no_media,
            false => &mut made,
        };
        warn(list, c.label());
    }
    read_titles.sort();
    read_titles.dedup();
    if !read_titles.is_empty() {
        warnings.push(format!(
            "titles read without what vidcut's titles lack (tracking, keyframes of the shadow \
             and the background): {}",
            read_titles.join(", ")
        ));
    }
    if !made.is_empty() {
        warnings.push(format!(
            "generators and titles kept as blocks but played as gaps: {}",
            made.join(", ")
        ));
    }
    if !no_media.is_empty() {
        warnings.push(format!(
            "clips read with no media, which play as gaps: {}",
            no_media.join(", ")
        ));
    }
    if !unplayed.is_empty() {
        warnings.push(format!(
            "time effects kept on their clips but played at normal speed: {}",
            unplayed.join(", ")
        ));
    }
    let mut nested: Vec<String> = Vec::new();
    for c in &clips {
        if let Some(k) = &c.compound {
            warn(&mut nested, k.name(c));
        }
    }
    if !nested.is_empty() {
        warnings.push(format!("{COMPOUNDS_KEPT}: {}", nested.join(", ")));
    }
    let have: HashSet<usize> = clips.iter().map(|c| c.key).collect();
    found.retain(|t| {
        [t.from, t.to]
            .into_iter()
            .flatten()
            .any(|k| have.contains(&k))
    });
    let mut names: Vec<String> = Vec::new();
    for t in (found.iter()).filter(|t| !transitions::plays_in(&t.otio, t.sound)) {
        warn(&mut names, &transitions::otio_name(&t.otio));
    }
    if !names.is_empty() {
        warnings.push(format!(
            "transitions kept on their edit points but played as cuts: {}",
            names.join(", ")
        ));
    }

    let listed =
        std::iter::once(&tl["tracks"]["markers"]).chain(tracks.iter().map(|t| &t["markers"]));
    let mut read: Vec<Marker> = (listed.flat_map(|list| list.as_array().into_iter().flatten()))
        .filter_map(|k| {
            let (v, r) = time(&k["marked_range"]["start_time"])?;
            Some(clip::marker(k, frames(v, r, fps), fps))
        })
        .filter(|k| k.at >= 0)
        .collect();
    read.sort_by_key(|k| k.at);
    let mut markers: Vec<Marker> = Vec::new();
    for k in read {
        let beside = markers.iter().rev().take_while(|x| x.at == k.at);
        if !beside.into_iter().any(|x| *x == k) {
            markers.push(k);
        }
    }
    let project = tl["metadata"][VIDCUT]
        .get("project")
        .and_then(|v| match Project::deserialize(v) {
            Ok(p) => Some(p),
            Err(e) => {
                warnings.push(format!(
                    "the vidcut project in the file couldn't be read ({e}): only its timeline was"
                ));
                None
            }
        })
        .map(|mut p| {
            if let Some(base) = base {
                for m in p.media.iter_mut().filter(|m| m.path.is_relative()) {
                    m.path = base.join(native(&m.path.to_string_lossy()));
                }
            }
            p
        });
    check_near(&clips, &markers, start_tc)?;
    Ok(Imported {
        name: tl["name"].as_str().unwrap_or("").to_string(),
        fps,
        start_tc,
        clips,
        transitions: found,
        own,
        has_audio_tracks: own || heads.iter().any(|t| t.kind == TrackKind::Audio),
        tracks: heads,
        markers,
        project,
        warnings,
    })
}

fn metadata_note(what: &str, named: &[&str]) -> Option<String> {
    (!named.is_empty()).then(|| {
        format!(
            "{what} stays in vidcut's own metadata, so other editors won't hear it: {}",
            named.join(", ")
        )
    })
}

pub fn unheard(p: &Project, span: Option<(i64, i64)>) -> Vec<(&'static str, String)> {
    use crate::model::{AudioPlugin, ClipAudio, FIRST_BUS, Insert};
    let (a, b) = span.unwrap_or((0, p.end()));
    let mut notes = Vec::new();
    let mut isolated: Vec<&str> = Vec::new();
    for t in &p.tracks {
        let track_heard = t.voice_isolation.and_then(|v| v.heard()).is_some()
            && t.clips
                .iter()
                .any(|c| c.audio.is_some() && exported(c, a, b));
        if track_heard {
            isolated.push(t.head.id.as_str());
        } else {
            isolated.extend(
                t.clips
                    .iter()
                    .filter(|c| {
                        c.audio.as_ref().is_some_and(|au| {
                            au.voice_isolation.is_some_and(|v| v.heard().is_some())
                        }) && exported(c, a, b)
                    })
                    .map(|c| c.id.as_str()),
            );
        }
    }
    if let Some(message) = metadata_note("Voice Isolation", &isolated) {
        notes.push(("voice_isolation_kept", message));
    }
    type ClipCheck = (&'static str, &'static str, fn(&ClipAudio) -> bool);
    type TrackCheck = (
        &'static str,
        &'static str,
        fn(&Project, TrackView<'_>) -> bool,
    );
    let clips: &[ClipCheck] = &[
        ("dialogue_leveler_kept", "The Dialogue Leveler", |au| {
            au.dialogue_leveler.is_some_and(|l| l.heard())
        }),
        ("compressor_kept", "The compressor", |au| {
            au.compressor.is_some_and(|c| c.heard())
        }),
        ("noise_reduction_kept", "Noise Reduction", |au| {
            au.noise_reduction.is_some_and(|n| n.heard())
        }),
        ("reverb_kept", "The Reverb", |au| {
            au.reverb.is_some_and(|r| r.heard())
        }),
        ("audio_plugins_kept", "The audio plugins", |au| {
            au.plugins.iter().any(AudioPlugin::heard)
        }),
    ];
    for &(code, what, heard) in clips {
        let named: Vec<&str> = p
            .tracks
            .iter()
            .flat_map(|t| t.clips)
            .filter(|c| c.audio.as_ref().is_some_and(heard) && exported(c, a, b))
            .map(|c| c.id.as_str())
            .collect();
        if let Some(message) = metadata_note(what, &named) {
            notes.push((code, message));
        }
    }
    let push_tracks = |notes: &mut Vec<(&'static str, String)>, checks: &[TrackCheck]| {
        for &(code, what, heard) in checks {
            let named: Vec<&str> = p
                .tracks
                .iter()
                .filter(|t| heard(p, *t))
                .filter(|t| {
                    t.clips
                        .iter()
                        .any(|c| c.audio.is_some() && exported(c, a, b))
                })
                .map(|t| t.head.id.as_str())
                .collect();
            if let Some(message) = metadata_note(what, &named) {
                notes.push((code, message));
            }
        }
    };
    let has_audio = p.tracks.iter().any(|t| {
        t.clips
            .iter()
            .any(|c| c.audio.is_some() && exported(c, a, b))
    });
    push_tracks(
        &mut notes,
        &[("ducking_kept", "Ducking", |_, t| {
            t.duck.as_ref().is_some_and(|d| d.on)
        })],
    );
    let mut dyn_named: Vec<String> = p
        .tracks
        .iter()
        .filter(|t| t.dynamics.as_ref().is_some_and(|d| d.heard()))
        .filter(|t| {
            t.clips
                .iter()
                .any(|c| c.audio.is_some() && exported(c, a, b))
        })
        .map(|t| t.id.clone())
        .collect();
    if has_audio {
        for bus in p.buses().iter() {
            if bus.dynamics.as_ref().is_some_and(|d| d.bus_heard()) {
                dyn_named.push(bus.id());
            }
        }
    }
    let dyn_refs: Vec<&str> = dyn_named.iter().map(String::as_str).collect();
    if let Some(message) = metadata_note("The track Dynamics", &dyn_refs) {
        notes.push(("track_dynamics_kept", message));
    }
    let mut fx_named: Vec<String> = p
        .tracks
        .iter()
        .filter(|t| {
            (t.effects_in && t.inserts.iter().any(Insert::heard))
                || !t.effects_order.is_default()
                || t.trim_db != 0.0
                || t.polarity
        })
        .filter(|t| {
            t.clips
                .iter()
                .any(|c| c.audio.is_some() && exported(c, a, b))
        })
        .map(|t| t.id.clone())
        .collect();
    if has_audio {
        for bus in p.buses().iter() {
            if (bus.effects_in && bus.inserts.iter().any(Insert::heard))
                || !bus.effects_order.is_default()
            {
                fx_named.push(bus.id());
            }
        }
    }
    let fx_refs: Vec<&str> = fx_named.iter().map(String::as_str).collect();
    if let Some(message) = metadata_note("The track effects", &fx_refs) {
        notes.push(("track_effects_kept", message));
    }
    push_tracks(
        &mut notes,
        &[
            ("track_equalizer_kept", "The track equalizer", |_, t| {
                t.equalizer.as_ref().is_some_and(|e| e.heard())
            }),
            (
                "track_dialogue_leveler_kept",
                "The Dialogue Leveler of a track",
                |_, t| {
                    t.dialogue_leveler.is_some_and(|l| l.heard()) && crate::leveler::fits(t.format)
                },
            ),
            ("track_fader_kept", "The track fader", |_, t| {
                t.volume_db != 0.0
            }),
            ("track_pan_kept", "The track pan", |_, t| {
                t.heard_pan() != 0.0
            }),
        ],
    );
    let mut auto_named: Vec<String> = p
        .tracks
        .iter()
        .filter(|t| !p.followed(*t).is_empty())
        .filter(|t| {
            t.clips
                .iter()
                .any(|c| c.audio.is_some() && exported(c, a, b))
        })
        .map(|t| t.id.clone())
        .collect();
    if has_audio {
        for v in p.vcas() {
            if !p.followed_vca(v).is_empty() {
                auto_named.push(v.id());
            }
        }
    }
    let auto_refs: Vec<&str> = auto_named.iter().map(String::as_str).collect();
    if let Some(message) = metadata_note("The track automation", &auto_refs) {
        notes.push(("track_automation_kept", message));
    }
    let layered: Vec<&str> = p
        .tracks
        .iter()
        .filter(|t| t.over().flatten().any(|c| exported(c, a, b)))
        .map(|t| t.head.id.as_str())
        .collect();
    if !layered.is_empty() {
        notes.push((
            "audio_layers_kept",
            format!(
                "Other editors get only the clips that play on these tracks: {}",
                layered.join(", ")
            ),
        ));
    }
    push_tracks(
        &mut notes,
        &[
            ("solo_safe_kept", "Solo Safe", |p, t| {
                t.solo_safe && !t.solo && !t.muted && p.any_solo()
            }),
            ("bus_outputs_kept", "Bus Outputs", |_, t| {
                t.outputs != [FIRST_BUS]
            }),
        ],
    );
    let mut send_named: Vec<String> = p
        .tracks
        .iter()
        .filter(|t| !t.sends.is_empty())
        .filter(|t| {
            t.clips
                .iter()
                .any(|c| c.audio.is_some() && exported(c, a, b))
        })
        .map(|t| t.id.clone())
        .collect();
    if has_audio {
        for bus in p.buses().iter() {
            if !bus.sends.is_empty() {
                send_named.push(bus.id());
            }
        }
    }
    let send_refs: Vec<&str> = send_named.iter().map(String::as_str).collect();
    if let Some(message) = metadata_note("Bus Sends", &send_refs) {
        notes.push(("bus_sends_kept", message));
    }
    push_tracks(
        &mut notes,
        &[("vca_kept", "The VCA", |_, t| t.vca.is_some())],
    );
    notes
}

#[cfg(test)]
mod unheard_tests {
    use super::*;
    use crate::test_support::Fixture;

    #[test]
    fn unheard_emits_clip_track_and_solo_safe_notes_in_order() {
        let mut f = Fixture::new(&[(4.0, true)]);
        f.append("m1", 0, 48);
        let mut p = f.editor.project().clone();
        let a1 = p.track_index("A1").unwrap();
        p.tracks.head_mut(a1).volume_db = -3.0;
        p.tracks.head_mut(a1).solo_safe = true;
        p.tracks.clip_mut(a1, 0).audio.as_mut().unwrap().reverb = Some(crate::reverb::first());
        let a2_id = crate::ops::add_track(&mut p, crate::model::TrackKind::Audio);
        let a2 = p.track_index(&a2_id).unwrap();
        p.tracks.head_mut(a2).solo = true;
        assert_eq!(
            unheard(&p, None),
            vec![
                (
                    "reverb_kept",
                    "The Reverb stays in vidcut's own metadata, so other editors won't hear it: c2"
                        .into(),
                ),
                (
                    "track_fader_kept",
                    "The track fader stays in vidcut's own metadata, so other editors won't hear it: A1".into(),
                ),
                (
                    "solo_safe_kept",
                    "Solo Safe stays in vidcut's own metadata, so other editors won't hear it: A1".into(),
                ),
            ]
        );
    }

    #[test]
    fn unheard_skips_clips_outside_export_span() {
        let mut f = Fixture::new(&[(4.0, true)]);
        f.append("m1", 0, 48);
        let mut p = f.editor.project().clone();
        let a1 = p.track_index("A1").unwrap();
        p.tracks.head_mut(a1).volume_db = -6.0;
        assert!(unheard(&p, Some((48, 96))).is_empty());
    }
}
