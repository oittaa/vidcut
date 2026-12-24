use std::collections::HashMap;

use serde_json::{Value, json};

use crate::otio_json::{EDITOR, VIDCUT, gap, rt, schema};
use vidcut_project::cue_text;
use vidcut_project::model::{
    AudioTransition, Clip, ClipId, Course, EdgeWipe, FadeGain, Handle, Keyframe, MAX_ANGLE,
    MAX_BORDER, Motion, MotionEase, PictureTransition, Project, PushPreset, SlidePreset,
    SmoothMode, SmoothProcess, TrackView, Transition, TransitionKind, hex,
};
use vidcut_project::transitions::{curve_of, eased, place};

const WHITE: [u8; 3] = [255, 255, 255];

const DIP: &str = "Dip To Color Dissolve";
const PUSH: &str = "Push";
const SLIDE: &str = "Slide";
const CURVE: &str = "transitionCustomCurvesKeyframes";
const SMOOTH_CUT: &str = "Smooth Cut";
const MORPH: &str = "Morph Dissolve";
const MODE: &str = "smooth cut mode";
const AI: &str = "smooth cut ai";
const AI_SLOW: &str = "ai_slow";
const EDGE_WIPE: &str = "Edge Wipe";

pub(super) fn otio_name(o: &Value) -> String {
    [
        &o["name"],
        &o["metadata"][EDITOR]["Effects"]["Name"],
        &o["transition_type"],
    ]
    .into_iter()
    .filter_map(Value::as_str)
    .find(|n| !n.is_empty())
    .unwrap_or("transition")
    .to_string()
}

pub(super) fn kind_in(o: &Value, sound: bool) -> TransitionKind {
    if sound {
        audio_kind_in(o).map_or(TransitionKind::Other, TransitionKind::Audio)
    } else {
        picture_kind_in(o).map_or(TransitionKind::Other, TransitionKind::Picture)
    }
}

fn picture_kind_in(o: &Value) -> Option<PictureTransition> {
    if let Some(wipe) = wipe_in(o) {
        return Some(PictureTransition::Wipe { wipe });
    }
    if let Some(color) = dip_in(o) {
        return Some(PictureTransition::DipToColor { color });
    }
    if let Some(kind) = moving_in(o).or_else(|| smooth_in(o)) {
        return Some(kind);
    }
    dissolves_in(o).then_some(PictureTransition::Dissolve)
}

fn custom(name: &str, kind: i64, parameters: Vec<Value>) -> Value {
    custom_effect(name, name, kind, parameters)
}

fn custom_effect(name: &str, effect: &str, kind: i64, parameters: Vec<Value>) -> Value {
    json!({
        "OTIO_SCHEMA": "Transition.1",
        "name": name,
        "transition_type": "Custom_Transition",
        "metadata": { EDITOR: {
            "Effects": {
                "Display Type": 1,
                "Effect Name": effect,
                "Enabled": true,
                "Name": name,
                "Parameters": parameters,
                "Type": kind,
            },
            "Transition Type": name,
        }}
    })
}

fn values<'a>(o: &'a Value, name: &str, kind: i64) -> Option<&'a [Value]> {
    let editor = &o["metadata"][EDITOR];
    if !editor["Transition Type"]
        .as_str()?
        .eq_ignore_ascii_case(name)
    {
        return None;
    }
    let effects = &editor["Effects"];
    Some(match effects["Type"].as_i64() {
        Some(k) if k == kind => effects["Parameters"].as_array().map_or(&[], Vec::as_slice),
        _ => &[],
    })
}

fn value<'a>(values: &'a [Value], id: &str) -> Option<&'a Value> {
    values
        .iter()
        .find(|p| p["Parameter ID"] == id)
        .map(|p| &p["Parameter Value"])
}

fn index(values: &[Value], id: &str, default: usize) -> Option<usize> {
    match value(values, id) {
        None => Some(default),
        Some(v) => usize::try_from(v.as_u64()?).ok(),
    }
}

fn uint(id: &str, value: usize) -> Value {
    json!({
        "Default Parameter Value": 0,
        "Parameter ID": id,
        "Parameter Value": value,
        "Variant Type": "UInt",
    })
}

fn double(id: &str, value: f64, keys: &[Keyframe], max: f64) -> Value {
    json!({
        "Default Parameter Value": 0.0,
        "Key Frames": keys_otio(keys),
        "Parameter ID": id,
        "Parameter Value": value,
        "Variant Type": "Double",
        "maxValue": max,
        "minValue": 0.0,
    })
}

fn color(value: [u8; 3], default: [u8; 3]) -> Value {
    json!({
        "Default Parameter Value": hex(default),
        "Parameter ID": "color",
        "Parameter Value": hex(value),
        "Variant Type": "Color",
    })
}

fn dip_otio(c: [u8; 3]) -> Value {
    let parameters = match c {
        [0, 0, 0] => Vec::new(),
        _ => vec![color(c, [0, 0, 0])],
    };
    custom(DIP, 11, parameters)
}

fn dip_in(o: &Value) -> Option<[u8; 3]> {
    let values = values(o, DIP, 11)?;
    let color = value(values, "color").and_then(Value::as_str);
    Some(color.and_then(cue_text::rgb).unwrap_or([0, 0, 0]))
}

fn angle_keys_otio(keys: &[Keyframe]) -> Value {
    let mut frames = keys_otio(keys);
    for k in keys {
        let key = &mut frames[k.frame.to_string()];
        key["Value"] = json!(k.value.round() as i64);
        key["Variant Type"] = json!("Int");
    }
    frames
}

fn keys_otio(keys: &[Keyframe]) -> Value {
    let point =
        |side: &str, h: &Handle| json!({side: [h.frames, h.value], "Variant Type": "POINTF"});
    let frames: serde_json::Map<String, Value> = keys
        .iter()
        .map(|k| {
            let mut key = json!({"Value": k.value, "Variant Type": "Double"});
            if let Some(h) = &k.in_handle {
                key["InBez"] = point("InBez", h);
            }
            if let Some(h) = &k.out_handle {
                key["OutBez"] = point("OutBez", h);
            }
            (k.frame.to_string(), key)
        })
        .collect();
    Value::Object(frames)
}

fn curve_otio(keys: &[Keyframe], progress: f64) -> Value {
    json!({
        "Default Parameter Value": 0.0,
        "Key Frames": keys_otio(keys),
        "Parameter ID": CURVE,
        "Parameter Value": progress,
        "Variant Type": "Double",
        "maxValue": 1.0,
        "minValue": 0.0,
    })
}

fn keys_in(values: &[Value], id: &str) -> Vec<Keyframe> {
    let Some(frames) = values
        .iter()
        .find(|p| p["Parameter ID"] == id)
        .and_then(|p| p["Key Frames"].as_object())
    else {
        return Vec::new();
    };
    let handle = |key: &Value, side: &str| {
        let point = key[side][side].as_array()?;
        Some(Handle {
            frames: point.first()?.as_f64()?,
            value: point.get(1)?.as_f64()?,
        })
    };
    let mut keys: Vec<Keyframe> = frames
        .iter()
        .filter_map(|(at, key)| {
            Some(Keyframe {
                frame: at.trim().parse::<f64>().ok()?.round() as i64,
                value: key["Value"].as_f64()?,
                in_handle: handle(key, "InBez"),
                out_handle: handle(key, "OutBez"),
                step: None,
                repeat: None,
            })
        })
        .collect();
    keys.sort_by_key(|k| k.frame);
    keys
}

fn push_otio(preset: PushPreset, motion: &Motion, frames: i64) -> Value {
    let style = uint("push style", preset as usize);
    moving_otio((PUSH, 50), style, None, motion, frames)
}

fn slide_otio(preset: SlidePreset, out: bool, motion: &Motion, frames: i64) -> Value {
    let style = uint("slide style", preset as usize);
    let way = out.then(|| uint("transition direction", 1));
    moving_otio((SLIDE, 49), style, way, motion, frames)
}

fn moving_otio(
    (name, type_of): (&str, i64),
    style: Value,
    way: Option<Value>,
    motion: &Motion,
    frames: i64,
) -> Value {
    let mut parameters = Vec::new();
    if style["Parameter Value"].as_u64() != Some(0) {
        parameters.push(style);
    }
    parameters.extend(way);
    parameters.extend(band_otio(
        (motion.border, &[]),
        motion.feather,
        motion.color,
    ));
    if motion.motion_blur != 0.0 {
        parameters.push(double("motion blur", motion.motion_blur, &[], 1.0));
    }
    parameters.extend(course_otio(&motion.course, frames));
    custom(name, type_of, parameters)
}

fn band_otio((border, keys): (f64, &[Keyframe]), feather: bool, c: [u8; 3]) -> Vec<Value> {
    let mut parameters = Vec::new();
    if border != 0.0 || !keys.is_empty() {
        parameters.push(double("border", border, keys, MAX_BORDER));
    }
    if feather {
        parameters.push(json!({
            "Default Parameter Value": false,
            "Parameter ID": "feather",
            "Parameter Value": true,
            "Variant Type": "Bool",
        }));
    }
    if c != WHITE {
        parameters.push(color(c, WHITE));
    }
    parameters
}

fn band_in(values: &[Value]) -> (f64, bool, [u8; 3]) {
    let border = value(values, "border").and_then(Value::as_f64);
    let color = value(values, "color")
        .and_then(Value::as_str)
        .and_then(cue_text::rgb);
    (
        border.unwrap_or(0.0),
        value(values, "feather").and_then(Value::as_bool) == Some(true),
        color.unwrap_or(WHITE),
    )
}

fn course_otio(course: &Course, frames: i64) -> Vec<Value> {
    let mut parameters = Vec::new();
    if course.ease != MotionEase::None {
        parameters.push(uint("ease", course.ease as usize));
    }
    let keys = curve_of(course, frames);
    if !keys.is_empty() || course.progress != 0.0 {
        parameters.push(curve_otio(&keys, course.progress));
    }
    parameters
}

fn course_in(values: &[Value]) -> Option<Course> {
    let ease = *MotionEase::ALL.get(index(values, "ease", 0)?)?;
    Some(Course {
        ease,
        curve: match ease {
            MotionEase::Custom => keys_in(values, CURVE),
            _ => Vec::new(),
        },
        progress: value(values, CURVE).and_then(Value::as_f64).unwrap_or(0.0),
    })
}

fn smooth_otio(mode: SmoothMode, process: SmoothProcess, course: &Course, frames: i64) -> Value {
    let mut parameters = Vec::new();
    if mode != SmoothMode::Better {
        parameters.push(json!({
            "Default Parameter Value": SmoothMode::Better as usize,
            "Parameter ID": MODE,
            "Parameter Value": mode as usize,
            "Variant Type": "UInt",
        }));
    }
    if process == SmoothProcess::FrameBlend {
        parameters.push(json!({
            "Default Parameter Value": true,
            "Parameter ID": AI,
            "Parameter Value": false,
            "Variant Type": "Bool",
        }));
    }
    parameters.extend(course_otio(course, frames));
    let mut o = custom_effect(SMOOTH_CUT, MORPH, 39, parameters);
    if process == SmoothProcess::AiSlow {
        o["metadata"][VIDCUT]["process"] = json!(AI_SLOW);
    }
    o
}

fn smooth_in(o: &Value) -> Option<PictureTransition> {
    let values = values(o, SMOOTH_CUT, 39)?;
    let mode = *SmoothMode::ALL.get(index(values, MODE, SmoothMode::Better as usize)?)?;
    let ai = match value(values, AI) {
        None => true,
        Some(v) => v.as_bool()?,
    };
    let process = match ai {
        false => SmoothProcess::FrameBlend,
        true if o["metadata"][VIDCUT]["process"] == AI_SLOW => SmoothProcess::AiSlow,
        true => SmoothProcess::Ai,
    };
    Some(PictureTransition::SmoothCut {
        mode,
        process,
        course: course_in(values)?,
    })
}

fn moving_in(o: &Value) -> Option<PictureTransition> {
    let motion = |values: &[Value]| -> Option<Motion> {
        let (border, feather, color) = band_in(values);
        Some(Motion {
            border,
            feather,
            color,
            motion_blur: value(values, "motion blur")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            course: course_in(values)?,
        })
    };
    if let Some(values) = values(o, PUSH, 50) {
        return Some(PictureTransition::Push {
            preset: *PushPreset::ALL.get(index(values, "push style", 0)?)?,
            motion: motion(values)?,
        });
    }
    let values = values(o, SLIDE, 49)?;
    Some(PictureTransition::Slide {
        preset: *SlidePreset::ALL.get(index(values, "slide style", 0)?)?,
        out: match index(values, "transition direction", 0)? {
            0 => false,
            1 => true,
            _ => return None,
        },
        motion: motion(values)?,
    })
}

fn wipe_otio(wipe: &EdgeWipe, frames: i64) -> Value {
    let mut parameters = Vec::new();
    if wipe.angle != 0 || !wipe.angle_keys.is_empty() {
        parameters.push(json!({
            "Default Parameter Value": 0,
            "Key Frames": angle_keys_otio(&wipe.angle_keys),
            "Parameter ID": "angle",
            "Parameter Value": wipe.angle,
            "Variant Type": "Int",
            "maxValue": f64::from(MAX_ANGLE),
            "minValue": -f64::from(MAX_ANGLE),
        }));
    }
    parameters.extend(band_otio(
        (wipe.border, &wipe.border_keys),
        wipe.feather,
        wipe.color,
    ));
    parameters.extend(course_otio(&wipe.course, frames));
    custom(EDGE_WIPE, 13, parameters)
}

fn wipe_in(o: &Value) -> Option<EdgeWipe> {
    let editor = &o["metadata"][EDITOR];
    if editor["Transition Type"] != EDGE_WIPE {
        return None;
    }
    let values = editor["Effects"]["Parameters"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let angle = match value(values, "angle") {
        None => 0,
        Some(v) => i32::try_from(v.as_i64()?).ok()?,
    };
    let mut angle_keys = keys_in(values, "angle");
    for k in &mut angle_keys {
        k.value = k.value.trunc();
    }
    let turns = |v: f64| v.abs() > f64::from(MAX_ANGLE);
    if angle.abs() > MAX_ANGLE || angle_keys.iter().any(|k| turns(k.value)) {
        return None;
    }
    let (border, feather, color) = band_in(values);
    Some(EdgeWipe {
        angle,
        angle_keys,
        border,
        border_keys: keys_in(values, "border"),
        feather,
        color,
        course: course_in(values)?,
    })
}

fn dissolves_in(o: &Value) -> bool {
    let effect = &o["metadata"][EDITOR]["Effects"]["Effect Name"];
    o["transition_type"] == "SMPTE_Dissolve"
        && effect.as_str().is_none_or(|n| n == "Cross Dissolve")
}

fn fade_gain_code(g: FadeGain) -> usize {
    match g {
        FadeGain::ZeroDb => 0,
        FadeGain::Plus3Db => 1,
        FadeGain::Minus3Db => 2,
    }
}

fn fade_gain_from_code(code: u64) -> Option<FadeGain> {
    match code {
        0 => Some(FadeGain::ZeroDb),
        1 => Some(FadeGain::Plus3Db),
        2 => Some(FadeGain::Minus3Db),
        _ => None,
    }
}

fn cross_fade_otio(kind: AudioTransition) -> Value {
    let kind = kind.normalized();
    let base = kind.curve();
    let (name, transition_type, otio_type, kind_num) = match base {
        FadeGain::Plus3Db => (
            "Cross Fade +3 dB",
            "Custom_Transition",
            "Cross Fade +3DB",
            41,
        ),
        FadeGain::ZeroDb => ("Cross Fade 0 dB", "SMPTE_Dissolve", "Cross Fade 0DB", 40),
        FadeGain::Minus3Db => (
            "Cross Fade -3 dB",
            "Custom_Transition",
            "Cross Fade -3DB",
            26,
        ),
    };
    let in_c = kind.in_curve();
    let out_c = kind.out_curve();
    let mut parameters = Vec::new();
    if in_c != base || out_c != base {
        if in_c != FadeGain::ZeroDb {
            parameters.push(uint("fade in", fade_gain_code(in_c)));
        }
        if out_c != FadeGain::ZeroDb {
            parameters.push(uint("fade out", fade_gain_code(out_c)));
        }
        if parameters.is_empty() {
            parameters.push(uint("fade in", 0));
            parameters.push(uint("fade out", 0));
        }
    }
    json!({
        "OTIO_SCHEMA": "Transition.1",
        "name": name,
        "transition_type": transition_type,
        "metadata": { EDITOR: {
            "Effects": {
                "Display Type": 1,
                "Effect Name": name,
                "Enabled": true,
                "Name": "Cross Fade",
                "Parameters": parameters,
                "Type": kind_num,
            },
            "Transition Type": otio_type,
        }}
    })
}

fn cross_fade_base_in(o: &Value) -> Option<FadeGain> {
    let meta = &o["metadata"][EDITOR];
    match meta["Effects"]["Type"].as_i64() {
        Some(41) => return Some(FadeGain::Plus3Db),
        Some(40) => return Some(FadeGain::ZeroDb),
        Some(26) => return Some(FadeGain::Minus3Db),
        _ => {}
    }
    match meta["Transition Type"].as_str() {
        Some("Cross Fade +3DB") => Some(FadeGain::Plus3Db),
        Some("Cross Fade 0DB") => Some(FadeGain::ZeroDb),
        Some("Cross Fade -3DB") => Some(FadeGain::Minus3Db),
        Some(_) => None,
        None => (o["transition_type"] == "SMPTE_Dissolve").then_some(FadeGain::ZeroDb),
    }
}

fn audio_kind_in(o: &Value) -> Option<AudioTransition> {
    let base = cross_fade_base_in(o)?;
    let params = o["metadata"][EDITOR]["Effects"]["Parameters"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let fade_in = value(params, "fade in")
        .and_then(Value::as_u64)
        .and_then(fade_gain_from_code);
    let fade_out = value(params, "fade out")
        .and_then(Value::as_u64)
        .and_then(fade_gain_from_code);
    let (in_c, out_c) = if fade_in.is_none() && fade_out.is_none() {
        (base, base)
    } else {
        (
            fade_in.unwrap_or(FadeGain::ZeroDb),
            fade_out.unwrap_or(FadeGain::ZeroDb),
        )
    };
    Some(
        AudioTransition::CrossFade {
            curve: base,
            fade_in: Some(in_c),
            fade_out: Some(out_c),
        }
        .normalized(),
    )
}

fn dissolve_otio(frames: i64) -> Value {
    let mut keys = serde_json::Map::new();
    keys.insert("0".into(), json!({"Value": 0.0, "Variant Type": "Double"}));
    keys.insert(
        frames.to_string(),
        json!({"Value": 1.0, "Variant Type": "Double"}),
    );
    json!({
        "OTIO_SCHEMA": "Transition.1",
        "name": "Cross Dissolve",
        "transition_type": "SMPTE_Dissolve",
        "metadata": { EDITOR: {
            "Effects": {
                "Display Type": 1,
                "Effect Name": "Cross Dissolve",
                "Enabled": true,
                "Name": "Cross Dissolve",
                "Parameters": [{
                    "Default Parameter Value": 0.0,
                    "Key Frames": keys,
                    "Parameter ID": CURVE,
                    "Parameter Value": 0.0,
                    "Variant Type": "Double",
                    "maxValue": 1.0,
                    "minValue": 0.0
                }],
                "Type": 9
            },
            "Transition Type": "Cross Dissolve"
        }}
    })
}

fn otio_for(kind: &TransitionKind, name: &str, frames: i64) -> Value {
    match kind {
        TransitionKind::Picture(pic) => {
            let mut v = match pic {
                PictureTransition::Dissolve => dissolve_otio(frames),
                PictureTransition::DipToColor { color } => dip_otio(*color),
                PictureTransition::Wipe { wipe } => wipe_otio(wipe, frames),
                PictureTransition::SmoothCut {
                    mode,
                    process,
                    course,
                } => smooth_otio(*mode, *process, course, frames),
                PictureTransition::Push { preset, motion } => push_otio(*preset, motion, frames),
                PictureTransition::Slide {
                    preset,
                    out,
                    motion,
                } => slide_otio(*preset, *out, motion, frames),
            };
            if !name.is_empty() {
                v["name"] = Value::String(name.to_string());
            }
            v
        }
        TransitionKind::Audio(audio) => {
            let mut v = cross_fade_otio(*audio);
            if !name.is_empty() {
                v["name"] = Value::String(name.to_string());
            }
            v
        }
        TransitionKind::Other => json!({
            "OTIO_SCHEMA": "Transition.1",
            "name": name,
            "transition_type": "Custom_Transition",
            "metadata": {},
        }),
    }
}

fn apply_keys(v: &mut Value, kind: &TransitionKind, frames: i64) {
    let TransitionKind::Picture(pic) = kind else {
        return;
    };
    let Some(course) = pic.course() else {
        return;
    };
    let Some(parameters) = v
        .pointer_mut(&format!("/metadata/{EDITOR}/Effects/Parameters"))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    if let PictureTransition::Wipe { wipe } = pic {
        for p in parameters.iter_mut() {
            if p["Parameter ID"] == "angle" && !wipe.angle_keys.is_empty() {
                p["Key Frames"] = angle_keys_otio(&wipe.angle_keys);
            } else if p["Parameter ID"] == "border" && !wipe.border_keys.is_empty() {
                p["Key Frames"] = keys_otio(&wipe.border_keys);
            }
        }
    }
    let Some(p) = parameters.iter_mut().find(|p| p["Parameter ID"] == CURVE) else {
        return;
    };
    if course.ease == MotionEase::Custom {
        p["Key Frames"] = keys_otio(&course.curve);
    } else if let Some(obj) = p["Key Frames"].as_object()
        && !obj.is_empty()
    {
        let keys = keys_in(std::slice::from_ref(p), CURVE);
        if let Some(last) = keys.last().map(|k| k.frame)
            && last > 0
            && last != frames
        {
            p["Key Frames"] = keys_otio(&eased(course.ease, frames));
        }
    }
}

fn written(t: &Transition, rate: f64) -> Value {
    let Transition {
        id,
        from: _,
        to: _,
        before,
        after,
        kind,
        name,
        kept_otio,
    } = t;
    let frames = *before + *after;
    let mut v = match kept_otio.as_ref().and_then(super::open_kept) {
        Some(mut v) => {
            apply_keys(&mut v, kind, frames);
            v
        }
        None => otio_for(kind, name, frames),
    };
    v["in_offset"] = rt(*before as f64, rate);
    v["out_offset"] = rt(*after as f64, rate);
    v["metadata"][VIDCUT]["transition"] = Value::String(id.to_string());
    v
}

pub(super) struct Edits<'a> {
    track: TrackView<'a>,
    into: HashMap<ClipId, &'a Transition>,
    out_of: HashMap<ClipId, &'a Transition>,
}

impl<'a> Edits<'a> {
    pub(super) fn of(track: TrackView<'a>) -> Self {
        let mut edits = Self {
            track,
            into: HashMap::new(),
            out_of: HashMap::new(),
        };
        for t in &track.head.transitions {
            match (t.from, t.to) {
                (_, Some(to)) => {
                    edits.into.entry(to).or_insert(t);
                }
                (Some(from), None) => {
                    edits.out_of.entry(from).or_insert(t);
                }
                (None, None) => {}
            }
        }
        edits
    }
}

pub(super) fn head(
    p: &Project,
    edits: &Edits,
    c: &Clip,
    s: i64,
    items: &[Value],
    rate: f64,
) -> Option<Value> {
    let t = *edits.into.get(&c.id)?;
    if place(p, edits.track, t)? != s {
        return None;
    }
    let follows = match (t.from, items.last()) {
        (Some(f), Some(last)) => is_clip_of(last, f),
        (None, Some(last)) => schema(last).starts_with("Gap"),
        (None, None) => true,
        (Some(_), None) => false,
    };
    follows.then(|| written(t, rate))
}

pub(super) fn tail(p: &Project, edits: &Edits, c: &Clip, e: i64, rate: f64) -> Option<Value> {
    let t = *edits.out_of.get(&c.id)?;
    (place(p, edits.track, t)? == e).then(|| written(t, rate))
}

fn is_clip_of(item: &Value, id: ClipId) -> bool {
    item["metadata"][VIDCUT]["clip"]["id"] == json!(id)
}

pub(super) fn close(items: &mut Vec<Value>, rate: f64) {
    if let Some(last) = items.last()
        && schema(last).starts_with("Transition")
    {
        let after = last["out_offset"]["value"].as_f64().unwrap_or(0.0);
        if after > 0.0 {
            items.push(gap(after.round() as i64, rate));
        }
    }
}

#[cfg(test)]
mod tests {
    use vidcut_project::fades::Curve;
    use vidcut_project::model::{AudioTransition, FadeGain, NextIds, Transition};
    use vidcut_project::transitions::{audio_kind_of, cross_fade_curves};

    use super::{cross_fade_otio, kind_in, otio_name};

    #[test]
    fn cross_fade_otio_round_trips_presets_and_independent_curves() {
        let mut ids = NextIds::first();
        let (id, from, to) = (ids.alloc_transition(), ids.alloc_clip(), ids.alloc_clip());
        let make = |k: AudioTransition| {
            let otio = cross_fade_otio(k);
            let t = Transition {
                id,
                from: Some(from),
                to: Some(to),
                before: 12,
                after: 12,
                kind: kind_in(&otio, true),
                name: otio_name(&otio),
                kept_otio: Some(crate::otio::keep(&otio)),
            };
            (t, otio)
        };
        for (gain, expected_type, expected_curve) in [
            (FadeGain::Plus3Db, 41, Curve::Plus3Db),
            (FadeGain::ZeroDb, 40, Curve::ZeroDb),
            (FadeGain::Minus3Db, 26, Curve::Minus3Db),
        ] {
            let k = AudioTransition::cross_fade(gain);
            let (t, otio) = make(k);
            assert_eq!(
                otio["metadata"]["Resolve_OTIO"]["Effects"]["Type"],
                expected_type
            );
            assert_eq!(audio_kind_of(&t), Some(k));
            assert_eq!(
                cross_fade_curves(&t),
                Some((expected_curve, expected_curve))
            );
        }
        let mixed = AudioTransition::CrossFade {
            curve: FadeGain::Plus3Db,
            fade_in: Some(FadeGain::ZeroDb),
            fade_out: Some(FadeGain::Minus3Db),
        };
        let (t, otio) = make(mixed);
        let params = otio["metadata"]["Resolve_OTIO"]["Effects"]["Parameters"]
            .as_array()
            .unwrap();
        assert_eq!(params.len(), 1);
        assert_eq!(params[0]["Parameter ID"], "fade out");
        assert_eq!(params[0]["Parameter Value"], 2);
        assert_eq!(audio_kind_of(&t), Some(mixed));
        assert_eq!(
            cross_fade_curves(&t),
            Some((Curve::Minus3Db, Curve::ZeroDb))
        );
        let both_zero = AudioTransition::CrossFade {
            curve: FadeGain::Plus3Db,
            fade_in: Some(FadeGain::ZeroDb),
            fade_out: Some(FadeGain::ZeroDb),
        };
        let (t0, _) = make(both_zero);
        assert_eq!(audio_kind_of(&t0), Some(both_zero));
        assert_eq!(cross_fade_curves(&t0), Some((Curve::ZeroDb, Curve::ZeroDb)));
    }
}
