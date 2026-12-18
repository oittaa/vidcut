use crate::model::SheetId;
use std::collections::{BTreeSet, HashMap};

use serde_json::{Value, json};

use crate::fades::Curve;
use crate::model::TrackView;
use crate::model::{
    AudioTransition, Clip, ClipId, Course, EdgeWipe, FadeGain, Handle, Keyframe, MAX_ANGLE,
    MAX_BORDER, Motion, MotionEase, PictureTransition, Project, PushPreset, SlidePreset,
    SmoothMode, SmoothProcess, Timed, TrackKind, Transition, TransitionKind, WHITE,
};
use crate::otio_json::{EDITOR, VIDCUT, gap, rt, schema};
use crate::time::Rational;

pub fn name(t: &Transition) -> String {
    if t.name.is_empty() {
        "transition".to_string()
    } else {
        t.name.clone()
    }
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

pub fn kind_in(o: &Value, sound: bool) -> TransitionKind {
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

pub fn dissolves(t: &Transition) -> bool {
    matches!(t.kind, TransitionKind::Picture(PictureTransition::Dissolve))
}

pub fn wipe_of(t: &Transition) -> Option<EdgeWipe> {
    match &t.kind {
        TransitionKind::Picture(PictureTransition::Wipe { wipe }) => Some(wipe.clone()),
        _ => None,
    }
}

pub fn dip_of(t: &Transition) -> Option<[u8; 3]> {
    match &t.kind {
        TransitionKind::Picture(PictureTransition::DipToColor { color }) => Some(*color),
        _ => None,
    }
}

pub fn kind_of(t: &Transition) -> Option<PictureTransition> {
    match &t.kind {
        TransitionKind::Picture(kind) => Some(kind.clone()),
        _ => None,
    }
}

pub fn mixes(t: &Transition) -> bool {
    matches!(t.kind, TransitionKind::Picture(_))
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

pub fn scale_curve(kind: &mut TransitionKind, frame: impl Fn(i64) -> i64, ratio: f64) {
    if let TransitionKind::Picture(pic) = kind
        && let Some(course) = pic.course_mut()
    {
        course.curve = crate::keyframes::scaled(&course.curve, frame, ratio);
    }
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

fn smooth_otio(mode: SmoothMode, process: SmoothProcess, course: &Course, frames: i64) -> Value {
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

pub fn course_played(t: &Transition, frames: i64) -> Option<(PictureTransition, Vec<Keyframe>)> {
    let TransitionKind::Picture(ref kind) = t.kind else {
        return None;
    };
    let course = kind.course()?;
    let keys = match course.ease {
        MotionEase::Custom if course.curve.is_empty() => vec![Keyframe {
            value: course.progress,
            ..Keyframe::default()
        }],
        MotionEase::Custom => course.curve.clone(),
        e => eased(e, frames),
    };
    Some((kind.clone(), keys))
}

const EDGE_WIPE: &str = "Edge Wipe";

fn wipe_otio(wipe: &EdgeWipe, frames: i64) -> Value {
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
    Some(EdgeWipe {
        angle,
        border,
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

pub fn cross_fade(t: &Transition) -> Option<Curve> {
    match t.kind {
        TransitionKind::Audio(kind) => Some(kind.curve().render_curve()),
        _ => None,
    }
}

pub fn audio_kind_of(t: &Transition) -> Option<AudioTransition> {
    match t.kind {
        TransitionKind::Audio(kind) => Some(kind),
        _ => None,
    }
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

#[derive(Debug, Clone, Copy)]
pub struct Playing<'a> {
    pub transition: &'a Transition,
    pub frames: (i64, i64),
    pub before: Option<Timed<&'a Clip>>,
    pub after: Option<Timed<&'a Clip>>,
}

pub fn playing<'a>(
    p: &'a Project,
    track: TrackView<'a>,
    plays: impl Fn(&Transition) -> bool,
) -> Vec<Playing<'a>> {
    playing_on_fps(p, track, p.fps(), plays)
}

pub fn playing_on_fps<'a>(
    p: &'a Project,
    track: TrackView<'a>,
    fps: Rational,
    plays: impl Fn(&Transition) -> bool,
) -> Vec<Playing<'a>> {
    let all = track.head.transitions.iter().filter(|t| plays(t));
    first_come(&fitting_on_fps(p, fps, track, all))
}

type Side<'f, 'a> = Option<&'f Playing<'a>>;

pub fn beside<'f, 'a>(playing: &'f [Playing<'a>], c: Timed<&Clip>) -> (Side<'f, 'a>, Side<'f, 'a>) {
    let touching = |cut: i64| {
        let from = playing.partition_point(|x| x.frames.1 < cut);
        playing[from..]
            .iter()
            .take_while(move |x| x.frames.0 <= cut)
    };
    let is = |x: Option<Timed<&Clip>>| x.is_some_and(|x| std::ptr::eq(x.clip, c.clip));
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
    fitting_on_fps(p, p.fps(), track, list)
}

fn fitting_on_fps<'a>(
    p: &'a Project,
    fps: Rational,
    track: TrackView<'a>,
    list: impl Iterator<Item = &'a Transition>,
) -> Vec<Playing<'a>> {
    let find = |id: Option<ClipId>| track.clip(id?);
    let mut found: Vec<Playing<'a>> = Vec::new();
    for t in list {
        let Some(cut) = place_on_fps(p, fps, track, t) else {
            continue;
        };
        let (a, b) = (cut - t.before, cut + t.after);
        let (before, after) = (find(t.from), find(t.to));
        let covers = |c: Option<Timed<&Clip>>, x: i64, y: i64| {
            c.is_none_or(|c| c.start <= x && c.end() >= y)
        };
        let others_clear = track.clips.within(a, b).iter().all(|c| {
            let side = |o: Option<Timed<&Clip>>| o.is_some_and(|o| std::ptr::eq(o.clip, c.clip));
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

pub fn heard_at(fades: &[Playing], c: Timed<&Clip>, at: i64) -> Option<f64> {
    c.audio.as_ref()?;
    let (a, b) = (c.start, c.end());
    let side = |into: bool| {
        fades.iter().find(|f| {
            let s = if into { f.after } else { f.before };
            s.is_some_and(|x| std::ptr::eq(x.clip, c.clip))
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

pub fn place(p: &Project, track: TrackView<'_>, t: &Transition) -> Option<i64> {
    place_at(p, p.fps(), track, t)
}

pub fn place_on_fps(
    p: &Project,
    fps: Rational,
    track: TrackView<'_>,
    t: &Transition,
) -> Option<i64> {
    place_at(p, fps, track, t)
}

fn place_at(p: &Project, fps: Rational, track: TrackView<'_>, t: &Transition) -> Option<i64> {
    span_at(p, fps, track, (t.from, t.to), (t.before, t.after))
}

pub fn place_span(
    p: &Project,
    track: TrackView<'_>,
    span: (Option<ClipId>, Option<ClipId>),
    sides: (i64, i64),
) -> Option<i64> {
    span_at(p, p.fps(), track, span, sides)
}

fn span_at(
    p: &Project,
    fps: Rational,
    track: TrackView<'_>,
    (from, to): (Option<ClipId>, Option<ClipId>),
    (before, after): (i64, i64),
) -> Option<i64> {
    let clip = |id: Option<ClipId>| match id {
        None => Some(None),
        Some(id) => track.clip(id).map(Some),
    };
    let (from, to) = (clip(from)?, clip(to)?);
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
        && before > 0
        && !shows_media(p, fps, g, cut - before, cut)
    {
        return None;
    }
    if let Some(f) = from.filter(|f| !f.is_generator())
        && after > 0
        && !shows_media(p, fps, f, cut, cut + after)
    {
        return None;
    }
    Some(cut)
}

fn shows_media(p: &Project, fps: Rational, c: Timed<&Clip>, a: i64, b: i64) -> bool {
    if a >= b {
        return true;
    }
    let h = c.heard();
    let Some((_, limit)) = p.source_limit_at(&h, fps) else {
        return false;
    };
    if p.clip_media(&h).is_some_and(crate::model::Media::is_still) {
        return (b - a) as f64 <= limit;
    }
    let play = p.clip_play_at(&h, fps);
    if play.pace.map.len() == 1 {
        return [a, b - 1]
            .into_iter()
            .all(|t| play.frame_overlaps(t - h.start, limit));
    }
    (a..b).all(|t| play.frame_overlaps(t - h.start, limit))
}

pub fn shorten(p: &mut Project, sheet_id: &SheetId) {
    let fps = p.rate(sheet_id);
    for ti in 0..p.tracks(sheet_id).len() {
        let track = p.tracks(sheet_id).at(ti);
        let fits = |t: &Transition, sides| span_at(p, fps, track, (t.from, t.to), sides).is_some();
        let sides: Vec<Option<(i64, i64)>> = (track.transitions.iter())
            .map(|t| {
                if fits(t, (t.before, t.after)) {
                    return None;
                }
                let mut before = t.before;
                while before > 0 && !fits(t, (before, 0)) {
                    before -= 1;
                }
                let mut after = t.after;
                while after > 0 && !fits(t, (0, after)) {
                    after -= 1;
                }
                Some((before, after))
            })
            .collect();
        if sides.iter().any(Option::is_some) {
            let transitions = &mut p.tracks_mut(sheet_id).head_mut(ti).transitions;
            transitions.change(|list| {
                for (t, s) in list.iter_mut().zip(&sides) {
                    if let Some((before, after)) = *s {
                        (t.before, t.after) = (before, after);
                    }
                }
            });
            transitions.retain(|t| t.before > 0 || t.after > 0);
        }
    }
}

pub fn prune_touched(p: &mut Project, sheet_id: &SheetId, before: &Project) -> usize {
    let edited = p.tracks(sheet_id).edited(before.tracks(sheet_id));
    if edited.len() > p.tracks(sheet_id).iter().map(|t| t.transitions.len()).sum() {
        return prune(p, sheet_id);
    }
    let mut touched = vec![BTreeSet::new(); p.tracks(sheet_id).len()];
    for (t, touched) in p.tracks(sheet_id).iter().zip(&mut touched) {
        match before.tracks(sheet_id).by_id(t.id) {
            Some(was) => touched.extend(t.transitions.unlike(&was.head.transitions)),
            None => touched.extend(0..t.transitions.len()),
        }
    }
    for e in edited {
        for spot in [e.was, e.now].into_iter().flatten() {
            let Some(ti) = p.tracks(sheet_id).iter().position(|t| t.id == spot.track) else {
                continue;
            };
            let t = p.tracks(sheet_id).at(ti);
            let near = [
                Some(spot.clip),
                t.clips.ending(spot.clip.start),
                t.clips.starting(spot.clip.end()),
            ];
            let on = near.into_iter().flatten();
            touched[ti].extend(on.flat_map(|c| t.head.transitions.places(c.id)));
        }
    }
    let (mut dropped, fps) = (0, p.rate(sheet_id));
    for (ti, touched) in touched.into_iter().enumerate() {
        let t = p.tracks(sheet_id).at(ti);
        let gone = |&k: &usize| place_at(p, fps, t, &t.head.transitions[k]).is_none();
        let gone: BTreeSet<usize> = touched.into_iter().filter(gone).collect();
        if !gone.is_empty() {
            dropped += gone.len();
            let mut at = 0..;
            let keep = |_: &Transition| !gone.contains(&at.next().expect("a place"));
            p.tracks_mut(sheet_id).head_mut(ti).transitions.retain(keep);
        }
    }
    dropped
}

pub fn prune(p: &mut Project, sheet_id: &SheetId) -> usize {
    let (mut dropped, fps) = (0, p.rate(sheet_id));
    for ti in 0..p.tracks(sheet_id).len() {
        let track = p.tracks(sheet_id).at(ti);
        let fits: Vec<bool> = (track.transitions.iter())
            .map(|t| place_at(p, fps, track, t).is_some())
            .collect();
        let mut keep = fits.into_iter();
        let before = p.tracks(sheet_id).at(ti).transitions.len();
        p.tracks_mut(sheet_id)
            .head_mut(ti)
            .transitions
            .retain(|_| keep.next().unwrap_or(false));
        dropped += before - p.tracks(sheet_id).at(ti).transitions.len();
    }
    dropped
}

pub fn dropped(n: usize) -> String {
    format!("{n} transition(s) no longer fit their edit points and were dropped")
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

fn apply_course(v: &mut Value, kind: &TransitionKind, frames: i64) {
    let TransitionKind::Picture(pic) = kind else {
        return;
    };
    let Some(course) = pic.course() else {
        return;
    };
    let Some(p) = v
        .pointer_mut(&format!("/metadata/{EDITOR}/Effects/Parameters"))
        .and_then(Value::as_array_mut)
        .and_then(|ps| ps.iter_mut().find(|p| p["Parameter ID"] == CURVE))
    else {
        return;
    };
    if course.ease == MotionEase::Custom {
        p["Key Frames"] = keys_otio(&course.curve);
    } else if let Some(obj) = p["Key Frames"].as_object()
        && !obj.is_empty()
    {
        let keys = curve_in(std::slice::from_ref(p));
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
    let mut v = match kept_otio {
        Some(kept) => {
            let mut v = (**kept).clone();
            apply_course(&mut v, kind, frames);
            v
        }
        None => otio_for(kind, name, frames),
    };
    v["in_offset"] = rt(*before as f64, rate);
    v["out_offset"] = rt(*after as f64, rate);
    v["metadata"][VIDCUT]["transition"] = Value::String(id.to_string());
    v
}

pub struct Edits<'a> {
    track: TrackView<'a>,
    into: HashMap<ClipId, &'a Transition>,
    out_of: HashMap<ClipId, &'a Transition>,
}

impl<'a> Edits<'a> {
    pub fn of(track: TrackView<'a>) -> Self {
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

pub fn head(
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

pub fn tail(p: &Project, edits: &Edits, c: &Clip, e: i64, rate: f64) -> Option<Value> {
    let t = *edits.out_of.get(&c.id)?;
    (place(p, edits.track, t)? == e).then(|| written(t, rate))
}

fn is_clip_of(item: &Value, id: ClipId) -> bool {
    item["metadata"][VIDCUT]["clip"]["id"] == json!(id)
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

    use crate::model::{ClipId, Transition, TransitionId};

    #[test]
    fn cross_fade_otio_round_trips_presets_and_independent_curves() {
        use super::{audio_kind_of, cross_fade_curves, cross_fade_otio, kind_in, otio_name};
        use crate::fades::Curve;
        use crate::model::{AudioTransition, FadeGain};

        let make = |k: AudioTransition| {
            let otio = cross_fade_otio(k);
            let t = Transition {
                id: TransitionId::new(1),
                from: Some(ClipId::new(1)),
                to: Some(ClipId::new(2)),
                before: 12,
                after: 12,
                kind: kind_in(&otio, true),
                name: otio_name(&otio),
                kept_otio: Some(otio.clone().into()),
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
