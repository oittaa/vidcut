use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;

use serde_json::{Value, json};

use crate::fades::Curve;
use crate::model::TrackView;
use crate::model::{
    AudioTransition, ClipRef, ColMask, Course, EdgeWipe, FadeGain, Handle, Keyframe, MAX_ANGLE,
    MAX_BORDER, Motion, MotionEase, PictureTransition, Project, PushPreset, SlidePreset,
    SmoothMode, SmoothProcess, TrackKind, Transition, WHITE,
};
use crate::otio_json::{EDITOR, VIDCUT, gap, rt, schema};
use crate::shared::SharedVec;

pub fn name(t: &Transition) -> String {
    otio_name(&t.otio)
}

pub fn otio_name(o: &Value) -> String {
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

pub fn dissolves(t: &Transition) -> bool {
    dissolves_in(&t.otio)
}

pub fn wipe_of(t: &Transition) -> Option<EdgeWipe> {
    wipe_in(&t.otio)
}

pub fn dip_of(t: &Transition) -> Option<[u8; 3]> {
    dip_in(&t.otio)
}

fn moving_of(t: &Transition) -> Option<PictureTransition> {
    moving_in(&t.otio)
}

fn smooth_of(t: &Transition) -> Option<PictureTransition> {
    smooth_in(&t.otio)
}

pub fn kind_of(t: &Transition) -> Option<PictureTransition> {
    if let Some(wipe) = wipe_of(t) {
        return Some(PictureTransition::Wipe { wipe });
    }
    if let Some(color) = dip_of(t) {
        return Some(PictureTransition::DipToColor { color });
    }
    if let Some(kind) = moving_of(t).or_else(|| smooth_of(t)) {
        return Some(kind);
    }
    dissolves(t).then_some(PictureTransition::Dissolve)
}

pub fn mixes(t: &Transition) -> bool {
    dissolves(t)
        || wipe_of(t).is_some()
        || dip_of(t).is_some()
        || moving_of(t).is_some()
        || smooth_of(t).is_some()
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

fn double(id: &str, value: f64, max: f64) -> Value {
    json!({
        "Default Parameter Value": 0.0,
        "Key Frames": {},
        "Parameter ID": id,
        "Parameter Value": value,
        "Variant Type": "Double",
        "maxValue": max,
        "minValue": 0.0,
    })
}

fn color(value: [u8; 3], default: [u8; 3]) -> Value {
    json!({
        "Default Parameter Value": crate::model::hex(default),
        "Parameter ID": "color",
        "Parameter Value": crate::model::hex(value),
        "Variant Type": "Color",
    })
}

const DIP: &str = "Dip To Color Dissolve";

pub fn dip_otio(c: [u8; 3]) -> Value {
    let parameters = match c {
        [0, 0, 0] => Vec::new(),
        _ => vec![color(c, [0, 0, 0])],
    };
    custom(DIP, 11, parameters)
}

fn dip_in(o: &Value) -> Option<[u8; 3]> {
    let values = values(o, DIP, 11)?;
    let color = value(values, "color").and_then(Value::as_str);
    Some(color.and_then(crate::cue_text::rgb).unwrap_or([0, 0, 0]))
}

const PUSH: &str = "Push";

const SLIDE: &str = "Slide";

const CURVE: &str = "transitionCustomCurvesKeyframes";

const HANDLE: f64 = 0.3;

pub fn eased(ease: MotionEase, frames: i64) -> Vec<Keyframe> {
    let reach = HANDLE * frames as f64;
    let flat = |frames: f64| Some(Handle { frames, value: 0.0 });
    let (slow_in, slow_out) = match ease {
        MotionEase::In => (true, false),
        MotionEase::Out => (false, true),
        MotionEase::InOut => (true, true),
        _ => (false, false),
    };
    vec![
        Keyframe {
            out_handle: if slow_in { flat(reach) } else { None },
            ..Keyframe::default()
        },
        Keyframe {
            frame: frames,
            value: 1.0,
            in_handle: if slow_out { flat(-reach) } else { None },
            ..Keyframe::default()
        },
    ]
}

pub fn curve_of(m: &Course, frames: i64) -> Vec<Keyframe> {
    match m.ease {
        MotionEase::Custom => m.curve.clone(),
        e => eased(e, frames),
    }
}

pub fn progress_at(m: &Course, frames: i64, frame: i64) -> f64 {
    crate::keyframes::value_at(&curve_of(m, frames), frame as f64).unwrap_or(m.progress)
}

fn customized(m: &mut Course, frames: i64) {
    if m.ease != MotionEase::Custom {
        m.curve = eased(m.ease, frames);
        m.ease = MotionEase::Custom;
    }
}

pub fn put_progress(m: &mut Course, frames: i64, frame: i64, value: f64) {
    customized(m, frames);
    if m.curve.is_empty() {
        m.progress = value;
    } else {
        let i = crate::keyframes::split(&mut m.curve, frame);
        m.curve[i].value = value;
    }
}

pub fn toggle_key(m: &mut Course, frames: i64, frame: i64) {
    customized(m, frames);
    if let Some(i) = m.curve.iter().position(|k| k.frame == frame) {
        m.curve.remove(i);
    } else if m.curve.is_empty() {
        m.curve.push(Keyframe {
            frame,
            value: m.progress,
            ..Keyframe::default()
        });
    } else {
        crate::keyframes::split(&mut m.curve, frame);
    }
}

pub fn reset_curve(m: &mut Course, frames: i64) {
    if m.ease == MotionEase::Custom {
        m.curve = eased(MotionEase::None, frames);
    }
    m.progress = 0.0;
}

pub fn set_ease(m: &mut Course, frames: i64, ease: MotionEase) {
    m.curve = match ease {
        MotionEase::Custom => curve_of(m, frames),
        _ => Vec::new(),
    };
    m.ease = ease;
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

fn curve_in(values: &[Value]) -> Vec<Keyframe> {
    let Some(frames) = values
        .iter()
        .find(|p| p["Parameter ID"] == CURVE)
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

pub fn scale_curve(o: &mut Value, frame: impl Fn(i64) -> i64, ratio: f64) {
    if curved_values(o).is_none() {
        return;
    }
    let Some(p) = o
        .pointer_mut(&format!("/metadata/{EDITOR}/Effects/Parameters"))
        .and_then(Value::as_array_mut)
        .and_then(|ps| ps.iter_mut().find(|p| p["Parameter ID"] == CURVE))
    else {
        return;
    };
    let keys = crate::keyframes::scaled(&curve_in(std::slice::from_ref(p)), frame, ratio);
    p["Key Frames"] = keys_otio(&keys);
}

pub fn push_otio(preset: PushPreset, motion: &Motion, frames: i64) -> Value {
    let style = uint("push style", preset as usize);
    moving_otio((PUSH, 50), style, None, motion, frames)
}

pub fn slide_otio(preset: SlidePreset, out: bool, motion: &Motion, frames: i64) -> Value {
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
    parameters.extend(band_otio(motion.border, motion.feather, motion.color));
    if motion.motion_blur != 0.0 {
        parameters.push(double("motion blur", motion.motion_blur, 1.0));
    }
    parameters.extend(course_otio(&motion.course, frames));
    custom(name, type_of, parameters)
}

fn band_otio(border: f64, feather: bool, c: [u8; 3]) -> Vec<Value> {
    let mut parameters = Vec::new();
    if border != 0.0 {
        parameters.push(double("border", border, MAX_BORDER));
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
        .and_then(crate::cue_text::rgb);
    (
        border.unwrap_or(0.0),
        value(values, "feather").and_then(Value::as_bool) == Some(true),
        color.unwrap_or(WHITE),
    )
}

fn course_otio(course: &Course, frames: i64) -> Vec<Value> {
    let mut parameters = Vec::new();
    if !course.ease.is_none() {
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
            MotionEase::Custom => curve_in(values),
            _ => Vec::new(),
        },
        progress: value(values, CURVE).and_then(Value::as_f64).unwrap_or(0.0),
    })
}

const SMOOTH_CUT: &str = "Smooth Cut";

const MORPH: &str = "Morph Dissolve";

const MODE: &str = "smooth cut mode";

const AI: &str = "smooth cut ai";

const AI_SLOW: &str = "ai_slow";

pub fn smooth_otio(
    mode: SmoothMode,
    process: SmoothProcess,
    course: &Course,
    frames: i64,
) -> Value {
    let mut parameters = Vec::new();
    if !mode.is_better() {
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
    smooth_values(o).map(|(kind, _)| kind)
}

fn smooth_values(o: &Value) -> Option<(PictureTransition, &[Value])> {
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
    let kind = PictureTransition::SmoothCut {
        mode,
        process,
        course: course_in(values)?,
    };
    Some((kind, values))
}

fn curved_values(o: &Value) -> Option<(PictureTransition, &[Value])> {
    let wiped = || wipe_values(o).map(|(wipe, values)| (PictureTransition::Wipe { wipe }, values));
    moving_values(o).or_else(|| smooth_values(o)).or_else(wiped)
}

fn moving_in(o: &Value) -> Option<PictureTransition> {
    moving_values(o).map(|(kind, _)| kind)
}

fn moving_values(o: &Value) -> Option<(PictureTransition, &[Value])> {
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
        let kind = PictureTransition::Push {
            preset: *PushPreset::ALL.get(index(values, "push style", 0)?)?,
            motion: motion(values)?,
        };
        return Some((kind, values));
    }
    let values = values(o, SLIDE, 49)?;
    let kind = PictureTransition::Slide {
        preset: *SlidePreset::ALL.get(index(values, "slide style", 0)?)?,
        out: match index(values, "transition direction", 0)? {
            0 => false,
            1 => true,
            _ => return None,
        },
        motion: motion(values)?,
    };
    Some((kind, values))
}

pub fn course_played(t: &Transition, frames: i64) -> Option<(PictureTransition, Vec<Keyframe>)> {
    let (kind, values) = curved_values(&t.otio)?;
    let course = kind.course()?;
    let keys = match (course.ease, curve_in(values)) {
        (MotionEase::None, _) => eased(MotionEase::None, frames),
        (_, keys) if keys.is_empty() => vec![Keyframe {
            value: course.progress,
            ..Keyframe::default()
        }],
        (_, keys) => keys,
    };
    Some((kind, keys))
}

const EDGE_WIPE: &str = "Edge Wipe";

pub fn wipe_otio(wipe: &EdgeWipe, frames: i64) -> Value {
    let mut parameters = Vec::new();
    if wipe.angle != 0 {
        parameters.push(json!({
            "Default Parameter Value": 0,
            "Key Frames": {},
            "Parameter ID": "angle",
            "Parameter Value": wipe.angle,
            "Variant Type": "Int",
            "maxValue": f64::from(MAX_ANGLE),
            "minValue": -f64::from(MAX_ANGLE),
        }));
    }
    parameters.extend(band_otio(wipe.border, wipe.feather, wipe.color));
    parameters.extend(course_otio(&wipe.course, frames));
    custom(EDGE_WIPE, 13, parameters)
}

fn wipe_in(o: &Value) -> Option<EdgeWipe> {
    wipe_values(o).map(|(wipe, _)| wipe)
}

fn wipe_values(o: &Value) -> Option<(EdgeWipe, &[Value])> {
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
    if angle.abs() > MAX_ANGLE {
        return None;
    }
    let (border, feather, color) = band_in(values);
    let wipe = EdgeWipe {
        angle,
        border,
        feather,
        color,
        course: course_in(values)?,
    };
    Some((wipe, values))
}

fn dissolves_in(o: &Value) -> bool {
    let effect = &o["metadata"][EDITOR]["Effects"]["Effect Name"];
    o["transition_type"] == "SMPTE_Dissolve"
        && effect.as_str().is_none_or(|n| n == "Cross Dissolve")
}

pub fn plays_in(o: &Value, sound: bool) -> bool {
    if sound {
        cross_fade_in(o).is_some()
    } else {
        dissolves_in(o)
            || wipe_in(o).is_some()
            || dip_in(o).is_some()
            || moving_in(o).is_some()
            || smooth_in(o).is_some()
    }
}

pub fn cross_fade(t: &Transition) -> Option<Curve> {
    cross_fade_in(&t.otio)
}

pub fn audio_kind_of(t: &Transition) -> Option<AudioTransition> {
    audio_kind_in(&t.otio)
}

pub fn cross_fade_curves(t: &Transition) -> Option<(Curve, Curve)> {
    let kind = audio_kind_of(t)?;
    Some((
        kind.out_curve().render_curve(),
        kind.in_curve().render_curve(),
    ))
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

pub fn cross_fade_otio(kind: AudioTransition) -> Value {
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

fn cross_fade_in(o: &Value) -> Option<Curve> {
    cross_fade_base_in(o).map(FadeGain::render_curve)
}

#[derive(Debug, Clone, Copy)]
pub struct Playing<'a> {
    pub transition: &'a Transition,
    pub frames: (i64, i64),
    pub before: Option<ClipRef<'a>>,
    pub after: Option<ClipRef<'a>>,
}

pub fn playing<'a>(
    p: &'a Project,
    track: TrackView<'a>,
    plays: impl Fn(&Transition) -> bool,
) -> Vec<Playing<'a>> {
    let all = track.head.transitions.iter().filter(|t| plays(t));
    first_come(&fitting(p, track, all))
}

type Side<'f, 'a> = Option<&'f Playing<'a>>;

pub fn beside<'f, 'a>(playing: &'f [Playing<'a>], c: ClipRef<'_>) -> (Side<'f, 'a>, Side<'f, 'a>) {
    let touching = |cut: i64| {
        let from = playing.partition_point(|x| x.frames.1 < cut);
        playing[from..]
            .iter()
            .take_while(move |x| x.frames.0 <= cut)
    };
    let is = |x: Option<ClipRef<'_>>| x.is_some_and(|x| x.id == c.id);
    (
        touching(c.start).find(|x| is(x.after)),
        touching(c.end()).find(|x| is(x.before)),
    )
}

pub fn playing_in<'a>(
    p: &'a Project,
    track: TrackView<'a>,
    (a, b): (i64, i64),
    plays: impl Fn(usize) -> bool,
) -> Vec<Playing<'a>> {
    let list = &track.head.transitions;
    if list.is_empty() {
        return Vec::new();
    }
    let reach = list.reach();
    let mut wider = reach.max(1);
    loop {
        let from = a.saturating_sub(wider);
        let near = track.clips.within(
            from.saturating_sub(1),
            b.saturating_add(reach).saturating_add(1),
        );
        let on: BTreeSet<usize> = (near.iter())
            .flat_map(|c| list.places(c.id))
            .copied()
            .filter(|&at| plays(at))
            .collect();
        let found = fitting(p, track, on.into_iter().map(|at| &list[at]));
        let mut end = i64::MIN;
        let apart = found.iter().position(|x| {
            let clear = end <= x.frames.0 && (from <= 0 || x.frames.0 - reach >= from);
            end = end.max(x.frames.1);
            clear
        });
        let seen = apart.unwrap_or(found.len());
        if from <= 0 || found[..seen].iter().all(|x| x.frames.1 <= a) {
            let mut out = first_come(&found[seen..]);
            out.retain(|x| x.frames.1 > a && x.frames.0 < b);
            return out;
        }
        wider = wider.saturating_mul(2);
    }
}

fn fitting<'a>(
    p: &'a Project,
    track: TrackView<'a>,
    list: impl Iterator<Item = &'a Transition>,
) -> Vec<Playing<'a>> {
    let find = |id: &Option<String>| track.clip(id.as_ref()?);
    let mut found: Vec<Playing<'a>> = Vec::new();
    for t in list {
        let Some(cut) = place(p, track, t) else {
            continue;
        };
        let (a, b) = (cut - t.before, cut + t.after);
        let (before, after) = (find(&t.from), find(&t.to));
        let covers =
            |c: Option<ClipRef<'_>>, x: i64, y: i64| c.is_none_or(|c| c.start <= x && c.end() >= y);
        let others_clear = track.clips.within(a, b).iter().all(|c| {
            let side = |o: Option<ClipRef<'_>>| o.is_some_and(|o| o.id == c.id);
            side(before) || side(after)
        });
        if b > a && covers(before, a, cut) && covers(after, cut, b) && others_clear {
            found.push(Playing {
                transition: t,
                frames: (a, b),
                before,
                after,
            });
        }
    }
    found.sort_by_key(|x| x.frames.0);
    found
}

fn first_come<'a>(found: &[Playing<'a>]) -> Vec<Playing<'a>> {
    let mut out: Vec<Playing<'a>> = Vec::new();
    for x in found {
        if out.last().is_none_or(|l| l.frames.1 <= x.frames.0) {
            out.push(*x);
        }
    }
    out
}

pub fn placed_in<'a>(
    p: &Project,
    track: TrackView<'a>,
    (a, b): (i64, i64),
) -> Vec<(i64, &'a Transition)> {
    let list = &track.head.transitions;
    if list.is_empty() {
        return Vec::new();
    }
    let reach = list.reach();
    let from = a.saturating_sub(reach).saturating_sub(1);
    let near = (track.clips).within(from, b.saturating_add(reach).saturating_add(1));
    let placed = |x: &'a Transition| {
        let at = place(p, track, x)?;
        (at + x.after >= a && at - x.before <= b).then_some((at, x))
    };
    if near.len() >= list.len() {
        return list.iter().filter_map(placed).collect();
    }
    let on: BTreeSet<usize> = (near.iter())
        .flat_map(|c| list.places(c.id))
        .copied()
        .collect();
    on.into_iter().filter_map(|k| placed(&list[k])).collect()
}

pub fn cross_fades_at<'a>(p: &'a Project, track: TrackView<'a>, at: i64) -> Vec<Playing<'a>> {
    if track.kind != TrackKind::Audio {
        return Vec::new();
    }
    let list = &track.head.transitions;
    playing_in(p, track, (at, at + 1), |k| cross_fade(&list[k]).is_some())
}

pub fn cross_fades<'a>(p: &'a Project, track: TrackView<'a>) -> Vec<Playing<'a>> {
    if track.kind != TrackKind::Audio || track.transitions.is_empty() {
        return Vec::new();
    }
    playing(p, track, |t| cross_fade(t).is_some())
}

pub fn heard_at<'a>(fades: &[Playing], c: impl Into<ClipRef<'a>>, at: i64) -> Option<f64> {
    let c = c.into();
    c.audio.as_ref()?;
    let (a, b) = (c.start, c.end());
    let side = |into: bool| {
        fades.iter().find(|f| {
            let s = if into { f.after } else { f.before };
            s.is_some_and(|x| std::ptr::eq(x.id, c.id) || (x.id == c.id && x.start == c.start))
        })
    };
    let (into, out_of) = (side(true), side(false));
    let (start, end) = (
        into.map_or(a, |f| f.frames.0),
        out_of.map_or(b, |f| f.frames.1),
    );
    if at < start || at >= end {
        return None;
    }
    let share = |f: &Playing, falling: bool| {
        let x = (at - f.frames.0) as f64 / (f.frames.1 - f.frames.0) as f64;
        let (out_curve, in_curve) = cross_fade_curves(f.transition).expect("plays");
        let curve = if falling { out_curve } else { in_curve };
        curve.gain(if falling { 1.0 - x } else { x })
    };
    Some(match (into, out_of) {
        (Some(f), _) if at < f.frames.1 => share(f, false),
        (_, Some(f)) if at >= f.frames.0 => share(f, true),
        _ => 1.0,
    })
}

fn source_range(p: &Project, c: ClipRef<'_>) -> Option<Range<i64>> {
    if c.is_block() {
        return p.source_range(c);
    }
    p.media(c.media).map(|m| p.media_range(m, c))
}

pub fn place(p: &Project, track: TrackView<'_>, t: &Transition) -> Option<i64> {
    let clip = |id: &Option<String>| match id {
        None => Some(None),
        Some(id) => track.clip(id).map(Some),
    };
    let (from, to) = (clip(&t.from)?, clip(&t.to)?);
    let cut = match (from, to) {
        (Some(f), Some(g)) => (g.start == f.end()).then_some(f.end())?,
        (Some(f), None) => f.end(),
        (None, Some(g)) => g.start,
        (None, None) => return None,
    };
    if (from.is_none() && track.clips.ending(cut).is_some())
        || (to.is_none() && track.clips.starting(cut).is_some())
    {
        return None;
    }
    if let Some(g) = to.filter(|g| !g.is_generator())
        && t.before > 0
        && !shows_media(g, source_range(p, g)?, cut - t.before, cut)
    {
        return None;
    }
    if let Some(f) = from.filter(|f| !f.is_generator())
        && t.after > 0
        && !shows_media(f, source_range(p, f)?, cut, cut + t.after)
    {
        return None;
    }
    Some(cut)
}

fn shows_media(c: ClipRef<'_>, have: Range<i64>, a: i64, b: i64) -> bool {
    [a, b - 1]
        .into_iter()
        .all(|t| have.contains(&c.source_at(t)))
}

fn transition_clip_same(a: ClipRef<'_>, b: ClipRef<'_>) -> bool {
    a.id == b.id
        && a.media == b.media
        && a.start == b.start
        && a.duration == b.duration
        && a.source_in == b.source_in
        && a.phase == b.phase
        && a.video == b.video
        && a.audio.as_ref().map(|x| x.stream) == b.audio.as_ref().map(|x| x.stream)
        && a.compound == b.compound
        && a.generator.is_some() == b.generator.is_some()
        && a.title.is_some() == b.title.is_some()
        && a.adjustment == b.adjustment
        && a.speed == b.speed
}

pub fn prune_since(before: &Project, after: &mut Project) -> usize {
    let same_timelines = before.timelines.len() == after.timelines.len()
        && (before.timelines.iter().zip(&after.timelines))
            .all(|(a, b)| a.id == b.id && a.own == b.own);
    if before.sheet_key() != after.sheet_key()
        || !before.media.same(&after.media)
        || !SharedVec::ptr_eq(&before.compounds, &after.compounds)
        || !SharedVec::ptr_eq(&before.nested, &after.nested)
        || before.settings.fps != after.settings.fps
        || !same_timelines
    {
        return prune(after);
    }
    if after.tracks.same(&before.tracks) {
        return 0;
    }
    if after.tracks.unmoved(&before.tracks)
        && (after.tracks.iter().zip(before.tracks.iter()))
            .all(|(a, b)| a.kind == b.kind && a.transitions == b.transitions)
        && !after
            .tracks
            .changed_columns(&before.tracks)
            .intersects(ColMask::SLOTS | ColMask::CORE | ColMask::SOUND | ColMask::EXTRAS)
    {
        return 0;
    }
    let removals: Vec<(usize, HashSet<usize>)> = {
        let diff = after.tracks.diff(&before.tracks);
        let mut touched: HashMap<&str, HashSet<&str>> = HashMap::new();
        for e in &diff.clips {
            if let (Some(was), Some(now)) = (e.was, e.now)
                && was.track == now.track
                && was.layer == 0
                && now.layer == 0
                && was.at == now.at
                && transition_clip_same(was.clip, now.clip)
            {
                continue;
            }
            if let Some(was) = e.was.filter(|s| s.layer == 0) {
                add_neighbors(&mut touched, before, was.track, was.at);
            }
            if let Some(now) = e.now.filter(|s| s.layer == 0) {
                add_neighbors(&mut touched, after, now.track, now.at);
            }
        }
        for run in &diff.shifted {
            if run.layer != 0 || run.count == 0 {
                continue;
            }
            let len = run.clips.len();
            let entry = touched.entry(run.track).or_default();
            let idxs = [
                run.now_from.checked_sub(1),
                Some(run.now_from),
                Some(run.now_from + run.count - 1),
                (run.now_from + run.count < len).then_some(run.now_from + run.count),
            ];
            for idx in idxs.into_iter().flatten() {
                entry.insert(run.clips.at(idx).id.as_str());
            }
        }
        let mut out = Vec::new();
        for ti in 0..after.tracks.len() {
            let track = after.tracks.at(ti);
            if track.transitions.is_empty() {
                continue;
            }
            let was_t = before.track(&track.id);
            let mut bad = HashSet::new();
            match was_t {
                None => {
                    for (idx, t) in track.transitions.iter().enumerate() {
                        if place(after, track, t).is_none() {
                            bad.insert(idx);
                        }
                    }
                }
                Some(was_t) => {
                    let mut candidates = HashSet::new();
                    if !track.clips.is_disjoint() {
                        candidates.extend(0..track.transitions.len());
                    } else if was_t.transitions != track.transitions {
                        let wl: &[Transition] = &was_t.transitions;
                        let nl: &[Transition] = &track.transitions;
                        let pre = wl.iter().zip(nl).take_while(|(a, b)| a == b).count();
                        let suf = wl[pre..]
                            .iter()
                            .rev()
                            .zip(nl[pre..].iter().rev())
                            .take_while(|(a, b)| a == b)
                            .count();
                        candidates.extend(pre..nl.len() - suf);
                    }
                    if let Some(ids) = touched.get(track.head.id.as_str()) {
                        for id in ids {
                            candidates.extend(track.transitions.places(id).iter().copied());
                        }
                    }
                    for idx in candidates {
                        if place(after, track, &track.transitions[idx]).is_none() {
                            bad.insert(idx);
                        }
                    }
                }
            }
            if !bad.is_empty() {
                out.push((ti, bad));
            }
        }
        out
    };
    let mut dropped = 0;
    for (ti, bad) in removals {
        let before_len = after.tracks.at(ti).transitions.len();
        let mut idx = 0usize;
        after.tracks.head_mut(ti).transitions.retain(|_| {
            let keep = !bad.contains(&idx);
            idx += 1;
            keep
        });
        dropped += before_len - after.tracks.at(ti).transitions.len();
    }
    dropped
}

fn add_neighbors<'a>(
    touched: &mut HashMap<&'a str, HashSet<&'a str>>,
    proj: &'a Project,
    track: &str,
    at: usize,
) {
    let Some(t) = proj.track(track) else {
        return;
    };
    let entry = touched.entry(t.head.id.as_str()).or_default();
    if let Some(prev) = at.checked_sub(1).and_then(|k| t.clips.get(k)) {
        entry.insert(prev.id.as_str());
    }
    if let Some(cur) = t.clips.get(at) {
        entry.insert(cur.id.as_str());
    }
    if let Some(next) = t.clips.get(at + 1) {
        entry.insert(next.id.as_str());
    }
}

pub fn prune(p: &mut Project) -> usize {
    let mut dropped = 0;
    for ti in 0..p.tracks.len() {
        let track = p.tracks.at(ti);
        let fits: Vec<bool> = (track.transitions.iter())
            .map(|t| place(p, track, t).is_some())
            .collect();
        let mut keep = fits.into_iter();
        let before = p.tracks.at(ti).transitions.len();
        p.tracks
            .head_mut(ti)
            .transitions
            .retain(|_| keep.next().unwrap_or(false));
        dropped += before - p.tracks.at(ti).transitions.len();
    }
    dropped
}

pub fn dropped(n: usize) -> String {
    format!("{n} transition(s) no longer fit their edit points and were dropped")
}

fn written(t: &Transition, rate: f64) -> Value {
    let Transition {
        id,
        from: _,
        to: _,
        before,
        after,
        otio,
    } = t;
    let mut v = (**otio).clone();
    v["in_offset"] = rt(*before as f64, rate);
    v["out_offset"] = rt(*after as f64, rate);
    v["metadata"][VIDCUT]["transition"] = Value::String(id.clone());
    v
}

pub struct Edits<'a> {
    track: TrackView<'a>,
    into: HashMap<&'a str, &'a Transition>,
    out_of: HashMap<&'a str, &'a Transition>,
}

impl<'a> Edits<'a> {
    pub fn of(track: TrackView<'a>) -> Self {
        let mut edits = Self {
            track,
            into: HashMap::new(),
            out_of: HashMap::new(),
        };
        for t in &track.head.transitions {
            match (&t.from, &t.to) {
                (_, Some(to)) => {
                    edits.into.entry(to.as_str()).or_insert(t);
                }
                (Some(from), None) => {
                    edits.out_of.entry(from.as_str()).or_insert(t);
                }
                (None, None) => {}
            }
        }
        edits
    }
}

pub fn head<'a>(
    p: &Project,
    edits: &Edits,
    c: impl Into<ClipRef<'a>>,
    s: i64,
    items: &[Value],
    rate: f64,
) -> Option<Value> {
    let c = c.into();
    let t = *edits.into.get(c.id.as_str())?;
    if place(p, edits.track, t)? != s {
        return None;
    }
    let follows = match (&t.from, items.last()) {
        (Some(f), Some(last)) => is_clip_of(last, f),
        (None, Some(last)) => schema(last).starts_with("Gap"),
        (None, None) => true,
        (Some(_), None) => false,
    };
    follows.then(|| written(t, rate))
}

pub fn tail<'a>(
    p: &Project,
    edits: &Edits,
    c: impl Into<ClipRef<'a>>,
    e: i64,
    rate: f64,
) -> Option<Value> {
    let c = c.into();
    let t = *edits.out_of.get(c.id.as_str())?;
    (place(p, edits.track, t)? == e).then(|| written(t, rate))
}

fn is_clip_of(item: &Value, id: &str) -> bool {
    item["metadata"][VIDCUT]["clip"]["id"] == id
}

pub fn close(items: &mut Vec<Value>, rate: f64) {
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

    use crate::model::Transition;

    #[test]
    fn cross_fade_otio_round_trips_presets_and_independent_curves() {
        use super::{audio_kind_of, cross_fade_curves, cross_fade_otio};
        use crate::fades::Curve;
        use crate::model::{AudioTransition, FadeGain};

        let make = |k: AudioTransition| Transition {
            id: "t1".into(),
            from: Some("c1".into()),
            to: Some("c2".into()),
            before: 12,
            after: 12,
            otio: cross_fade_otio(k).into(),
        };
        for (gain, expected_type, expected_curve) in [
            (FadeGain::Plus3Db, 41, Curve::Plus3Db),
            (FadeGain::ZeroDb, 40, Curve::ZeroDb),
            (FadeGain::Minus3Db, 26, Curve::Minus3Db),
        ] {
            let k = AudioTransition::cross_fade(gain);
            let t = make(k);
            assert_eq!(
                t.otio["metadata"]["Resolve_OTIO"]["Effects"]["Type"],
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
        let t = make(mixed);
        let params = t.otio["metadata"]["Resolve_OTIO"]["Effects"]["Parameters"]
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
        let t0 = make(both_zero);
        assert_eq!(audio_kind_of(&t0), Some(both_zero));
        assert_eq!(cross_fade_curves(&t0), Some((Curve::ZeroDb, Curve::ZeroDb)));
    }

    fn test_video_media() -> crate::model::Media {
        use crate::model::{Media, MediaInfo, VideoInfo};
        use crate::time::Rational;

        Media {
            id: "m1".into(),
            info: MediaInfo {
                duration: 100.0,
                video: Some(VideoInfo {
                    codec: "h264".into(),
                    profile: None,
                    level: None,
                    width: 1920,
                    height: 1080,
                    sar: [1, 1],
                    pix_fmt: "yuv420p".into(),
                    fps: Rational::new(24, 1).unwrap(),
                    vfr: false,
                    first_pts: 0.0,
                    duration: 100.0,
                    rotation: 0,
                    fields: None,
                    hdr: None,
                    still: false,
                    mastering: None,
                    light: None,
                    hdr10plus: false,
                    alpha: false,
                    dolby_vision: None,
                    raw: None,
                }),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn prune_since_matches_full_prune() {
        use super::{prune, prune_since};
        use crate::model::{Clip, Project, Settings, Track, TrackKind};

        let make = |id: &str, start: i64, source_in: i64| Clip {
            id: id.into(),
            media: "m1".into(),
            start,
            duration: 50,
            source_in,
            video: true,
            enabled: true,
            ..Clip::default()
        };
        let tr = |id: &str, from: Option<&str>, to: Option<&str>| Transition {
            id: id.into(),
            from: from.map(String::from),
            to: to.map(String::from),
            before: 10,
            after: 10,
            otio: Default::default(),
        };
        let mut before = Project::new(Settings::default());
        before.media.put(test_video_media()).unwrap();
        let mut t = Track::new("V1", TrackKind::Video);
        t.clips = vec![
            make("c1", 0, 20),
            make("c2", 50, 20),
            make("c3", 100, 20),
            make("c4", 200, 20),
            make("c5", 250, 20),
        ]
        .into();
        t.transitions = vec![
            tr("x1", Some("c1"), Some("c2")),
            tr("x2", Some("c3"), None),
            tr("x3", Some("c4"), Some("c5")),
        ]
        .into();
        let tl = before.new_timeline("TL".into(), String::new());
        before.add_timeline(tl);
        before.tracks = vec![t].into();
        crate::nesting::synced(&mut before);

        let mut no_timing = before.clone();
        no_timing.tracks.clip_mut(0, 0).enabled = false;
        let mut no_timing_full = no_timing.clone();
        assert_eq!(
            prune_since(&before, &mut no_timing),
            prune(&mut no_timing_full)
        );
        assert_eq!(
            no_timing.tracks.at(0).transitions,
            no_timing_full.tracks.at(0).transitions
        );

        let mut after = before.clone();
        after.tracks.clip_mut(0, 1).source_in = 0;
        after.tracks.clips_mut(0).shift_range(3..5, -50);
        let mut after_full = after.clone();
        assert_eq!(prune_since(&before, &mut after), prune(&mut after_full));
        assert_eq!(
            after.tracks.at(0).transitions,
            after_full.tracks.at(0).transitions
        );
        let track = after.tracks.at(0);
        let kept: Vec<&str> = track.transitions.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(kept, ["x3"]);

        let mut bad_add = before.clone();
        bad_add
            .tracks
            .head_mut(0)
            .transitions
            .push(tr("x4", Some("c1"), Some("c5")));
        let mut bad_add_full = bad_add.clone();
        assert_eq!(prune_since(&before, &mut bad_add), 1);
        assert_eq!(prune(&mut bad_add_full), 1);
        assert_eq!(
            bad_add.tracks.at(0).transitions,
            bad_add_full.tracks.at(0).transitions
        );
        let track_add = bad_add.tracks.at(0);
        let kept_add: Vec<&str> = track_add
            .transitions
            .iter()
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(kept_add, ["x1", "x2", "x3"]);
    }
}
