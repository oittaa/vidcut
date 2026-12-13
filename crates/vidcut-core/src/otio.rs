use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::model::TrackView;
use crate::model::Tracks;
use crate::model::{
    Bus, Clip, ClipAudio, Compound, Grade, ImageSequence, Kept, Keyframe, Marks, Media, Picture,
    Project, Section, Settings, Speed, Title, TrackKind,
};
use crate::store::{absolute_elsewhere, is_drive, windows_absolute};
use crate::time::{MOST_FRAMES, Rational, near};

pub mod effects;
pub mod generators;
pub mod picture;
#[cfg(test)]
mod tests;
pub mod titles;
pub mod transitions;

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
        let used: HashSet<String> = played_by(p, k).into_iter().collect();
        let bundled: Vec<&Media> = p
            .media
            .iter()
            .filter(|m| names.contains_key(&m.id) && used.contains(&m.id))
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

fn played<'a>(
    p: &'a Project,
    c: &'a Clip,
    used: &mut Vec<String>,
    seen: &mut HashSet<&'a str>,
    visiting: &mut HashSet<&'a str>,
) {
    match p.clip_compound(c) {
        Some(k) => {
            if !visiting.insert(k.id.as_str()) {
                return;
            }
            for c in p.compound_tracks(k).iter().flat_map(TrackView::every_clip) {
                played(p, c, used, seen, visiting);
            }
            visiting.remove(k.id.as_str());
        }
        None if !c.is_block() && seen.insert(&c.media) => used.push(c.media.clone()),
        None => {}
    }
}

pub fn played_by(p: &Project, k: &Compound) -> Vec<String> {
    let (mut used, mut seen, mut visiting) = (Vec::new(), HashSet::new(), HashSet::new());
    if visiting.insert(k.id.as_str()) {
        for c in p.compound_tracks(k).iter().flat_map(TrackView::every_clip) {
            played(p, c, &mut used, &mut seen, &mut visiting);
        }
    }
    used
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

pub(crate) fn collect_text_fonts(text: &str, out: &mut HashSet<String>) {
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

pub(crate) fn collect_title_fonts(t: &crate::model::Title, out: &mut HashSet<String>) {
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

pub(crate) fn collect_subtitle_track_fonts(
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

pub(crate) fn collect_picture_fonts(pic: &crate::model::Picture, out: &mut HashSet<String>) {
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
    out: &mut HashSet<String>,
    visiting: &mut HashSet<&'a str>,
) {
    if let Some(t) = &c.title {
        collect_title_fonts(t, out);
    }
    if let Some(pic) = &c.picture {
        collect_picture_fonts(pic, out);
    }
    if let Some(k) = p.clip_compound(c)
        && visiting.insert(k.id.as_str())
    {
        for child in p.compound_tracks(k).iter().flat_map(TrackView::every_clip) {
            collect_clip_fonts(p, child, out, visiting);
        }
        visiting.remove(k.id.as_str());
    }
}

pub fn used_media(p: &Project, span: Option<(i64, i64)>) -> Vec<String> {
    let (a, b) = span.unwrap_or((0, p.end()));
    let mut used: Vec<String> = Vec::new();
    let (mut seen, mut visiting) = (HashSet::new(), HashSet::new());
    let mut font_families = HashSet::new();
    for c in p.tracks.iter().flat_map(TrackView::every_clip) {
        if exported(c, a, b) {
            played(p, c, &mut used, &mut seen, &mut visiting);
            collect_clip_fonts(p, c, &mut font_families, &mut HashSet::new());
        }
    }
    for st in p.subtitles.iter() {
        collect_subtitle_track_fonts(st, span, &mut font_families);
    }
    for m in &p.media {
        if !m.removed
            && let Some(font) = &m.font
            && font_families.iter().any(|name| font.matches_family(name))
            && seen.insert(m.id.as_str())
        {
            used.push(m.id.clone());
        }
    }
    if let Some(r) = p.offline_ref()
        && p.media(&r.media).is_some_and(|m| !m.removed)
        && seen.insert(r.media.as_str())
    {
        used.push(r.media.clone());
    }
    used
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

#[derive(Default)]
struct SpeedNotes {
    unplayed: Vec<String>,
}

impl SpeedNotes {
    fn add(list: &mut Vec<String>, name: String) {
        if !list.contains(&name) {
            list.push(name);
        }
    }
}

fn speed_of(
    effect: Option<Value>,
    item: &Value,
    fps: Rational,
    ramps: bool,
    notes: &mut SpeedNotes,
) -> Option<Speed> {
    let effect = effect?;
    let ours =
        read_json::<Vec<Section>>(&item["metadata"][VIDCUT]["sections"]).filter(|s| !s.is_empty());
    let mut speed = Speed {
        effect: None,
        ..Speed::constant(1.0)
    };
    if let Some(sections) = ours.filter(|_| ramps) {
        speed.sections = sections.into();
    } else if let Some(x) = effect["time_scalar"].as_f64() {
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
            None => SpeedNotes::add(
                &mut notes.unplayed,
                schema(&effect)
                    .split('.')
                    .next()
                    .unwrap_or("speed")
                    .to_string(),
            ),
        }
    }
    let plain = speed.scalar().map(|x| crate::ops::time_effect(None, x));
    speed.effect = (plain.as_ref() != Some(&effect)).then(|| effect.into());
    Some(speed)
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
    let origin = if first.speed > 0.0 && abs(lo) >= 0.0 {
        first.at as f64 - (d + first.from) / first.speed
    } else {
        keys.push((1.0, abs(lo), None));
        lo - 1.0
    };
    for (i, s) in map.iter().enumerate().skip(1) {
        let ease = pace
            .bend(i)
            .map(|[a, c]| [a, a * map[i - 1].speed, c, c * s.speed]);
        keys.push((s.at as f64 - origin, d + s.from, ease));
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

fn source_start(
    meta: &Value,
    (at, counted): (f64, Counted),
    first: i64,
    speed: Option<&Speed>,
) -> (i64, f64, Counted) {
    if let Some(x) = meta["source_in"].as_i64() {
        return (x, meta["phase"].as_f64().unwrap_or(0.0), Counted::InItem);
    }
    match speed.map_or(Some(1.0), Speed::scalar) {
        Some(x) if x >= 0.0 => (first, at - first as f64, counted),
        _ => (first, 0.0, counted),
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

fn own_pace(meta: &mut Value, c: &Clip, s: i64) {
    if let Some(speed) = &c.speed {
        meta["source_in"] = json!(c.heard().source_at(s));
        if c.phase != 0.0 {
            meta["phase"] = json!(c.phase);
        }
        meta["skip"] = json!(speed.skip + s - c.start);
        if !matches!(&*speed.sections, [one] if one.at == 0 && one.from == 0.0) {
            meta["sections"] = json!(speed.sections);
        }
    }
}

fn our_skip(speed: &mut Option<Speed>, item: &Value) {
    if let (Some(s), Some(skip)) = (speed.as_mut(), item["metadata"][VIDCUT]["skip"].as_i64()) {
        s.skip = skip;
    }
}

fn our_keys(meta: &Value, key: &str) -> Option<Vec<Keyframe>> {
    read_json(meta.get(key)?)
}

fn our_pan_keys(meta: &Value) -> Option<Vec<Keyframe>> {
    our_keys(meta, "pan_keys")
        .and_then(|keys| {
            keys.into_iter()
                .map(|k| {
                    crate::keyframes::clamped_pan(k.value).map(|value| Keyframe { value, ..k })
                })
                .collect::<Result<Vec<_>>>()
                .ok()
        })
        .filter(|keys| crate::keyframes::pan_problem(keys).is_none())
}

fn write_sound_meta(meta: &mut Value, au: &ClipAudio, c: &Clip, s: i64) {
    let origin = c.content_at(s);
    meta["gain_db"] = json!(au.gain_db);
    if au.is_keyed() {
        meta["gain_keys"] = json!(effects::relative(&au.gain_keys, origin));
    }
    if au.pan != 0.0 || au.is_pan_keyed() {
        meta["pan"] = json!(au.pan);
    }
    if !au.pan_on {
        meta["pan_on"] = json!(false);
    }
    if au.is_pan_keyed() {
        meta["pan_keys"] = json!(effects::relative(&au.pan_keys, origin));
    }
    if let Some(eq) = &au.equalizer {
        meta["equalizer"] = json!(eq);
    }
    if let Some(l) = &au.dialogue_leveler {
        meta["dialogue_leveler"] = json!(l);
    }
    if let Some(k) = &au.compressor {
        meta["compressor"] = json!(k);
    }
    if let Some(n) = &au.noise_reduction {
        meta["noise_reduction"] = json!(n);
    }
    if let Some(r) = &au.reverb {
        meta["reverb"] = json!(r);
    }
    if !au.plugins.is_empty() {
        meta["audio_plugins"] = json!(au.plugins);
    }
    if let Some(v) = au.voice_isolation {
        meta["voice_isolation"] = json!(v);
    }
    if !au.elastic_wave.is_off() || c.speed.as_ref().is_some_and(|s| s.sections.len() > 1) {
        meta["elastic_wave"] = json!(au.elastic_wave);
    }
}

fn sound_effects(
    p: &Project,
    c: &Clip,
    au: &ClipAudio,
    (s, e): (i64, i64),
    rate: f64,
) -> Vec<Value> {
    with_speed(
        c,
        p.media(&c.media).map(|m| p.media_limit(m)),
        rate,
        effects::sound(
            au,
            c.source_at(s),
            (s > c.start, e < c.end()),
            c.content_at(s),
        ),
    )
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
    let heard = crate::ops::layers::heard(p);
    let (whole, p) = (p, heard.as_ref().unwrap_or(p));
    let fps = p.fps();
    let rate = fps.as_f64();
    let (a, b) = span.unwrap_or((0, p.end()));
    if b <= a {
        return Err(Error::invalid("nothing to export: the range is empty"));
    }
    let g = p.start_tc() + a;
    let item = |label: &str,
                c: &Clip,
                m: Option<&Media>,
                source: f64,
                frames: i64,
                enabled: bool,
                meta: Value,
                effects: Vec<Value>| {
        let tc_base = match m {
            Some(m) if m.is_still() => 0.0,
            Some(m) if m.sequence.is_some() => m.skipped_at(fps),
            Some(m) => start_tc(m, fps) + m.skipped_at(fps),
            None => 0.0,
        };
        let (start, reference) = match m {
            Some(m) if m.is_still() => (0.0, media_reference(p, m, locations, rate)),
            Some(m) => (tc_base + source, media_reference(p, m, locations, rate)),
            None => (
                source,
                match (&c.title, &c.generator) {
                    (Some(t), _) => {
                        titles::reference(t, p.height(), &drawn(t), source.round() as i64)
                    }
                    (None, Some(g)) => generators::reference(g, source.round() as i64),
                    (None, None) if c.adjustment => generators::adjustment_reference(),
                    (None, None) => Value::Null,
                },
            ),
        };
        let item_markers: Vec<Value> = c
            .markers
            .iter()
            .map(|k| otio_marker(k, tc_base + k.at as f64, k.duration.max(1), rate))
            .collect();
        with(
            json!({
                "OTIO_SCHEMA": "Clip.2",
                "name": label,
                "active_media_reference_key": "DEFAULT_MEDIA",
                "markers": item_markers,
                "enabled": enabled,
            }),
            [
                ("source_range", range(start, frames as f64, rate)),
                (
                    "media_references",
                    with(json!({}), [("DEFAULT_MEDIA", reference)]),
                ),
                ("effects", Value::Array(effects)),
                ("metadata", meta),
            ],
        )
    };
    let track = |name: &str, kind: &str, children: Vec<Value>, enabled: bool, meta: Value| {
        with(
            json!({
                "OTIO_SCHEMA": "Track.1",
                "name": name,
                "kind": kind,
                "source_range": null,
                "effects": [],
                "markers": [],
                "enabled": enabled,
            }),
            [("children", Value::Array(children)), ("metadata", meta)],
        )
    };
    let bundled: Vec<&Media> = match locations {
        Locations::Bundle(names) => {
            let nested: HashSet<String> = (whole.tracks.iter())
                .flat_map(|t| t.every_clip())
                .filter(|c| exported(c, a, b))
                .filter_map(|c| p.clip_compound(c))
                .flat_map(|k| played_by(p, k))
                .collect();
            p.media
                .iter()
                .filter(|m| names.contains_key(&m.id) && nested.contains(&m.id))
                .collect()
        }
        Locations::Absolute => Vec::new(),
    };
    let mut block = |c: &Clip,
                     m: Option<&Media>,
                     k: &Compound,
                     label: &str,
                     source: i64,
                     frames: i64,
                     effects: Vec<Value>|
     -> Result<Value> {
        let mut it = compound_item(
            p,
            c,
            m,
            k,
            label,
            (source, frames),
            effects,
            rate,
            drawn,
            stacks,
        )?;
        if let Locations::Bundle(names) = locations {
            bundle_nested(&mut it["children"], &bundled, names, k.fps);
        }
        Ok(it)
    };
    let shown_color = |c: &Clip| {
        c.color
            .as_deref()
            .or_else(|| p.media(&c.media).and_then(|m| m.color.as_deref()))
            .and_then(otio_clip_color)
    };
    let (mut video_tracks, mut audio_tracks) = (Vec::new(), Vec::new());
    let ties = ties(p, a, b);
    let over: Vec<(&str, Tracks)> = (whole.tracks.iter())
        .map(|t| (t.head.id.as_str(), crate::ops::layers::rows(t)))
        .collect();
    let rows: Vec<(Option<&str>, TrackView<'_>)> = (p.tracks.iter().map(|t| (None, t)))
        .chain((over.iter()).flat_map(|(id, rows)| rows.iter().map(|r| (Some(*id), r))))
        .collect();
    let mut layered: HashMap<&str, Vec<Value>> = HashMap::new();
    for &(under, t) in &rows {
        let (mut video, mut audio) = (Vec::new(), Vec::new());
        let (mut tv, mut ta) = (a, a);
        let edits = transitions::Edits::of(t);
        for c in &t.clips {
            let m = p.media(&c.media);
            if m.is_none() && !c.is_block() {
                return Err(Error::internal(format!("no media {}", c.media)));
            }
            let label = c
                .name
                .as_deref()
                .filter(|n| !n.is_empty())
                .map(str::to_string)
                .or_else(|| c.adjustment.then(|| Clip::ADJUSTMENT_CLIP.to_string()))
                .or_else(|| c.compound.is_some().then(|| p.clip_name(c)).flatten())
                .or_else(|| m.map(|m| m.name.clone()))
                .or_else(|| c.title.as_ref().map(|t| titles::name(t).to_string()))
                .or_else(|| {
                    c.generator
                        .as_ref()
                        .map(|g| crate::generators::name(g).to_string())
                })
                .unwrap_or_default();
            let (s, e) = (c.start.max(a), c.end().min(b));
            let shows = c.video && e > s;
            let sounds = c.audio.as_ref().map(|_| (s.max(ta), e));
            let sounds = sounds.filter(|(s, e)| e > s);
            let group = ties.get(c.id.as_str()).copied();
            if shows {
                if s > tv {
                    video.push(gap(s - tv, rate));
                }
                if let Some(x) = transitions::head(p, &edits, c, s, &video, rate) {
                    video.push(x);
                }
                let mut meta = json!({ "clip": c.id, "media": c.media, "color": c.color });
                if let Some(t) = &c.title {
                    meta["title"] = json!(t);
                }
                if let Some(x) = &c.picture {
                    meta["picture"] = json!(x);
                }
                if let Some(g) = &c.color_group {
                    meta["color_group"] = json!(g);
                }
                if let Some(v) = &c.versions {
                    meta["versions"] = json!(v);
                }
                if let Some(t) = &c.takes {
                    meta["takes"] = json!(t);
                }
                if let Some(r) = m.map(|m| &m.remote_versions).filter(|r| !r.is_empty()) {
                    meta["remote_versions"] = json!(r);
                }
                if m.is_some_and(Media::is_still) {
                    meta["source_in"] = json!(c.source_at(s));
                }
                own_pace(&mut meta, c, s);
                if let Some(x) = c.linked_at {
                    meta["linked_at"] = json!(x);
                }
                let mut metadata = with(json!({}), [(VIDCUT, meta)]);
                if let Some(g) = group {
                    metadata[EDITOR] = json!({ "Link Group ID": g });
                }
                if let Some(x) = media_in(p, c, m, s) {
                    metadata[EDITOR]["Media In"] = json!(x);
                }
                let effects = with_speed(
                    c,
                    m.map(|m| p.media_limit(m)),
                    rate,
                    c.effects.as_ref().map_or_else(Vec::new, |x| {
                        x.written(c.source_at(s), s > c.start, e < c.end())
                    }),
                );
                let effects = with_picture(c, effects, g, c.content_at(s));
                let compound = p.clip_compound(c);
                let mut it = match compound {
                    Some(k) => block(c, m, k, &label, c.source_at(s), e - s, effects)?,
                    None => item(
                        &label,
                        c,
                        m,
                        written_start(c, s, e - s),
                        e - s,
                        c.enabled,
                        metadata,
                        effects,
                    ),
                };
                if let Some(x) = shown_color(c) {
                    it["color"] = x;
                }
                if let Some(k) = compound {
                    tie(&mut it, k, group);
                    own_pace(&mut it["metadata"][VIDCUT], c, s);
                }
                video.push(it);
                if let Some(x) = transitions::tail(p, &edits, c, e, rate) {
                    video.push(x);
                }
                tv = e;
            }
            if c.is_sound_block() && c.is_offline() && e > s.max(ta) {
                let s = s.max(ta);
                if s > ta {
                    audio.push(gap(s - ta, rate));
                }
                if let Some(x) = transitions::head(p, &edits, c, s, &audio, rate) {
                    audio.push(x);
                }
                let mut editor = json!({});
                if let Some(kept) = c.generator.as_ref().and_then(generators::kept_channels) {
                    editor["Channels"] = json!(kept);
                }
                if let Some(g) = group {
                    editor["Link Group ID"] = json!(g);
                }
                let mut meta = json!({ "clip": c.id, "media": c.media, "color": c.color });
                if let Some(x) = c.linked_at {
                    meta["linked_at"] = json!(x);
                }
                let effects = c.effects.as_ref().map_or_else(Vec::new, |x| {
                    x.written(c.source_at(s), s > c.start, e < c.end())
                });
                let mut it = item(
                    &label,
                    c,
                    m,
                    written_start(c, s, e - s),
                    e - s,
                    c.enabled,
                    with(json!({}), [(VIDCUT, meta), (EDITOR, editor)]),
                    with_speed(c, None, rate, effects),
                );
                if let Some(x) = shown_color(c) {
                    it["color"] = x;
                }
                audio.push(it);
                if let Some(x) = transitions::tail(p, &edits, c, e, rate) {
                    audio.push(x);
                }
                ta = e;
            }
            if let (Some(au), Some((s, e))) = (&c.audio, sounds) {
                if s > ta {
                    audio.push(gap(s - ta, rate));
                }
                if let Some(x) = transitions::head(p, &edits, c, s, &audio, rate) {
                    audio.push(x);
                }
                let it = match p.clip_compound(c) {
                    Some(k) => {
                        let effects = sound_effects(p, c, au, (s, e), rate);
                        let mut it = block(c, m, k, &label, c.source_at(s), e - s, effects)?;
                        tie(&mut it, k, group);
                        if !c.sound_channels.is_empty() {
                            it["metadata"][EDITOR]["Channels"] = json!(
                                c.sound_channels
                                    .iter()
                                    .map(|&ch| {
                                        json!({ "Source Channel ID": ch, "Source Track ID": 0 })
                                    })
                                    .collect::<Vec<_>>()
                            );
                        }
                        it["enabled"] = json!(c.enabled && !au.muted);
                        let meta = &mut it["metadata"][VIDCUT];
                        if au.muted {
                            meta["muted"] = json!(true);
                            meta["enabled"] = json!(c.enabled);
                        }
                        write_sound_meta(meta, au, c, s);
                        own_pace(meta, c, s);
                        it
                    }
                    None => {
                        let mut meta = json!({
                            "clip": c.id, "media": c.media, "color": c.color, "stream": au.stream,
                        });
                        if !au.channels.is_empty() {
                            meta["channels"] = json!(au.channels);
                        }
                        if let Some(t) = &c.takes {
                            meta["takes"] = json!(t);
                        }
                        write_sound_meta(&mut meta, au, c, s);
                        own_pace(&mut meta, c, s);
                        if let Some(x) = c.linked_at {
                            meta["linked_at"] = json!(x);
                        }
                        let held = m.map_or_else(|| vec![0, 1], |m| m.info.heard(au));
                        let mut editor = json!({
                            "Channels": held
                                .iter()
                                .map(|&ch| {
                                    let (track, ch) = m
                                        .and_then(|m| m.info.sound_track_of(au.stream, ch))
                                        .unwrap_or((au.stream as usize, ch));
                                    json!({ "Source Channel ID": ch, "Source Track ID": track })
                                })
                                .collect::<Vec<_>>(),
                        });
                        if let Some(g) = group {
                            editor["Link Group ID"] = json!(g);
                        }
                        if let Some(x) = media_in(p, c, m, s) {
                            editor["Media In"] = json!(x);
                        }
                        let mut it = item(
                            &label,
                            c,
                            m,
                            written_start(c, s, e - s),
                            e - s,
                            !au.muted,
                            with(json!({}), [(VIDCUT, meta), (EDITOR, editor)]),
                            sound_effects(p, c, au, (s, e), rate),
                        );
                        if let Some(x) = shown_color(c) {
                            it["color"] = x;
                        }
                        it
                    }
                };
                audio.push(it);
                if let Some(x) = transitions::tail(p, &edits, c, e, rate) {
                    audio.push(x);
                }
                ta = e;
            }
        }
        transitions::close(&mut video, rate);
        transitions::close(&mut audio, rate);
        let mut meta = json!({
            "track": t.id, "locked": t.locked, "muted": t.muted, "solo": t.solo,
            "volume_db": t.volume_db, "video_enabled": t.video_enabled, "name": t.name,
        });
        if let Some(v) = t.voice_isolation {
            meta["voice_isolation"] = json!(v);
        }
        if let Some(l) = &t.dialogue_leveler {
            meta["dialogue_leveler"] = json!(l);
        }
        if let Some(d) = &t.duck {
            meta["duck"] = json!(d);
        }
        if t.kind == TrackKind::Audio && !t.inserts.is_empty() {
            meta["inserts"] = json!(t.inserts);
        }
        if !t.effects_in {
            meta["effects_in"] = json!(false);
        }
        if t.kind == TrackKind::Audio && !t.effects_order.is_default() {
            meta["effects_order"] = json!(t.effects_order);
        }
        if t.kind == TrackKind::Audio && t.trim_db != 0.0 {
            meta["trim_db"] = json!(t.trim_db);
        }
        if t.kind == TrackKind::Audio && t.polarity {
            meta["polarity"] = json!(true);
        }
        if t.kind == TrackKind::Audio && t.automation_armed {
            meta["automation_armed"] = json!(true);
        }
        if let Some(d) = &t.dynamics {
            meta["dynamics"] = json!(d);
        }
        if let Some(e) = &t.equalizer {
            meta["equalizer"] = json!(e);
        }
        if t.solo_safe {
            meta["solo_safe"] = json!(true);
        }
        if t.kind == TrackKind::Audio && t.outputs != [crate::model::FIRST_BUS] {
            meta["outputs"] = json!(t.outputs);
        }
        if t.kind == TrackKind::Audio && !t.sends.is_empty() {
            meta["sends"] = json!(t.sends);
        }
        if let Some(vca) = t.vca.as_ref().filter(|_| t.kind == TrackKind::Audio) {
            meta["vca"] = json!(vca);
        }
        if t.kind == TrackKind::Audio && !t.automation.is_empty() {
            meta["automation"] = match span {
                Some(s) => json!(t.automation.cut(s)),
                None => json!(t.automation),
            };
        }
        if t.pan != 0.0 {
            meta["pan"] = json!(t.pan);
        }
        if !t.pan_on {
            meta["pan_on"] = json!(false);
        }
        if !t.render_cache {
            meta["render_cache"] = json!(false);
        }
        if !t.sync_lock {
            meta["sync_lock"] = json!(false);
        }
        if !t.auto_select {
            meta["auto_select"] = json!(false);
        }
        if let Some(c) = &t.color {
            meta["color"] = json!(c);
        }
        if t.position_lock {
            meta["position_lock"] = json!(true);
        }
        if t.monitor {
            meta["monitor"] = json!(true);
        }
        if !t.adc {
            meta["adc"] = json!(false);
        }
        let mut sound = json!({ "Locked": t.locked, "SoloOn": t.solo });
        if t.kind == TrackKind::Audio {
            let written = audio_type(t.format);
            if written == UNSUPPORTED {
                meta["format"] = json!(t.format.name());
            }
            sound["Audio Type"] = json!(written);
        }
        let sound = json!({ VIDCUT: meta, EDITOR: sound });
        let named = |kind: &str, n: usize| t.name.clone().unwrap_or(format!("{kind} {n}"));
        if t.kind == TrackKind::Video {
            let picture = json!({ VIDCUT: meta, EDITOR: { "Locked": t.locked } });
            let name = named("Video", video_tracks.len() + 1);
            video_tracks.push(track(&name, "Video", video, t.video_enabled, picture));
        } else if let Some(id) = under {
            let row = track("", "Audio", audio, true, json!({}));
            layered.entry(id).or_default().push(row);
        } else {
            let name = named("Audio", audio_tracks.len() + 1);
            audio_tracks.push(track(&name, "Audio", audio, !t.muted, sound));
        }
    }
    for t in &mut audio_tracks {
        let id = t["metadata"][VIDCUT]["track"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if let Some(rows) = layered.remove(id.as_str()) {
            t["metadata"][VIDCUT]["layers"] = Value::Array(rows);
        }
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
    let marks = Marks {
        mark_in: p
            .marks
            .mark_in
            .filter(|i| (a..b).contains(i))
            .map(|i| i - a),
        mark_out: p
            .marks
            .mark_out
            .filter(|o| *o > a && *o <= b)
            .map(|o| o - a),
        audio: None,
    };
    let mut ours = json!({ "fps": p.fps(), "marks": marks });
    if let Some(grade) = p.timeline_grade() {
        ours["grade"] = json!(grade);
    }
    if let Some(buses) = (p.timeline())
        .filter(|_| p.compound_path.is_empty())
        .and_then(|t| t.buses.as_ref())
    {
        ours["buses"] = json!(buses);
    }
    if let Some(m) = (p.timeline())
        .filter(|_| p.compound_path.is_empty())
        .and_then(|t| t.monitor.as_deref())
    {
        ours["monitor"] = json!(m);
    }
    if !p.vcas().is_empty() {
        let vcas: Vec<crate::model::Vca> = match span {
            Some(s) => p
                .vcas()
                .iter()
                .map(|v| {
                    let mut v = v.clone();
                    v.automation = v.automation.cut(s);
                    v
                })
                .collect(),
            None => p.vcas().to_vec(),
        };
        ours["vcas"] = json!(vcas);
    }
    if p.automation_on() && p.compound_path.is_empty() {
        ours["automation"] = json!(true);
    }
    if let Some(r) = p.offline_ref()
        && let Some(m) = p.media(&r.media)
    {
        let target_url = match locations {
            Locations::Bundle(names) => names
                .get(&m.id)
                .cloned()
                .unwrap_or_else(|| m.path.to_string_lossy().into_owned()),
            Locations::Absolute => m.path.to_string_lossy().into_owned(),
        };
        let mut entry = json!({
            "media": r.media,
            "media_url": target_url,
        });
        if r.offset != 0 {
            entry["offset"] = json!(r.offset);
        }
        if r.offset_locked {
            entry["offset_locked"] = json!(true);
        }
        ours["offline_ref"] = entry;
    }
    if span.is_none() && p.compound_path.is_empty() {
        ours["project"] = json!(ProjectMeta {
            settings: p.settings.clone(),
            media: p.media.iter().map(|m| written(m, locations)).collect(),
            bins: p.bins.clone(),
            groups: p.groups.clone(),
            tape_marks: p.tape_marks.clone(),
            next_id: p.next_id.clone(),
            subtitles: p.subtitles.to_vec(),
            timelines: p.timelines.to_vec(),
            recent: p.recent.clone(),
            compounds: (p.compounds.iter())
                .map(|k| written_compound(p, k, locations))
                .collect(),
            color_groups: p.color_groups.clone(),
        });
    }
    let tracks = with(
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
    );
    Ok(with(
        json!({
            "OTIO_SCHEMA": "Timeline.1",
            "name": name,
            "global_start_time": rt(g as f64, rate),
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

fn otio_marker(k: &crate::model::Marker, at: f64, length: i64, rate: f64) -> Value {
    let mut vc = json!({ "marker": k.id, "color": k.color });
    if !k.keywords.is_empty() {
        vc["keywords"] = json!(k.keywords);
    }
    json!({
        "OTIO_SCHEMA": "Marker.2",
        "name": k.name,
        "comment": k.note,
        "color": otio_color(&k.color),
        "marked_range": range(at, length as f64, rate),
        "metadata": {
            VIDCUT: vc,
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
    let fps = item["metadata"][VIDCUT]["fps"]
        .as_str()
        .and_then(|s| s.parse::<Rational>().ok())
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
    let frames = inner.max(source_end);
    let markers: Vec<crate::model::Marker> =
        read_json(&item["metadata"][VIDCUT]["markers"]).unwrap_or_default();
    let start_tc = item["metadata"][VIDCUT]["start_tc"]
        .as_i64()
        .filter(|&n| n >= 0)
        .unwrap_or(0);
    let drop_frame =
        item["metadata"][VIDCUT]["drop_frame"].as_bool() == Some(true) && fps.has_drop_frame();
    let sequence_id = item["metadata"][EDITOR]["Sequence ID"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let compound_id = item["metadata"][VIDCUT]["compound"]
        .as_str()
        .map(str::to_string);
    let multicam_audio = read_json(&item["metadata"][VIDCUT]["multicam_audio"]).unwrap_or_default();
    let stack = clean_stack(item);
    let sequence_id = sequence_id.unwrap_or_else(|| stack_id(&stack));
    ImportedCompound {
        angle: angle_of(item),
        stack: stack.into(),
        fps,
        frames,
        markers,
        start_tc,
        sequence_id,
        compound_id,
        drop_frame,
        multicam_audio,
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
    if let Some(m) = stack
        .pointer_mut(&format!("/metadata/{VIDCUT}"))
        .and_then(Value::as_object_mut)
    {
        for key in [
            "markers",
            "start_tc",
            "drop_frame",
            "compound",
            "fps",
            "multicam_audio",
            "sound_channels",
        ] {
            m.remove(key);
        }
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
        export_with(
            &inner,
            &k.name,
            Some((0, frames)),
            Locations::Absolute,
            drawn,
            stacks,
        )?["tracks"]
            .clone()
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

#[allow(clippy::too_many_arguments)]
fn compound_item(
    p: &Project,
    c: &Clip,
    m: Option<&Media>,
    k: &Compound,
    label: &str,
    (source, frames): (i64, i64),
    effects: Vec<Value>,
    rate: f64,
    drawn: &dyn Fn(&Title) -> titles::Drawn,
    stacks: &mut HashMap<String, Value>,
) -> Result<Value> {
    let mut v = match stacks.get(&k.id) {
        Some(cached) => cached.clone(),
        None => {
            let made = stack_for(p, k, drawn, stacks)?;
            stacks.insert(k.id.clone(), made.clone());
            made
        }
    };
    v["name"] = json!(label);
    v["source_range"] = range(source as f64, frames as f64, rate);
    v["effects"] = Value::Array(effects);
    v["markers"] = Value::Array(
        c.markers
            .iter()
            .map(|k| otio_marker(k, k.at as f64, k.duration.max(1), rate))
            .collect(),
    );
    v["enabled"] = json!(c.enabled);
    v["metadata"][VIDCUT] = json!({
        "clip": c.id,
        "color": c.color,
        "compound": k.id,
        "fps": k.fps,
    });
    if let Some(x) = &c.picture {
        v["metadata"][VIDCUT]["picture"] = json!(x);
    }
    if let Some(g) = &c.color_group {
        v["metadata"][VIDCUT]["color_group"] = json!(g);
    }
    if let Some(x) = &c.versions {
        v["metadata"][VIDCUT]["versions"] = json!(x);
    }
    if let Some(x) = &c.takes {
        v["metadata"][VIDCUT]["takes"] = json!(x);
    }
    let remote = m.map(|m| &m.remote_versions);
    if let Some(r) = remote.filter(|r| !r.is_empty()) {
        v["metadata"][VIDCUT]["remote_versions"] = json!(r);
    }
    if let Some(n) = c.angle {
        v["metadata"][VIDCUT]["angle"] = json!(n);
    }
    if k.multicam && k.multicam_audio != crate::model::MulticamAudio::Source {
        v["metadata"][VIDCUT]["multicam_audio"] = json!(k.multicam_audio);
    }
    if !c.sound_channels.is_empty() {
        v["metadata"][VIDCUT]["sound_channels"] = json!(c.sound_channels);
    }
    if let Some(x) = c.linked_at {
        v["metadata"][VIDCUT]["linked_at"] = json!(x);
    }
    if !k.markers.is_empty() {
        v["metadata"][VIDCUT]["markers"] = json!(k.markers);
    }
    if k.start_tc != 0 {
        v["metadata"][VIDCUT]["start_tc"] = json!(k.start_tc);
    }
    if k.counts_drop_frame() {
        v["metadata"][VIDCUT]["drop_frame"] = json!(true);
    }
    Ok(v)
}

fn is_multicam(item: &Value) -> bool {
    schema(item).starts_with("Stack")
        && item["metadata"][EDITOR]["Sequence Type"] == MULTICAM
        && angle_of(item).is_none()
}

fn angle_of(item: &Value) -> Option<u32> {
    let n = item["metadata"][VIDCUT]["angle"].as_u64()?;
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

fn tie(it: &mut Value, k: &Compound, group: Option<i64>) {
    let editor = &mut it["metadata"][EDITOR];
    editor["Sequence ID"] = json!(&k.sequence_id);
    if let Some(g) = group {
        editor["Link Group ID"] = json!(g);
    }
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
pub struct ImportedCompound {
    pub angle: Option<u32>,
    pub stack: Kept,
    pub fps: Rational,
    pub frames: i64,
    pub markers: Vec<crate::model::Marker>,
    pub start_tc: i64,
    pub sequence_id: String,
    pub compound_id: Option<String>,
    pub drop_frame: bool,
    pub multicam_audio: crate::model::MulticamAudio,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct MediaRef {
    pub url: String,
    pub shown: String,
    pub paths: Vec<PathBuf>,
    pub file_name: String,
    pub sequence: Option<Rational>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counted {
    InItem,
    InFile,
    ByTimecode,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportedClip {
    pub key: usize,
    pub id: Option<String>,
    pub media_id: Option<String>,
    pub track: String,
    pub media: MediaRef,
    pub name: String,
    pub start: i64,
    pub duration: i64,
    pub source_in: i64,
    pub source_rest: f64,
    pub counted: Counted,
    pub video: bool,
    pub enabled: bool,
    pub audio: bool,
    pub stream: Option<u32>,
    pub channels: Vec<u32>,
    pub sound_channels: Vec<u32>,
    pub sources: Vec<(u32, u32)>,
    pub gain_db: f64,
    pub gain_keys: Vec<Keyframe>,
    pub muted: bool,
    pub pan: f64,
    pub pan_on: bool,
    pub pan_keys: Vec<Keyframe>,
    pub equalizer: Option<crate::model::Equalizer>,
    pub dialogue_leveler: Option<crate::model::DialogueLeveler>,
    pub compressor: Option<crate::model::ClipCompressor>,
    pub noise_reduction: Option<crate::model::NoiseReduction>,
    pub reverb: Option<crate::model::Reverb>,
    pub audio_plugins: Vec<crate::model::AudioPlugin>,
    pub voice_isolation: Option<crate::model::VoiceIsolation>,
    pub fade_in: Option<crate::model::SoundFade>,
    pub fade_out: Option<crate::model::SoundFade>,
    pub elastic_wave: crate::model::ElasticWave,
    pub link: Option<i64>,
    pub linked_at: Option<i64>,
    pub color_group: Option<String>,
    pub versions: Option<crate::model::GradeVersions>,
    pub takes: Option<crate::model::Takes>,
    pub remote_versions: Vec<crate::model::GradeVersion>,
    pub effects: Vec<Value>,
    pub audio_effects: Vec<Value>,
    pub generator: Option<Value>,
    pub title: Option<Title>,
    pub title_from: Option<Value>,
    pub adjustment: bool,
    pub picture: Option<Picture>,
    pub compound: Option<ImportedCompound>,
    pub speed: Option<Speed>,
    pub retime: crate::model::ClipRetime,
    pub color: Option<String>,
    pub own_color: Option<Option<String>>,
    pub layer: usize,
    pub markers: Vec<ImportedMarker>,
}

impl ImportedClip {
    pub fn end(&self) -> i64 {
        self.start + self.duration
    }

    pub fn pace(&self) -> crate::render::Pace {
        self.speed
            .as_ref()
            .map_or_else(crate::render::Pace::default, |s| {
                crate::render::Pace::mapped(s.sections.clone(), s.skip)
            })
    }

    pub fn key_origin(&self) -> i64 {
        self.speed.as_ref().map_or(self.source_in, |s| s.skip)
    }

    pub fn walk(&mut self, k: i64) {
        self.source_in += self.pace().offset(k);
        if let Some(s) = self.speed.as_mut() {
            s.skip += k;
        }
    }

    pub fn is_block(&self) -> bool {
        self.generator.is_some()
            || self.title.is_some()
            || self.compound.is_some()
            || self.adjustment
    }

    pub fn has_picture(&self) -> bool {
        self.video
            && (self.adjustment
                || self
                    .generator
                    .as_ref()
                    .is_none_or(|r| generators::read(r, 0).is_some()))
    }

    pub fn has_no_media(&self) -> bool {
        self.generator
            .as_ref()
            .is_some_and(|r| schema(r).starts_with("MissingReference"))
    }

    fn read_sound(&mut self, item: &Value, mut effects: Vec<Value>) {
        let meta = &item["metadata"][VIDCUT];
        self.audio = true;
        self.gain_db = (meta["gain_db"].as_f64())
            .or_else(|| effects::gain(item))
            .unwrap_or(0.0);
        self.gain_keys = our_keys(meta, "gain_keys").unwrap_or_else(|| effects::gain_keys(item));
        self.pan = (meta["pan"].as_f64())
            .or_else(|| effects::pan(item))
            .unwrap_or(0.0);
        self.pan_on = (meta["pan_on"].as_bool())
            .or_else(|| effects::pan_on(item))
            .unwrap_or(true);
        self.pan_keys = our_pan_keys(meta).unwrap_or_else(|| effects::pan_keys(item));
        self.equalizer = read_json(&meta["equalizer"])
            .filter(|e| crate::equalizer::problem(e).is_none())
            .or_else(|| effects::equalizer(item));
        self.dialogue_leveler = read_json(&meta["dialogue_leveler"]);
        self.compressor = read_json(&meta["compressor"]);
        self.noise_reduction = read_json(&meta["noise_reduction"]);
        self.reverb = read_json(&meta["reverb"]);
        self.audio_plugins = read_json::<Vec<crate::model::AudioPlugin>>(&meta["audio_plugins"])
            .unwrap_or_default()
            .into_iter()
            .filter(|p| crate::plugins::problem(p).is_none())
            .take(crate::ops::plugins::CLIP_PLUGINS_MOST)
            .collect();
        self.voice_isolation = read_json(&meta["voice_isolation"]);
        self.fade_in = effects::sound_fade(item, true);
        self.fade_out = effects::sound_fade(item, false);
        let keyed = (self.speed.as_ref()).is_some_and(|s| s.sections.len() > 1);
        self.elastic_wave = read_json(&meta["elastic_wave"]).unwrap_or(match keyed {
            true => crate::model::ElasticWave::Voice,
            false => crate::model::ElasticWave::Off,
        });
        effects::drop_gain_keys(&mut effects);
        effects::drop_fades(&mut effects);
        effects::drop_pan(&mut effects);
        effects::drop_equalizer(&mut effects, self.equalizer.is_some());
        self.audio_effects = effects;
    }

    fn block(
        key: usize,
        track: &str,
        item: &Value,
        (start, len): (i64, i64),
        fps: Rational,
    ) -> Self {
        Self {
            layer: 0,
            key,
            id: our_str(item, "clip"),
            media_id: None,
            track: track.to_string(),
            media: MediaRef::default(),
            name: item["name"].as_str().unwrap_or("").to_string(),
            start,
            duration: len,
            source_in: time(&item["source_range"]["start_time"])
                .map_or(0, |(v, r)| frames(v, r, fps)),
            source_rest: 0.0,
            counted: Counted::InItem,
            video: true,
            enabled: item["enabled"].as_bool().unwrap_or(true),
            audio: false,
            stream: None,
            channels: Vec::new(),
            sound_channels: read_json(&item["metadata"][VIDCUT]["sound_channels"])
                .unwrap_or_default(),
            sources: Vec::new(),
            gain_db: 0.0,
            gain_keys: Vec::new(),
            muted: false,
            pan: 0.0,
            pan_on: true,
            pan_keys: Vec::new(),
            equalizer: None,
            dialogue_leveler: None,
            compressor: None,
            noise_reduction: None,
            reverb: None,
            audio_plugins: Vec::new(),
            voice_isolation: None,
            fade_in: None,
            fade_out: None,
            elastic_wave: crate::model::ElasticWave::Off,
            link: link_group(item),
            linked_at: item["metadata"][VIDCUT]["linked_at"].as_i64(),
            color_group: our_str(item, "color_group"),
            versions: our_versions(item),
            takes: read_json(&item["metadata"][VIDCUT]["takes"]),
            remote_versions: our_remote_versions(item),
            effects: Vec::new(),
            audio_effects: Vec::new(),
            generator: None,
            title: None,
            title_from: None,
            adjustment: false,
            picture: None,
            compound: None,
            speed: None,
            retime: crate::model::ClipRetime::Project,
            color: clip_color(item),
            own_color: kept_color(item),
            markers: Vec::new(),
        }
    }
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

#[derive(Debug, Clone, PartialEq)]
pub struct ImportedTrack {
    pub id: String,
    pub locked: bool,
    pub muted: bool,
    pub solo: bool,
    pub solo_safe: bool,
    pub volume_db: f64,
    pub voice_isolation: Option<crate::model::VoiceIsolation>,
    pub dialogue_leveler: Option<crate::model::DialogueLeveler>,
    pub duck: Option<crate::model::Duck>,
    pub inserts: Vec<crate::model::Insert>,
    pub effects_in: bool,
    pub effects_order: crate::model::EffectsOrder,
    pub trim_db: f64,
    pub polarity: bool,
    pub dynamics: Option<crate::model::TrackDynamics>,
    pub equalizer: Option<crate::model::TrackEqualizer>,
    pub pan: f64,
    pub pan_on: bool,
    pub video_enabled: bool,
    pub render_cache: bool,
    pub sync_lock: bool,
    pub auto_select: bool,
    pub color: Option<String>,
    pub position_lock: bool,
    pub format: crate::model::TrackFormat,
    pub outputs: Vec<String>,
    pub sends: Vec<crate::model::BusSend>,
    pub vca: Option<String>,
    pub automation: crate::automation::Automation,
    pub automation_armed: bool,
    pub name: Option<String>,
    pub monitor: bool,
    pub adc: bool,
}

impl ImportedTrack {
    fn of(otio: &Value, id: &str, audio: bool) -> Self {
        let meta = &otio["metadata"][VIDCUT];
        let editor = &otio["metadata"][EDITOR];
        let enabled = otio["enabled"].as_bool().unwrap_or(true);
        Self {
            id: id.to_string(),
            locked: meta["locked"]
                .as_bool()
                .or(editor["Locked"].as_bool())
                .unwrap_or(false),
            muted: audio && meta["muted"].as_bool().unwrap_or(!enabled),
            solo: audio
                && meta["solo"]
                    .as_bool()
                    .or(editor["SoloOn"].as_bool())
                    .unwrap_or(false),
            solo_safe: audio && meta["solo_safe"].as_bool().unwrap_or(false),
            volume_db: meta["volume_db"].as_f64().filter(|_| audio).unwrap_or(0.0),
            voice_isolation: read_json(&meta["voice_isolation"]).filter(|_| audio),
            dialogue_leveler: read_json(&meta["dialogue_leveler"])
                .filter(|l| audio && crate::leveler::problem(l).is_none()),
            duck: read_json(&meta["duck"])
                .filter(|_| audio)
                .map(crate::model::Duck::clamped),
            inserts: read_json::<Vec<crate::model::Insert>>(&meta["inserts"])
                .filter(|_| audio)
                .map(|list| {
                    (list.into_iter())
                        .filter(|i| i.problem().is_none())
                        .take(crate::ops::inserts::INSERTS_MOST)
                        .collect()
                })
                .unwrap_or_default(),
            effects_in: !audio || meta["effects_in"].as_bool().unwrap_or(true),
            effects_order: read_json(&meta["effects_order"])
                .filter(|_| audio)
                .unwrap_or_default(),
            trim_db: meta["trim_db"]
                .as_f64()
                .filter(|v| audio && crate::validate::TRIM_DB.contains(v))
                .unwrap_or(0.0),
            polarity: audio && meta["polarity"] == json!(true),
            dynamics: read_json(&meta["dynamics"])
                .filter(|d| audio && crate::dynamics::problem(d).is_none()),
            equalizer: read_json(&meta["equalizer"])
                .map(crate::model::TrackEqualizer::clamped)
                .filter(|e| audio && crate::equalizer::track::problem(e).is_none()),
            pan: meta["pan"]
                .as_f64()
                .filter(|_| audio)
                .and_then(|v| crate::keyframes::clamped_pan(v).ok())
                .unwrap_or(0.0),
            pan_on: !audio || meta["pan_on"].as_bool().unwrap_or(true),
            video_enabled: meta["video_enabled"].as_bool().unwrap_or(audio || enabled),
            render_cache: meta["render_cache"].as_bool().unwrap_or(true),
            sync_lock: meta["sync_lock"].as_bool().unwrap_or(true),
            auto_select: meta["auto_select"].as_bool().unwrap_or(true),
            color: meta["color"]
                .as_str()
                .filter(|c| crate::ops::track_colors().iter().any(|(x, _)| x == c))
                .map(String::from),
            position_lock: meta["position_lock"].as_bool().unwrap_or(false),
            format: meta["format"]
                .as_str()
                .and_then(crate::model::TrackFormat::parse)
                .or_else(|| editor["Audio Type"].as_str().and_then(audio_type_read))
                .filter(|_| audio)
                .unwrap_or_default(),
            outputs: read_json(&meta["outputs"])
                .filter(|_| audio)
                .unwrap_or_else(|| vec![crate::model::FIRST_BUS.to_string()]),
            sends: read_json(&meta["sends"])
                .filter(|_| audio)
                .unwrap_or_default(),
            vca: meta["vca"].as_str().filter(|_| audio).map(String::from),
            automation: read_json(&meta["automation"])
                .filter(|a: &crate::automation::Automation| audio && a.problem().is_none())
                .unwrap_or_default(),
            automation_armed: audio && meta["automation_armed"] == json!(true),
            name: match meta.get("name") {
                Some(name) => name.as_str().map(String::from),
                None => otio["name"]
                    .as_str()
                    .filter(|n| !default_track_name(n))
                    .map(String::from),
            },
            monitor: audio && meta["monitor"] == json!(true),
            adc: !audio || meta["adc"].as_bool().unwrap_or(true),
        }
    }
}

fn default_track_name(name: &str) -> bool {
    let name = name.trim();
    let numbered = |prefix: &str| {
        name.strip_prefix(prefix)
            .is_some_and(|n| !n.is_empty() && n.trim_start().bytes().all(|b| b.is_ascii_digit()))
    };
    name.is_empty() || ["Video", "Audio", "V", "A"].into_iter().any(numbered)
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ImportedMarker {
    pub at: i64,
    pub duration: i64,
    pub name: String,
    pub note: String,
    pub color: String,
    pub keywords: Vec<String>,
    pub id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectMeta {
    pub settings: crate::model::Settings,
    pub media: Vec<Media>,
    pub bins: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<crate::model::SyncGroup>,
    pub tape_marks: crate::model::TapeMarks,
    pub next_id: crate::model::NextIds,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtitles: Vec<crate::model::SubtitleTrack>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timelines: Vec<crate::model::Timeline>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compounds: Vec<Compound>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub color_groups: Vec<crate::model::ColorGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedOfflineRef {
    pub paths: Vec<PathBuf>,
    pub file_name: String,
    pub offset: i64,
    pub offset_locked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    pub name: String,
    pub fps: Rational,
    pub start_tc: i64,
    pub clips: Vec<ImportedClip>,
    pub transitions: Vec<ImportedTransition>,
    pub tracks: Vec<ImportedTrack>,
    pub markers: Vec<ImportedMarker>,
    pub marks: Marks,
    pub grade: Option<Grade>,
    pub buses: Option<Vec<Bus>>,
    pub monitor: Option<String>,
    pub vcas: Vec<crate::model::Vca>,
    pub automation: bool,
    pub offline_ref: Option<ImportedOfflineRef>,
    pub has_audio_tracks: bool,
    pub project: Option<ProjectMeta>,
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

fn check_near(clips: &[ImportedClip], markers: &[ImportedMarker], start_tc: i64) -> Result<()> {
    let far = |what: String| {
        Error::invalid(format!(
            "{what} is past the limit of {MOST_FRAMES} frames in this OTIO file"
        ))
    };
    near(start_tc).map_err(|_| far("the start timecode".into()))?;
    for k in markers {
        (near(k.at).and(near(k.at + k.duration)))
            .map_err(|_| far(format!("marker {:?}", k.name)))?;
    }
    for c in clips {
        for at in [c.start, c.source_in] {
            (near(at).and(near(at + c.duration)))
                .map_err(|_| far(format!("the time of clip {:?} on {}", c.name, c.track)))?;
        }
    }
    Ok(())
}

fn between(from: (f64, f64), to: (f64, f64), fps: Rational) -> i64 {
    exact_between(from, to, fps).round() as i64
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
            (Some(start), Some(base)) => (media, exact_between(base, start, fps), Counted::InFile),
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
        let offset = |k: &str| time(&b.item[k]).map_or(0, |(v, r)| frames(v, r, fps));
        let mut otio = b.item.clone();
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
            before: offset("in_offset"),
            after: offset("out_offset"),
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

fn kept_color(item: &Value) -> Option<Option<String>> {
    item["metadata"][VIDCUT]["clip"]
        .is_string()
        .then(|| our_str(item, "color"))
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

fn our_versions(item: &Value) -> Option<crate::model::GradeVersions> {
    let mut v: crate::model::GradeVersions = read_json(item["metadata"][VIDCUT].get("versions")?)?;
    for x in &mut v.local {
        x.grade.iter_mut().for_each(Grade::unshared);
    }
    let held = our_remote_versions(item).len();
    let fits = !v.remote || (1..=held).contains(&v.current);
    let fine = crate::ops::grade_versions::local_problem(&v).is_none();
    (fits && fine).then_some(v)
}

fn our_remote_versions(item: &Value) -> Vec<crate::model::GradeVersion> {
    let Some(v) = item["metadata"][VIDCUT].get("remote_versions") else {
        return Vec::new();
    };
    let mut v: Vec<crate::model::GradeVersion> = read_json(v).unwrap_or_default();
    for x in &mut v {
        x.grade.iter_mut().for_each(Grade::unshared);
    }
    match crate::ops::grade_versions::store_problem(&v) {
        None => v,
        Some(_) => Vec::new(),
    }
}

fn our_picture(item: &Value) -> Option<Picture> {
    let mut p: Picture = read_json(item["metadata"][VIDCUT].get("picture")?)?;
    p.grade.iter_mut().for_each(Grade::unshared);
    crate::ops::picture::checked(&p)
        .ok()
        .flatten()
        .map(crate::shared::Shared::into_inner)
}

fn marker(k: &Value, at: i64, fps: Rational) -> ImportedMarker {
    let color = match k["metadata"][VIDCUT]["color"].as_str() {
        Some(c) if crate::ops::MARKER_COLORS.contains(&c) => c.to_string(),
        _ => our_color(k["color"].as_str().unwrap_or("")).to_string(),
    };
    let note = k["comment"]
        .as_str()
        .filter(|c| !c.is_empty())
        .or(k["metadata"][EDITOR]["Note"].as_str())
        .unwrap_or("");
    let duration = time(&k["marked_range"]["duration"]).map_or(1, |(v, r)| frames(v, r, fps));
    let keywords: Vec<String> = read_json(&k["metadata"][VIDCUT]["keywords"]).unwrap_or_default();
    ImportedMarker {
        at,
        duration: duration.max(1),
        name: k["name"].as_str().unwrap_or("").to_string(),
        note: note.to_string(),
        color,
        keywords,
        id: our_str(k, "marker"),
    }
}

fn clip_markers(item: &Value, base_source: i64, fps: Rational) -> Vec<ImportedMarker> {
    let source = time(&item["source_range"]["start_time"]);
    let mut out = Vec::new();
    for k in item["markers"].as_array().into_iter().flatten() {
        let Some(t) = time(&k["marked_range"]["start_time"]) else {
            continue;
        };
        let at = match source {
            Some(s) => base_source + between(s, t, fps),
            None => frames(t.0, t.1, fps),
        };
        if at >= 0 {
            out.push(marker(k, at, fps));
        }
    }
    out
}

pub fn import(doc: &Value, base: Option<&Path>) -> Result<Imported> {
    let tl = find_timeline(doc).ok_or_else(|| Error::usage("no Timeline in this OTIO file"))?;
    let tracks: Vec<&Value> = tl["tracks"]["children"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    let of_kind = |kind: &str| -> Vec<&Value> {
        tracks
            .iter()
            .copied()
            .filter(|t| t["kind"] == kind)
            .collect()
    };
    let (video_tracks, audio_tracks) = (of_kind("Video"), of_kind("Audio"));
    let mut warnings = Vec::new();
    let mut read_titles: Vec<String> = Vec::new();
    let fps = file_rate(tl, &tracks)?;
    let start_tc = time(&tl["global_start_time"]).map_or(0, |(v, r)| frames(v, r, fps));
    let mut markers = Vec::new();
    let mut notes = SpeedNotes::default();

    let mut clips: Vec<ImportedClip> = Vec::new();
    let mut found = Vec::new();
    let mut settings: Vec<ImportedTrack> = Vec::new();
    for (k, v) in video_tracks.iter().enumerate() {
        let id = format!("V{}", k + 1);
        settings.push(ImportedTrack::of(v, &id, false));
        let (items, between) = walk(v, fps, &mut warnings);
        let mut keys = vec![None; items.len()];
        for (i, (start, len, item)) in items.into_iter().enumerate() {
            let plain = plain_reference(item);
            let stack = is_compound_stack(item);
            if !(is_clip(item) || stack || plain.is_some()) || len <= 0 {
                continue;
            }
            let (mut effects, speed) = effects::read(item);
            let reference = media_reference_of(item);
            let adjustment = generators::is_adjustment(item, reference);
            let block = stack
                || adjustment
                || plain.is_some()
                || schema(reference).starts_with("GeneratorReference");
            let mut speed = speed_of(speed, item, fps, !block || stack, &mut notes);
            if stack {
                our_skip(&mut speed, item);
            }
            if block {
                keys[i] = Some(clips.len());
                let mut c = ImportedClip::block(clips.len(), &id, item, (start, len), fps);
                c.markers = clip_markers(item, c.source_in, fps);
                c.effects = effects;
                c.speed = speed;
                if stack {
                    c.compound = Some(compound_of(item, fps));
                    if let Some(name) = multicam_name(item) {
                        c.name = name;
                    }
                    c.picture = our_picture(item);
                } else if adjustment {
                    c.adjustment = true;
                    c.picture = our_picture(item);
                    if c.name == crate::model::Clip::ADJUSTMENT_CLIP {
                        c.name.clear();
                    }
                } else if plain.is_some() {
                    c.generator = plain;
                } else if let Some(t) =
                    titles::read(item, reference, titles::UNKNOWN_HEIGHT, c.source_in)
                {
                    c.picture = our_picture(item);
                    if c.name == reference["name"].as_str().unwrap_or_default()
                        || c.name == t.label()
                    {
                        c.name.clear();
                    }
                    if item["metadata"][VIDCUT].get("title").is_none() {
                        read_titles.push(item["name"].as_str().unwrap_or("title").to_string());
                        c.title_from = Some(reference.clone());
                    }
                    c.title = Some(t);
                } else {
                    if generators::read(reference, 0).is_some() {
                        c.picture = our_picture(item);
                        if c.name == reference["name"].as_str().unwrap_or_default() {
                            c.name.clear();
                        }
                    }
                    c.generator = Some(reference.clone());
                }
                clips.push(c);
                continue;
            }
            match clip_source(item, fps, base) {
                Ok((media, at, counted)) => {
                    let meta = &item["metadata"][VIDCUT];
                    let (first, skip) = first_shown(at.round() as i64, len, speed.as_ref());
                    if let Some(s) = speed.as_mut() {
                        s.skip = meta["skip"].as_i64().unwrap_or(skip);
                    }
                    let (source_in, source_rest, counted) =
                        source_start(meta, (at, counted), first, speed.as_ref());
                    let retime = picture::take_retime(&mut effects);
                    let cm = clip_markers(item, at.round() as i64, fps);
                    keys[i] = Some(clips.len());
                    let c = ImportedClip {
                        media_id: our_str(item, "media"),
                        media,
                        source_in,
                        source_rest,
                        counted,
                        effects,
                        picture: our_picture(item),
                        speed,
                        retime,
                        markers: cm,
                        ..ImportedClip::block(clips.len(), &id, item, (start, len), fps)
                    };
                    clips.push(c);
                }
                Err(e) => warnings.push(format!("{}; left as a gap", e.message)),
            }
        }
        transitions_of(between, &keys, false, fps, &mut found);
    }
    for (n, a) in audio_tracks.iter().enumerate() {
        let id = format!("A{}", n + 1);
        settings.push(ImportedTrack::of(a, &id, true));
        let rows: Vec<&Value> = match a["metadata"][VIDCUT]["layers"].as_array() {
            Some(rows) if !rows.is_empty() => rows.iter().collect(),
            _ => vec![a],
        };
        for (layer, a) in rows.into_iter().enumerate() {
            let first = clips.len();
            let (items, between) = walk(a, fps, &mut warnings);
            let mut keys = vec![None; items.len()];
            for (i, (start, len, item)) in items.into_iter().enumerate() {
                let plain = plain_reference(item);
                let stack = is_compound_stack(item);
                if !(is_clip(item) || stack || plain.is_some()) || len <= 0 {
                    continue;
                }
                let (effects, speed) = effects::read(item);
                let block = stack || plain.is_some();
                let mut speed = speed_of(speed, item, fps, !block || stack, &mut notes);
                if stack {
                    our_skip(&mut speed, item);
                }
                if block {
                    keys[i] = Some(clips.len());
                    let mut c = ImportedClip::block(clips.len(), &id, item, (start, len), fps);
                    c.markers = clip_markers(item, c.source_in, fps);
                    c.video = false;
                    c.speed = speed;
                    if stack {
                        c.compound = Some(compound_of(item, fps));
                        if let Some(name) = multicam_name(item) {
                            c.name = name;
                        }
                        let meta = &item["metadata"][VIDCUT];
                        c.muted = meta["muted"] == true;
                        if c.muted {
                            c.enabled = meta["enabled"] != false;
                        }
                        let own = meta["source_in"].as_i64();
                        c.source_in = own.unwrap_or(c.source_in);
                        c.read_sound(item, effects);
                    } else {
                        c.effects = effects;
                        c.generator = plain;
                    }
                    clips.push(c);
                    continue;
                }
                let (media, marker_base, (source_in, source_rest, counted)) =
                    match clip_source(item, fps, base) {
                        Ok((media, at, counted)) => {
                            let meta = &item["metadata"][VIDCUT];
                            let (first, skip) = first_shown(at.round() as i64, len, speed.as_ref());
                            if let Some(s) = speed.as_mut() {
                                s.skip = meta["skip"].as_i64().unwrap_or(skip);
                            }
                            (
                                media,
                                at.round() as i64,
                                source_start(meta, (at, counted), first, speed.as_ref()),
                            )
                        }
                        Err(e) => {
                            warnings.push(format!("{}; left as a gap", e.message));
                            continue;
                        }
                    };
                let cm = clip_markers(item, marker_base, fps);
                let meta = &item["metadata"][VIDCUT];
                let mut c = ImportedClip {
                    media_id: our_str(item, "media"),
                    media,
                    source_in,
                    source_rest,
                    counted,
                    video: false,
                    enabled: true,
                    stream: meta["stream"].as_u64().map(|s| s as u32),
                    channels: meta["channels"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.as_u64().map(|v| v as u32))
                        .collect(),
                    sources: editor_sources(item),
                    markers: cm,
                    muted: item["enabled"].as_bool() == Some(false),
                    speed,
                    ..ImportedClip::block(clips.len(), &id, item, (start, len), fps)
                };
                c.read_sound(item, effects);
                keys[i] = Some(clips.len());
                clips.push(c);
            }
            for c in &mut clips[first..] {
                c.layer = layer;
            }
            transitions_of(between, &keys, true, fps, &mut found);
        }
    }
    clips.sort_by(|x, y| (&x.track, x.layer, x.start).cmp(&(&y.track, y.layer, y.start)));
    let mut gone = 0;
    let mut kept: Vec<ImportedClip> = Vec::new();
    for c in clips {
        if kept
            .last()
            .is_some_and(|k| (&k.track, k.layer) == (&c.track, c.layer) && k.end() > c.start)
        {
            gone += 1;
            continue;
        }
        kept.push(c);
    }
    let mut clips = kept;
    clips.sort_by_key(|c| c.start);
    if gone > 0 {
        warnings.push(format!(
            "{gone} clip(s) that overlapped others on their track were left out"
        ));
    }
    if clips.iter().all(|c| c.link.is_none()) {
        let mut next = 0;
        for i in 0..clips.len() {
            if !clips[i].audio || clips[i].is_block() {
                continue;
            }
            let Some(j) = clips.iter().position(|v| {
                v.video
                    && !v.is_block()
                    && v.media.url == clips[i].media.url
                    && (v.start, v.duration) == (clips[i].start, clips[i].duration)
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
    let mut kept: Vec<String> = Vec::new();
    for c in &clips {
        let placed = c.has_picture() && picture::taken(&c.effects, c.picture.is_some());
        let shown = c
            .effects
            .iter()
            .filter(|e| !(placed && picture::is_placing(e)));
        for e in shown.chain(&c.audio_effects) {
            let name = effects::name(e);
            if !kept.contains(&name) {
                kept.push(name);
            }
        }
    }
    note_kept(&mut warnings, &kept);
    let (mut made, mut no_media): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
    for c in clips
        .iter()
        .filter(|c| c.generator.is_some() && !c.has_picture())
    {
        let list = if c.has_no_media() {
            &mut no_media
        } else {
            &mut made
        };
        if !list.contains(&c.name.as_str()) {
            list.push(&c.name);
        }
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
    if !notes.unplayed.is_empty() {
        warnings.push(format!(
            "time effects kept on their clips but played at normal speed: {}",
            notes.unplayed.join(", ")
        ));
    }
    let mut nested: Vec<&str> = Vec::new();
    for c in clips.iter().filter(|c| c.compound.is_some()) {
        if !nested.contains(&c.name.as_str()) {
            nested.push(&c.name);
        }
    }
    if !nested.is_empty() {
        warnings.push(format!("{COMPOUNDS_KEPT}: {}", nested.join(", ")));
    }
    let have: std::collections::HashSet<usize> = clips.iter().map(|c| c.key).collect();
    found.retain(|t| {
        [t.from, t.to]
            .into_iter()
            .flatten()
            .any(|k| have.contains(&k))
    });
    let mut names: Vec<String> = Vec::new();
    for t in found
        .iter()
        .filter(|t| !transitions::plays_in(&t.otio, t.sound))
    {
        let name = transitions::otio_name(&t.otio);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    if !names.is_empty() {
        warnings.push(format!(
            "transitions kept on their edit points but played as cuts: {}",
            names.join(", ")
        ));
    }

    for list in
        std::iter::once(&tl["tracks"]["markers"]).chain(tracks.iter().map(|t| &t["markers"]))
    {
        for k in list.as_array().into_iter().flatten() {
            if let Some((v, r)) = time(&k["marked_range"]["start_time"]) {
                markers.push(marker(k, frames(v, r, fps), fps));
            }
        }
    }
    markers.retain(|k| k.at >= 0);
    markers.sort();
    markers.dedup();
    let marks: Marks = read_json(&tl["metadata"][VIDCUT]["marks"]).unwrap_or_default();
    let grade = tl["metadata"][VIDCUT]
        .get("grade")
        .and_then(read_json::<Grade>)
        .filter(|g| crate::ops::grade::checked(g).is_ok());
    let mut buses = tl["metadata"][VIDCUT]
        .get("buses")
        .and_then(read_json::<Vec<Bus>>)
        .filter(|b| crate::ops::buses::problem(b).is_none());
    let monitor = (tl["metadata"][VIDCUT]["monitor"].as_str())
        .filter(|m| {
            let is_track = settings
                .iter()
                .any(|t| t.id == *m && t.id.starts_with('A') && t.monitor);
            is_track
                || match &buses {
                    Some(all) => {
                        crate::ops::buses::monitor_problem(all, &Tracks::default(), Some(m))
                            .is_none()
                    }
                    None => crate::ops::buses::monitor_problem(
                        &[Bus::first()],
                        &Tracks::default(),
                        Some(m),
                    )
                    .is_none(),
                }
        })
        .map(str::to_string);
    let vcas: Vec<crate::model::Vca> = tl["metadata"][VIDCUT]
        .get("vcas")
        .and_then(read_json)
        .filter(|v: &Vec<crate::model::Vca>| crate::ops::vcas::problem(v, &[]).is_none())
        .unwrap_or_default();
    for b in buses.iter_mut().flatten() {
        if (b.vca.as_deref()).is_some_and(|id| crate::model::Vca::position(&vcas, id).is_none()) {
            b.vca = None;
        }
    }
    let project = tl["metadata"][VIDCUT]
        .get("project")
        .and_then(|v| match ProjectMeta::deserialize(v) {
            Ok(meta) => Some(meta),
            Err(e) => {
                warnings.push(format!(
                    "the vidcut project in the file couldn't be read ({e}): only its timeline was"
                ));
                None
            }
        })
        .map(|mut meta| {
            if let Some(base) = base {
                for m in &mut meta.media {
                    if m.path.is_relative() {
                        m.path = base.join(native(&m.path.to_string_lossy()));
                    }
                }
            }
            meta
        });
    let offline_ref = tl["metadata"][VIDCUT].get("offline_ref").and_then(|v| {
        let url = v["media_url"].as_str()?;
        let found = locate(url, base, fps)?;
        Some(ImportedOfflineRef {
            paths: found.paths,
            file_name: found.file_name,
            offset: v["offset"].as_i64().unwrap_or(0),
            offset_locked: v["offset_locked"].as_bool().unwrap_or(false),
        })
    });
    check_near(&clips, &markers, start_tc)?;
    Ok(Imported {
        name: tl["name"].as_str().unwrap_or("").to_string(),
        fps,
        start_tc,
        clips,
        transitions: found,
        tracks: settings,
        markers,
        marks,
        grade,
        buses,
        monitor,
        vcas,
        automation: tl["metadata"][VIDCUT]["automation"] == json!(true),
        offline_ref,
        has_audio_tracks: !audio_tracks.is_empty(),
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
