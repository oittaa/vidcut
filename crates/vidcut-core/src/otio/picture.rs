use serde_json::{Map, Value, json};

use super::EDITOR;
use super::effects::{effect, group, handle_point, handle_value, keyed, plain, ranged, rounded};
use crate::model::{
    ClipRetime, ClipScaling, CompositeMode, Crop, DynamicZoom, Ease, Handle, Keyframe, Picture,
    Retime, ZoomBox,
};

const TRANSFORM: &str = "Transform";
const CROPPING: &str = "Cropping";
const SCALING: &str = "Retime and Scaling";
const ZOOMING: &str = "Dynamic Zoom";
const COMPOSITE: &str = "Composite";
const LENS: &str = "Lens Correction";
const NAMES: [&str; 6] = [TRANSFORM, CROPPING, SCALING, ZOOMING, COMPOSITE, LENS];

const ZOOM_X: &str = "transformationZoomX";
const ZOOM_Y: &str = "transformationZoomY";
const ZOOM_LINK: &str = "transformationZoomLink";
const PAN: &str = "transformationPan";
const TILT: &str = "transformationTilt";
const ROTATION: &str = "transformationRotationAngle";
const PITCH: &str = "transformationPitch";
const YAW: &str = "transformationYaw";
const ANCHOR: &str = "transformationAnchorPoint";
const FLIP_X: &str = "transformationFlipX";
const FLIP_Y: &str = "transformationFlipY";
const CROPS: [&str; 4] = ["cropLeft", "cropRight", "cropTop", "cropBottom"];
const SOFTNESS: &str = "cropSoftness";
const CROPPED: [&str; 5] = [CROPS[0], CROPS[1], CROPS[2], CROPS[3], SOFTNESS];
const DISTORTION: &str = "distortionParam";
const OPACITY: &str = "opacity";
const MODE: &str = "composite mode";
const SCALE: &str = "scale";
const RETIME: &str = "retime process";
const MOTION: &str = "motion estimation mode";
const EASE: &str = "dynamicZoomEase";
const CENTER: &str = "dynamicZoomCenter";
const SIZE: &str = "dynamicZoomScale";

const RETIME_NEAREST: u8 = 1;
const RETIME_BLEND: u8 = 2;
const RETIME_FLOW: u8 = 3;
const MOTION_BETTER: u8 = 5;
const MOTION_FASTER: u8 = 6;
const MOTION_METAL: u8 = 7;
const REACH: f64 = Picture::REACH;
const TURNS: f64 = Picture::TURNS;
const LEAN: f64 = Picture::LEAN;
const LATER: i64 = 1000;
const SIZES: (f64, f64) = DynamicZoom::SIZE;
const SOFT: f64 = Picture::SOFT;
const PERCENT: f64 = 100.0;

fn scale_code(s: ClipScaling) -> u8 {
    ClipScaling::ALL.iter().position(|x| *x == s).unwrap_or(0) as u8
}

fn kind(e: &Value) -> Option<&'static str> {
    let name = e["metadata"][EDITOR]["Effect Name"].as_str()?;
    let found = NAMES.into_iter().find(|n| *n == name)?;
    (found != COMPOSITE || mixable(e)).then_some(found)
}

fn mode_of(v: &Value) -> Option<CompositeMode> {
    let code = v.as_f64().filter(|c| c.fract() == 0.0 && *c >= 0.0)?;
    CompositeMode::of_code(code as u32)
}

fn mixable(e: &Value) -> bool {
    e["metadata"][EDITOR]["Parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["Parameter ID"] == MODE)
        .all(|p| mode_of(&p["Parameter Value"]).is_some() && !keyframed(p))
}

pub fn is_placing(e: &Value) -> bool {
    kind(e).is_some()
}

fn mode_param(e: &Value) -> Option<Value> {
    e["metadata"][EDITOR]["Parameters"]
        .as_array()?
        .iter()
        .find(|p| p["Parameter ID"] == MODE)
        .cloned()
}

pub(crate) fn with_link(kept: Vec<Value>, g: i64, source: i64) -> Vec<Value> {
    match kept.iter().any(|e| kind(e) == Some(TRANSFORM)) {
        true => kept,
        false => joined(kept, effects(&Picture::default(), g, source)),
    }
}

pub(crate) fn joined(kept: Vec<Value>, mut made: Vec<Value>) -> Vec<Value> {
    let composite = |e: &Value| e["metadata"][EDITOR]["Effect Name"] == COMPOSITE;
    let Some(ours) = made.iter_mut().find(|e| composite(e)) else {
        return kept.into_iter().chain(made).collect();
    };
    let theirs = kept
        .iter()
        .filter(|e| composite(e) && e["metadata"][EDITOR]["Enabled"] != false)
        .find_map(mode_param);
    if mode_param(ours).is_none()
        && let Some(mode) = theirs
        && let Some(params) = ours["metadata"][EDITOR]["Parameters"].as_array_mut()
    {
        params.insert(0, mode);
    }
    kept.into_iter()
        .filter(|e| !composite(e))
        .chain(made)
        .collect()
}

fn known(name: &str) -> &'static [&'static str] {
    match name {
        TRANSFORM => &[
            ZOOM_X, ZOOM_Y, ZOOM_LINK, PAN, TILT, ROTATION, PITCH, YAW, ANCHOR, FLIP_X, FLIP_Y,
        ],
        CROPPING => &CROPPED,
        ZOOMING => &[EASE, CENTER, SIZE],
        COMPOSITE => &[OPACITY, MODE],
        LENS => &[DISTORTION],
        _ => &[SCALE],
    }
}

fn animated(name: &str, id: &str) -> bool {
    name == ZOOMING && (id == CENTER || id == SIZE)
}

fn playable(name: &str, id: &str) -> bool {
    match name {
        TRANSFORM => matches!(
            id,
            ZOOM_X | ZOOM_Y | PAN | TILT | ROTATION | PITCH | YAW | ANCHOR
        ),
        CROPPING => CROPPED.contains(&id),
        COMPOSITE => id == OPACITY,
        LENS => id == DISTORTION,
        _ => false,
    }
}

fn plain_keys(p: &Value) -> bool {
    p["Key Frames"].as_object().is_some_and(|keys| {
        keys.values().all(|k| {
            k.as_object().is_some_and(|o| {
                o.keys()
                    .all(|n| matches!(n.as_str(), "Value" | "Variant Type" | "InBez" | "OutBez"))
            })
        })
    })
}

fn keyframed(p: &Value) -> bool {
    match &p["Key Frames"] {
        Value::Null => false,
        Value::Object(keys) => !keys.is_empty(),
        Value::Array(keys) => !keys.is_empty(),
        _ => true,
    }
}

type Parameters<'a> = (Vec<&'static str>, Vec<(&'a str, &'a Value)>);

fn parameters(effects: &[Value]) -> Option<Parameters<'_>> {
    let (mut found, mut values) = (Vec::new(), Vec::new());
    for name in NAMES {
        let mut of = effects.iter().filter(|e| {
            kind(e) == Some(name) && (name == LENS || e["metadata"][EDITOR]["Enabled"] != false)
        });
        let first = of.next();
        if of.next().is_some() {
            return None;
        }
        let Some(e) = first else {
            continue;
        };
        found.push(name);
        for p in e["metadata"][EDITOR]["Parameters"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let id = p["Parameter ID"].as_str()?;
            if !known(name).contains(&id) {
                return None;
            }
            let keyed = keyframed(p);
            if keyed && animated(name, id) {
                values.push((id, p));
                continue;
            }
            if keyed && !(playable(name, id) && plain_keys(p)) {
                return None;
            }
            values.push((id, p));
        }
    }
    (!found.is_empty()).then_some((found, values))
}

fn ease_code(e: Ease) -> u8 {
    match e {
        Ease::Linear => 0,
        Ease::EaseIn => 1,
        Ease::EaseOut => 2,
        Ease::EaseInOut => 3,
    }
}

fn ease_of(v: &Value) -> Option<Ease> {
    let code = v.as_f64().filter(|c| c.fract() == 0.0)?;
    Ease::ALL
        .into_iter()
        .find(|e| f64::from(ease_code(*e)) == code)
}

fn ends(p: &Value) -> Option<[&Value; 2]> {
    let keys = p["Key Frames"].as_object().filter(|k| k.len() == 2)?;
    let mut at: Vec<(f64, &Value)> = keys
        .iter()
        .map(|(t, k)| {
            Some((
                t.parse::<f64>().ok().filter(|t| t.is_finite())?,
                &k["Value"],
            ))
        })
        .collect::<Option<_>>()?;
    at.sort_by(|a, b| a.0.total_cmp(&b.0));
    (at[0].0 < at[1].0).then(|| [at[0].1, at[1].1])
}

fn zoom_of(ease: Option<&Value>, center: &Value, size: &Value) -> Option<DynamicZoom> {
    let ease = match ease {
        None => Ease::Linear,
        Some(p) => ease_of(&p["Parameter Value"])?,
    };
    let [c0, c1] = ends(center)?;
    let [s0, s1] = ends(size)?;
    let at = |c: &Value, s: &Value| -> Option<ZoomBox> {
        let a = c.as_array().filter(|a| a.len() == 2)?;
        let x = |i: usize| a[i].as_f64().filter(|v| v.is_finite());
        Some(ZoomBox {
            center: [rounded(0.5 + x(0)?), rounded(0.5 - x(1)?)],
            size: rounded(s.as_f64().filter(|v| v.is_finite())?),
        })
    };
    Some(DynamicZoom {
        start: at(c0, s0)?,
        end: at(c1, s1)?,
        ease,
    })
}

fn uint_in(v: &Value, max: u8) -> Option<u8> {
    v.as_f64()
        .filter(|n| n.fract() == 0.0 && (0.0..=f64::from(max)).contains(n))
        .map(|n| n as u8)
}

fn retime_of(process: u8, motion: u8) -> Option<ClipRetime> {
    match (process, motion) {
        (0, 0) => Some(ClipRetime::Project),
        (RETIME_NEAREST, 0) => Some(ClipRetime::Nearest),
        (RETIME_BLEND, 0) => Some(ClipRetime::FrameBlend),
        (RETIME_FLOW, MOTION_BETTER) => Some(ClipRetime::AiSlow),
        (RETIME_FLOW, MOTION_FASTER) => Some(ClipRetime::AiFast),
        (RETIME_FLOW, MOTION_METAL) => Some(ClipRetime::Macos),
        (RETIME_FLOW, 0..=4) => Some(match Retime::ai_here() {
            Retime::Macos => ClipRetime::Macos,
            _ => ClipRetime::AiFast,
        }),
        _ => None,
    }
}

fn retime_params(retime: ClipRetime) -> Vec<Value> {
    let u = |id: &str, v: u8| keyed(id, json!(v), json!(0), "UInt");
    match retime {
        ClipRetime::Project => Vec::new(),
        ClipRetime::Nearest => vec![u(RETIME, RETIME_NEAREST)],
        ClipRetime::FrameBlend => vec![u(RETIME, RETIME_BLEND)],
        ClipRetime::AiFast => vec![u(RETIME, RETIME_FLOW), u(MOTION, MOTION_FASTER)],
        ClipRetime::AiSlow => vec![u(RETIME, RETIME_FLOW), u(MOTION, MOTION_BETTER)],
        ClipRetime::Macos => vec![u(RETIME, RETIME_FLOW), u(MOTION, MOTION_METAL)],
    }
}

pub(crate) fn take_retime(effects: &mut Vec<Value>) -> ClipRetime {
    let mut of = effects
        .iter()
        .enumerate()
        .filter(|(_, e)| kind(e) == Some(SCALING) && e["metadata"][EDITOR]["Enabled"] != false);
    let Some((idx, e)) = of.next() else {
        return ClipRetime::Project;
    };
    if of.next().is_some() {
        return ClipRetime::Project;
    }
    let Some(params) = e["metadata"][EDITOR]["Parameters"].as_array() else {
        return ClipRetime::Project;
    };
    let read = |id: &str, max: u8| {
        let mut found = params.iter().filter(|p| p["Parameter ID"] == id);
        let first = found.next();
        if found.next().is_some() {
            return None;
        }
        match first {
            None => Some((false, 0)),
            Some(p) if !keyframed(p) => Some((true, uint_in(&p["Parameter Value"], max)?)),
            Some(_) => None,
        }
    };
    let (Some((has_p, process)), Some((has_m, motion))) =
        (read(RETIME, RETIME_FLOW), read(MOTION, MOTION_METAL))
    else {
        return ClipRetime::Project;
    };
    if !has_p && !has_m {
        return ClipRetime::Project;
    }
    let Some(retime) = retime_of(process, motion) else {
        return ClipRetime::Project;
    };
    let empty = {
        let Some(ps) = effects[idx]["metadata"][EDITOR]["Parameters"].as_array_mut() else {
            return ClipRetime::Project;
        };
        ps.retain(|p| p["Parameter ID"] != RETIME && p["Parameter ID"] != MOTION);
        ps.is_empty()
    };
    if empty {
        effects.remove(idx);
    }
    retime
}

pub(crate) fn with_retime(mut effects: Vec<Value>, retime: ClipRetime) -> Vec<Value> {
    let params = retime_params(retime);
    if params.is_empty() {
        return effects;
    }
    if let Some(ps) = effects
        .iter_mut()
        .find(|e| kind(e) == Some(SCALING) && e["metadata"][EDITOR]["Enabled"] != false)
        .and_then(|e| e["metadata"][EDITOR]["Parameters"].as_array_mut())
    {
        ps.retain(|p| p["Parameter ID"] != RETIME && p["Parameter ID"] != MOTION);
        ps.extend(params);
    } else {
        let at = (effects.iter())
            .position(|e| kind(e) == Some(COMPOSITE))
            .unwrap_or(effects.len());
        effects.insert(at, effect(group(SCALING, 22, 1, params)));
    }
    effects
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Placement {
    zoom: [f64; 2],
    moved: [f64; 2],
    turn: f64,
    pitch: f64,
    yaw: f64,
    anchor: [f64; 2],
    flips: [bool; 2],
    linked: bool,
    crop: [f64; 4],
    softness: f64,
    distortion: f64,
    lens_off: bool,
    scaling: ClipScaling,
    dynamic: Option<DynamicZoom>,
    mode: CompositeMode,
    opacity: f64,
}

fn placement(effects: &[Value]) -> Option<Placement> {
    let (found, values) = parameters(effects)?;
    let param = |id: &str| values.iter().find(|(k, _)| *k == id).map(|(_, p)| *p);
    let given = |id: &str| param(id).map(|p| &p["Parameter Value"]);
    let number = |id: &str, usual: f64| match given(id) {
        None => Some(usual),
        Some(v) => v.as_f64().filter(|v| v.is_finite()),
    };
    let switch = |id: &str| match given(id) {
        None => Some(false),
        Some(v) => v.as_bool().or_else(|| v.as_f64().map(|x| x != 0.0)),
    };
    let anchor = match given(ANCHOR) {
        None => [0.0, 0.0],
        Some(v) => {
            let a = v.as_array().filter(|a| a.len() == 2)?;
            let x = |i: usize| a[i].as_f64().filter(|v| v.is_finite());
            [x(0)?, x(1)?]
        }
    };
    let scaling = match given(SCALE) {
        None => ClipScaling::Project,
        Some(v) => ClipScaling::ALL[usize::from(uint_in(v, 4)?)],
    };
    let crop = [
        number(CROPS[0], 0.0)?,
        number(CROPS[1], 0.0)?,
        number(CROPS[2], 0.0)?,
        number(CROPS[3], 0.0)?,
    ];
    let dynamic = match found.contains(&ZOOMING) {
        true => Some(zoom_of(param(EASE), param(CENTER)?, param(SIZE)?)?),
        false => None,
    };
    let lens_off = effects
        .iter()
        .find(|e| kind(e) == Some(LENS))
        .is_some_and(|e| e["metadata"][EDITOR]["Enabled"] == false);
    Some(Placement {
        zoom: [number(ZOOM_X, 1.0)?, number(ZOOM_Y, 1.0)?],
        moved: [number(PAN, 0.0)?, number(TILT, 0.0)?],
        turn: number(ROTATION, 0.0)?,
        pitch: number(PITCH, 0.0)?,
        yaw: number(YAW, 0.0)?,
        anchor,
        flips: [switch(FLIP_X)?, switch(FLIP_Y)?],
        linked: !found.contains(&TRANSFORM) || switch(ZOOM_LINK)?,
        crop,
        softness: number(SOFTNESS, 0.0)?,
        distortion: number(DISTORTION, 0.0)?,
        lens_off,
        scaling,
        dynamic,
        mode: match given(MODE) {
            None => CompositeMode::Normal,
            Some(v) => mode_of(v)?,
        },
        opacity: number(OPACITY, PERCENT)? / PERCENT,
    })
}

impl Placement {
    fn picture(&self) -> Picture {
        let ([zx, zy], [ax, ay]) = (self.zoom, self.anchor);
        let turn = if self.turn.abs() > TURNS {
            self.turn % 360.0
        } else {
            self.turn
        };
        let [left, right, top, bottom] = self.crop.map(rounded);
        let pitch = rounded(self.pitch);
        let yaw = rounded(self.yaw);
        let softness = rounded(self.softness);
        let distortion = rounded(self.distortion);
        let opacity = rounded(self.opacity);
        Picture {
            position: Some([rounded(0.5 + self.moved[0]), rounded(0.5 - self.moved[1])]),
            zoom: Some([rounded(zx), rounded(zy)]),
            zoom_link: (!self.linked).then_some(false),
            rotation: Some(rounded(turn)),
            anchor: Some([rounded(0.5 + ax), rounded(0.5 - ay)]),
            pitch: (pitch != 0.0).then_some(pitch),
            yaw: (yaw != 0.0).then_some(yaw),
            flip_horizontal: self.flips[0],
            flip_vertical: self.flips[1],
            crop: Crop {
                left,
                right,
                top,
                bottom,
            },
            crop_softness: (softness != 0.0).then_some(softness),
            distortion: (distortion != 0.0).then_some(distortion),
            lens_correction_off: self.lens_off,
            dynamic_zoom: self.dynamic,
            composite_mode: (self.mode != CompositeMode::Normal).then_some(self.mode),
            opacity: (opacity != 1.0).then_some(opacity),
            scaling: self.scaling,
            ..Picture::default()
        }
    }

    fn with_keys(self, effects: &[Value], origin: i64) -> Option<Picture> {
        let (_, values) = parameters(effects)?;
        let keys = |id: &str| match values.iter().find(|(k, _)| *k == id) {
            None => Some(Vec::new()),
            Some((_, p)) => read_keys(p, origin),
        };
        let mut picture = self.picture();
        let (anchor, anchor_y) = match values.iter().find(|(k, _)| *k == ANCHOR) {
            None => (Vec::new(), Vec::new()),
            Some((_, p)) => read_point_keys(p, origin)?,
        };
        picture.anchor_y_keys = crate::keyframes::y_keys(&anchor, &anchor_y);
        picture.anchor_keys = anchor;
        picture.pitch_keys = keys(PITCH)?
            .into_iter()
            .map(|k| Keyframe {
                value: rounded(k.value),
                ..k
            })
            .collect();
        picture.yaw_keys = keys(YAW)?
            .into_iter()
            .map(|k| Keyframe {
                value: rounded(k.value),
                ..k
            })
            .collect();
        picture.zoom_keys = placed_keys(keys(ZOOM_X)?, |v| v, 1.0);
        picture.zoom_y_keys = placed_keys(keys(ZOOM_Y)?, |v| v, 1.0);
        picture.position_keys = placed_keys(keys(PAN)?, |v| 0.5 + v, 1.0);
        picture.position_y_keys = placed_keys(keys(TILT)?, |v| 0.5 - v, -1.0);
        picture.rotation_keys = keys(ROTATION)?
            .into_iter()
            .map(|k| Keyframe {
                value: if k.value.abs() > TURNS {
                    rounded(k.value % 360.0)
                } else {
                    rounded(k.value)
                },
                ..k
            })
            .collect();
        let crop = [
            keys(CROPS[0])?,
            keys(CROPS[1])?,
            keys(CROPS[2])?,
            keys(CROPS[3])?,
        ];
        picture.crop_left_keys = crop[0]
            .iter()
            .map(|k| Keyframe {
                value: rounded(k.value),
                ..*k
            })
            .collect();
        picture.crop_right_keys = crop[1]
            .iter()
            .map(|k| Keyframe {
                value: rounded(k.value),
                ..*k
            })
            .collect();
        picture.crop_top_keys = crop[2]
            .iter()
            .map(|k| Keyframe {
                value: rounded(k.value),
                ..*k
            })
            .collect();
        picture.crop_bottom_keys = crop[3]
            .iter()
            .map(|k| Keyframe {
                value: rounded(k.value),
                ..*k
            })
            .collect();
        picture.crop_softness_keys = keys(SOFTNESS)?
            .into_iter()
            .map(|k| Keyframe {
                value: rounded(k.value),
                ..k
            })
            .collect();
        picture.distortion_keys = keys(DISTORTION)?
            .into_iter()
            .map(|k| Keyframe {
                value: rounded(k.value),
                ..k
            })
            .collect();
        picture.opacity_keys = keys(OPACITY)?
            .into_iter()
            .map(|k| Keyframe {
                value: rounded(k.value / PERCENT),
                in_handle: scale_handle(k.in_handle, 1.0 / PERCENT),
                out_handle: scale_handle(k.out_handle, 1.0 / PERCENT),
                ..k
            })
            .collect();
        Some(picture)
    }
}

pub fn taken(effects: &[Value], ours: bool) -> bool {
    ours || placement(effects).is_some()
}

pub fn take(
    effects: &[Value],
    ours: Option<&Picture>,
    origin: i64,
) -> Result<(Vec<Value>, Option<Picture>), Vec<String>> {
    let rest = || -> Vec<Value> { effects.iter().filter(|e| !is_placing(e)).cloned().collect() };
    if let Some(p) = ours {
        return Ok((rest(), Some(p.clone())));
    }
    let Some(read) = placement(effects) else {
        return Ok((effects.to_vec(), None));
    };
    let placing = || -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for n in effects
            .iter()
            .filter(|e| is_placing(e))
            .map(super::effects::name)
        {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        names
    };
    let Some(picture) = read.with_keys(effects, origin) else {
        return Err(placing());
    };
    match crate::ops::picture::checked(&picture) {
        Ok(picture) => Ok((rest(), picture.map(crate::shared::Shared::into_inner))),
        Err(_) => Err(placing()),
    }
}

fn moved_at([x, y]: [f64; 2]) -> [f64; 2] {
    [rounded(x - 0.5), rounded(-(y - 0.5))]
}

pub(super) fn read_keys(p: &Value, origin: i64) -> Option<Vec<Keyframe>> {
    let Some(keys) = p.get("Key Frames").and_then(Value::as_object) else {
        return Some(Vec::new());
    };
    if keys.is_empty() {
        return Some(Vec::new());
    }
    let [before, after] = ["InBez", "OutBez"];
    let mut out = Vec::new();
    for (t, k) in keys {
        let at = t.parse::<f64>().ok()?;
        let frame = (at + origin as f64).round() as i64;
        let value = k["Value"].as_f64()?;
        let handle = |name: &str, before: bool| {
            let b = handle_point(k, name)?;
            let h = Handle {
                frames: b.first()?.as_f64()?,
                value: b.get(1)?.as_f64()?,
            };
            crate::keyframes::checked_handle(h, before).ok()
        };
        out.push(Keyframe {
            frame,
            value,
            in_handle: handle(before, true),
            out_handle: handle(after, false),
            step: None,
            repeat: None,
        });
    }
    out.sort_by_key(|k| k.frame);
    out.dedup_by_key(|k| k.frame);
    Some(out)
}

fn read_point_keys(p: &Value, origin: i64) -> Option<(Vec<Keyframe>, Vec<f64>)> {
    let Some(keys) = p.get("Key Frames").and_then(Value::as_object) else {
        return Some((Vec::new(), Vec::new()));
    };
    let mut out: Vec<(Keyframe, f64)> = Vec::new();
    for (t, k) in keys {
        if k.get("InBez").is_some() || k.get("OutBez").is_some() {
            return None;
        }
        let at = t.parse::<f64>().ok()?;
        let frame = (at + origin as f64).round() as i64;
        let a = k["Value"].as_array().filter(|a| a.len() == 2)?;
        let x = |i: usize| a[i].as_f64().filter(|v| v.is_finite());
        let key = Keyframe {
            frame,
            value: rounded(0.5 + x(0)?),
            in_handle: None,
            out_handle: None,
            step: None,
            repeat: None,
        };
        out.push((key, rounded(0.5 - x(1)?)));
    }
    out.sort_by_key(|(k, _)| k.frame);
    out.dedup_by_key(|(k, _)| k.frame);
    Some(out.into_iter().unzip())
}

pub(super) fn merge(
    x: Vec<Keyframe>,
    y: Vec<Keyframe>,
    x_plain: f64,
    y_plain: f64,
) -> Option<(Vec<Keyframe>, Vec<f64>)> {
    if x.is_empty() && y.is_empty() {
        return Some((Vec::new(), Vec::new()));
    }
    if x.is_empty() {
        let ys: Vec<f64> = y.iter().map(|k| k.value).collect();
        let keys = y
            .into_iter()
            .map(|k| Keyframe {
                value: x_plain,
                ..k
            })
            .collect();
        return Some((keys, ys));
    }
    if y.is_empty() {
        return Some((x.clone(), vec![y_plain; x.len()]));
    }
    if x.len() != y.len() || x.iter().zip(&y).any(|(a, b)| a.frame != b.frame) {
        return None;
    }
    Some((x, y.into_iter().map(|k| k.value).collect()))
}

fn scale_handle(h: Option<Handle>, factor: f64) -> Option<Handle> {
    h.map(|h| Handle {
        frames: h.frames,
        value: h.value * factor,
    })
}

fn placed_keys(keys: Vec<Keyframe>, place: impl Fn(f64) -> f64, slope: f64) -> Vec<Keyframe> {
    (keys.into_iter())
        .map(|k| Keyframe {
            value: rounded(place(k.value)),
            in_handle: scale_handle(k.in_handle, slope),
            out_handle: scale_handle(k.out_handle, slope),
            ..k
        })
        .collect()
}

pub(super) fn file_curve(
    keys: &[Keyframe],
    y: Option<&[f64]>,
    source: i64,
    map: impl Fn(f64) -> f64,
    slope: f64,
) -> Option<Value> {
    if keys.is_empty() {
        return None;
    }
    let mut out = serde_json::Map::new();
    for (i, k) in keys.iter().enumerate() {
        let at = (k.frame - source) as f64;
        let raw = y.and_then(|ys| ys.get(i).copied()).unwrap_or(k.value);
        let mut v = json!({ "Value": map(raw), "Variant Type": "Double" });
        let bez = |name: &str, h: Handle| {
            let value = match y {
                Some(_) => 0.0,
                None => h.value * slope,
            };
            handle_value(name, h.frames, value)
        };
        let [before, after] = ["InBez", "OutBez"];
        if let Some(h) = k.in_handle {
            v[before] = bez(before, h);
        }
        if let Some(h) = k.out_handle {
            v[after] = bez(after, h);
        }
        out.insert(key_name(at), v);
    }
    Some(Value::Object(out))
}

fn key_name(at: f64) -> String {
    if at.fract() == 0.0 {
        format!("{}", at as i64)
    } else {
        at.to_string()
    }
}

fn point_curve(keys: &[Keyframe], y: &[Keyframe], source: i64) -> Option<Value> {
    if keys.is_empty() {
        return None;
    }
    let mut out = serde_json::Map::new();
    for (k, ay) in keys.iter().zip(y) {
        let at = (k.frame - source) as f64;
        let value = [rounded(k.value - 0.5), rounded(0.5 - ay.value)];
        out.insert(
            key_name(at),
            json!({ "Value": value, "Variant Type": "POINTF" }),
        );
    }
    Some(Value::Object(out))
}

fn double(id: &str, value: f64, usual: f64, (low, high): (f64, f64)) -> Option<Value> {
    (value != usual).then(|| ranged(keyed(id, json!(value), json!(usual), "Double"), low, high))
}

fn double_frames(
    id: &str,
    value: f64,
    usual: f64,
    range: (f64, f64),
    frames: Option<Value>,
) -> Option<Value> {
    match frames {
        None => double(id, value, usual, range),
        Some(frames) => {
            let mut p = ranged(
                keyed(id, json!(value), json!(usual), "Double"),
                range.0,
                range.1,
            );
            p["Key Frames"] = frames;
            Some(p)
        }
    }
}

fn boolean(id: &str, value: bool, usual: bool) -> Option<Value> {
    (value != usual).then(|| keyed(id, json!(value), json!(usual), "Bool"))
}

fn point(id: &str, value: [f64; 2], usual: [f64; 2], frames: Option<Value>) -> Option<Value> {
    match frames {
        None => (value != usual).then(|| keyed(id, json!(value), json!(usual), "POINTF")),
        Some(frames) => {
            let mut p = keyed(id, json!(value), json!(usual), "POINTF");
            p["Key Frames"] = frames;
            Some(p)
        }
    }
}

fn zooming(z: &DynamicZoom, g: i64) -> Vec<Value> {
    let keys = |a: Value, b: Value, variant: &str| {
        let mut m = Map::new();
        for (at, v) in [(-g, a), (LATER - g, b)] {
            m.insert(
                at.to_string(),
                json!({ "Value": v, "Variant Type": variant }),
            );
        }
        Value::Object(m)
    };
    let middle = |b: &ZoomBox| json!([rounded(b.center[0] - 0.5), rounded(0.5 - b.center[1])]);
    let mut center = plain(CENTER, json!([0.0, 0.0]), json!([0.0, 0.0]), "POINTF");
    center["Key Frames"] = keys(middle(&z.start), middle(&z.end), "POINTF");
    let mut size = ranged(
        plain(SIZE, json!(1.0), json!(1.0), "Double"),
        SIZES.0,
        SIZES.1,
    );
    size["Key Frames"] = keys(json!(z.start.size), json!(z.end.size), "Double");
    let ease = keyed(EASE, json!(ease_code(z.ease)), json!(0), "UInt");
    vec![ease, center, size]
}

pub(crate) fn effects(p: &Picture, g: i64, source: i64) -> Vec<Value> {
    let [zx, zy] = p.scale();
    let [ax, ay] = p.pivot();
    let [pan, tilt] = moved_at(p.place());
    let (zoom, reach) = (Picture::ZOOM, (-REACH, REACH));
    let zoom_x = file_curve(&p.zoom_keys, None, source, |v| v, 1.0);
    let zoom_y = file_curve(&p.zoom_y_keys, None, source, |v| v, 1.0);
    let pan_keys = file_curve(
        &p.position_keys,
        None,
        source,
        |v| moved_at([v, 0.5])[0],
        1.0,
    );
    let tilt_keys = file_curve(
        &p.position_y_keys,
        None,
        source,
        |v| moved_at([0.5, v])[1],
        -1.0,
    );
    let turn_keys = file_curve(&p.rotation_keys, None, source, |v| v, 1.0);
    let zx = p.zoom_keys.first().map_or(zx, |k| k.value);
    let zy = p.zoom_y_keys.first().map_or(zy, |k| k.value);
    let pan = (p.position_keys.first()).map_or(pan, |k| moved_at([k.value, 0.5])[0]);
    let tilt = (p.position_y_keys.first()).map_or(tilt, |k| moved_at([0.5, k.value])[1]);
    let turn = p.rotation_keys.first().map_or(p.turn(), |k| k.value);
    let anchor_keys = point_curve(&p.anchor_keys, &p.anchor_y_keys, source);
    let (ax, ay) = match (p.anchor_keys.first(), p.anchor_y_keys.first()) {
        (Some(k), Some(y)) => (k.value, y.value),
        _ => (ax, ay),
    };
    let pitch_keys = file_curve(&p.pitch_keys, None, source, |v| v, 1.0);
    let pitch = p.pitch_keys.first().map_or(p.pitch(), |k| k.value);
    let yaw_keys = file_curve(&p.yaw_keys, None, source, |v| v, 1.0);
    let yaw = p.yaw_keys.first().map_or(p.yaw(), |k| k.value);
    let linked = p.zoom_link != Some(false);
    let transform: Vec<Value> = [
        double_frames(ZOOM_X, zx, 1.0, zoom, zoom_x),
        double_frames(ZOOM_Y, zy, 1.0, zoom, zoom_y),
        linked.then(|| plain(ZOOM_LINK, json!(true), json!(false), "Bool")),
        double_frames(PAN, pan, 0.0, reach, pan_keys),
        double_frames(TILT, tilt, 0.0, reach, tilt_keys),
        double_frames(ROTATION, turn, 0.0, (-100000.0, 100000.0), turn_keys),
        double_frames(PITCH, pitch, 0.0, (-LEAN, LEAN), pitch_keys),
        double_frames(YAW, yaw, 0.0, (-LEAN, LEAN), yaw_keys),
        point(
            ANCHOR,
            [rounded(ax - 0.5), rounded(0.5 - ay)],
            [0.0, 0.0],
            anchor_keys,
        ),
        boolean(FLIP_X, p.flip_horizontal, false),
        boolean(FLIP_Y, p.flip_vertical, false),
    ]
    .into_iter()
    .flatten()
    .collect();
    let crop_keys = [
        &p.crop_left_keys,
        &p.crop_right_keys,
        &p.crop_top_keys,
        &p.crop_bottom_keys,
    ];
    let mut cropping: Vec<Value> = CROPS
        .into_iter()
        .zip(p.crop.sides())
        .zip(crop_keys)
        .filter_map(|((id, v), keys)| {
            let frames = file_curve(keys, None, source, |n| n, 1.0);
            let value = keys.first().map_or(v, |k| k.value);
            double_frames(id, value, 0.0, (0.0, 1.0), frames)
        })
        .collect();
    let soft_keys = file_curve(&p.crop_softness_keys, None, source, |n| n, 1.0);
    let softness = p
        .crop_softness_keys
        .first()
        .map_or(p.softness(), |k| k.value);
    cropping.extend(double_frames(
        SOFTNESS,
        softness,
        0.0,
        (-SOFT, SOFT),
        soft_keys,
    ));
    let scaling: Vec<Value> = (p.scaling.own())
        .map(|_| keyed(SCALE, json!(scale_code(p.scaling)), json!(0), "UInt"))
        .into_iter()
        .collect();
    let dynamic = p.dynamic_zoom.map_or_else(Vec::new, |z| zooming(&z, g));
    let opacity_keys = file_curve(
        &p.opacity_keys,
        None,
        source,
        |n| rounded(n * PERCENT),
        PERCENT,
    );
    let opacity = p.opacity_keys.first().map_or(p.opaque(), |k| k.value);
    let mode = (p.mode() != CompositeMode::Normal)
        .then(|| keyed(MODE, json!(p.mode().code()), json!(0), "UInt"));
    let composite: Vec<Value> = mode
        .into_iter()
        .chain(double_frames(
            OPACITY,
            rounded(opacity * PERCENT),
            PERCENT,
            (0.0, PERCENT),
            opacity_keys,
        ))
        .collect();
    let distortion_keys = file_curve(&p.distortion_keys, None, source, |n| n, 1.0);
    let distortion = p
        .distortion_keys
        .first()
        .map_or(p.distortion(), |k| k.value);
    let lens: Vec<Value> = double_frames(
        DISTORTION,
        distortion,
        0.0,
        (-Picture::DISTORTION, Picture::DISTORTION),
        distortion_keys,
    )
    .into_iter()
    .collect();
    let mut out: Vec<Value> = [
        (TRANSFORM, 2, transform),
        (CROPPING, 3, cropping),
        (ZOOMING, 59, dynamic),
        (SCALING, 22, scaling),
        (COMPOSITE, 1, composite),
    ]
    .into_iter()
    .filter(|(_, _, list)| !list.is_empty())
    .map(|(name, kind, list)| effect(group(name, kind, 1, list)))
    .collect();
    if !lens.is_empty() || p.lens_correction_off {
        let mut g = group(LENS, 43, 1, lens);
        g["Enabled"] = json!(!p.lens_correction_off);
        out.push(effect(g));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(transform: &[(&str, Value)]) -> Vec<Value> {
        let param = |(id, v): &(&str, Value)| json!({ "Parameter ID": id, "Parameter Value": v });
        let made = |name: &str, kind: u32, params: Vec<Value>| {
            json!({
                "OTIO_SCHEMA": "Effect.1",
                "metadata": { EDITOR: {
                    "Effect Name": name, "Enabled": true, "Name": name,
                    "Parameters": params, "Type": kind,
                } },
            })
        };
        vec![made(TRANSFORM, 2, transform.iter().map(param).collect())]
    }

    fn read(effects: &[Value]) -> Option<Picture> {
        take(effects, None, 0).expect("read").1
    }

    #[test]
    fn a_fitted_pictures_anchor_leaves_its_position_to_the_pan() {
        let transform = [
            (ZOOM_X, json!(2.0)),
            (ZOOM_Y, json!(2.0)),
            (ZOOM_LINK, json!(true)),
            (ROTATION, json!(30.0)),
            (PAN, json!(0.1)),
            (ANCHOR, json!([0.25, 0.1])),
        ];
        let got = read(&given(&transform));
        let want = Picture {
            position: Some([0.6, 0.5]),
            zoom: Some([2.0, 2.0]),
            rotation: Some(30.0),
            anchor: Some([0.75, 0.4]),
            ..Picture::default()
        };
        assert_eq!(got, Some(want));
    }

    #[test]
    fn a_transform_without_an_anchor_reads_without_one() {
        let transform = [
            (ZOOM_X, json!(2.0)),
            (ZOOM_Y, json!(2.0)),
            (ZOOM_LINK, json!(true)),
        ];
        let got = read(&given(&transform));
        let want = Picture {
            zoom: Some([2.0, 2.0]),
            ..Picture::default()
        };
        assert_eq!(got, Some(want));
    }

    #[test]
    fn the_anchor_is_written_from_the_middle_with_y_up() {
        let p = Picture {
            anchor: Some([0.75, 0.4]),
            ..Picture::default()
        };
        let written = effects(&p, 0, 0);
        let anchor = written[0]["metadata"][EDITOR]["Parameters"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|q| q["Parameter ID"] == ANCHOR)
            .map(|q| q["Parameter Value"].clone());
        assert_eq!(anchor, Some(json!([0.25, 0.1])));
    }

    #[test]
    fn a_written_anchor_reads_back_the_same() {
        let p = Picture {
            position: Some([0.6, 0.5]),
            zoom: Some([2.0, 2.0]),
            rotation: Some(30.0),
            anchor: Some([0.75, 0.4]),
            ..Picture::default()
        };
        assert_eq!(read(&effects(&p, 0, 0)), Some(p));
    }

    #[test]
    fn a_written_pitch_and_yaw_read_back_the_same() {
        let p = Picture {
            pitch: Some(0.25),
            yaw: Some(-0.5),
            ..Picture::default()
        };
        assert_eq!(read(&effects(&p, 0, 0)), Some(p));
    }

    #[test]
    fn an_out_handle_offset_goes_to_x_and_is_zero_on_y() {
        let handle = Handle {
            frames: 12.0,
            value: 4.0,
        };
        let at = |value| Keyframe {
            frame: 0,
            value,
            in_handle: None,
            out_handle: Some(handle),
            step: None,
            repeat: None,
        };
        let p = Picture {
            position_keys: vec![at(0.5)],
            position_y_keys: crate::keyframes::y_keys(&[at(0.5)], &[0.5]),
            zoom_keys: vec![at(1.0)],
            zoom_y_keys: crate::keyframes::y_keys(&[at(1.0)], &[1.0]),
            ..Picture::default()
        };
        let written = effects(&p, 0, 0);
        let out = |id: &str| {
            written[0]["metadata"][EDITOR]["Parameters"]
                .as_array()
                .and_then(|ps| ps.iter().find(|q| q["Parameter ID"] == id))
                .and_then(|q| q["Key Frames"]["0"]["OutBez"]["OutBez"].get(1))
                .and_then(Value::as_f64)
                .expect("out handle")
        };
        assert_eq!(out(PAN), 4.0);
        assert_eq!(out(TILT), 0.0);
        assert_eq!((out(ZOOM_X), out(ZOOM_Y)), (4.0, 0.0));
    }

    #[test]
    fn with_retime_writes_keyed_retime_and_motion_parameters() {
        let got: Vec<(u64, Option<u64>, bool)> = [
            ClipRetime::Nearest,
            ClipRetime::FrameBlend,
            ClipRetime::AiFast,
            ClipRetime::AiSlow,
            ClipRetime::Macos,
        ]
        .into_iter()
        .map(|retime| {
            let written = with_retime(Vec::new(), retime);
            let ps = written[0]["metadata"][EDITOR]["Parameters"]
                .as_array()
                .expect("params");
            let process = ps
                .iter()
                .find(|q| q["Parameter ID"] == RETIME)
                .expect("retime");
            let motion = ps.iter().find(|q| q["Parameter ID"] == MOTION);
            (
                process["Parameter Value"].as_u64().expect("value"),
                motion.and_then(|q| q["Parameter Value"].as_u64()),
                ps.iter().all(|q| q["Key Frames"] == json!({})),
            )
        })
        .collect();
        assert_eq!(
            got,
            [
                (1, None, true),
                (2, None, true),
                (3, Some(6), true),
                (3, Some(5), true),
                (3, Some(7), true),
            ]
        );
    }

    #[test]
    fn take_retime_extracts_modeled_retime_and_drops_empty_scaling() {
        let mut effects = with_retime(Vec::new(), ClipRetime::AiSlow);
        assert_eq!(take_retime(&mut effects), ClipRetime::AiSlow);
        assert!(effects.is_empty());
    }

    #[test]
    fn take_retime_imports_optical_flow_without_speed_warp_as_local_ai() {
        let mut effects = vec![effect(group(
            SCALING,
            22,
            1,
            vec![
                keyed(RETIME, json!(3), json!(0), "UInt"),
                keyed(MOTION, json!(2), json!(0), "UInt"),
            ],
        ))];
        #[cfg(target_os = "macos")]
        let want = ClipRetime::Macos;
        #[cfg(not(target_os = "macos"))]
        let want = ClipRetime::AiFast;
        assert_eq!(take_retime(&mut effects), want);
        assert!(effects.is_empty());
    }

    #[test]
    fn take_retime_leaves_nonzero_motion_with_nearest_carried() {
        let orig = vec![effect(group(
            SCALING,
            22,
            1,
            vec![
                keyed(RETIME, json!(1), json!(0), "UInt"),
                keyed(MOTION, json!(5), json!(0), "UInt"),
            ],
        ))];
        let mut effects = orig.clone();
        assert_eq!(take_retime(&mut effects), ClipRetime::Project);
        assert_eq!(effects, orig);
    }

    #[test]
    fn take_retime_succeeds_alongside_unmodeled_transform_parameter() {
        let mut effects = vec![
            effect(group(
                TRANSFORM,
                2,
                1,
                vec![plain("customParam", json!(1), json!(0), "Int")],
            )),
            effect(group(
                SCALING,
                22,
                1,
                vec![
                    keyed(SCALE, json!(scale_code(ClipScaling::Fit)), json!(0), "UInt"),
                    keyed(RETIME, json!(1), json!(0), "UInt"),
                ],
            )),
        ];
        assert_eq!(take_retime(&mut effects), ClipRetime::Nearest);
        assert_eq!(effects.len(), 2);
        assert_eq!(
            effects[1]["metadata"][EDITOR]["Parameters"],
            json!([keyed(
                SCALE,
                json!(scale_code(ClipScaling::Fit)),
                json!(0),
                "UInt"
            )])
        );
    }

    #[test]
    fn matte_composite_modes_write_codes_27_to_31() {
        let modes = [
            CompositeMode::Foreground,
            CompositeMode::Alpha,
            CompositeMode::InvertedAlpha,
            CompositeMode::Lum,
            CompositeMode::InvertedLum,
        ];
        let codes: Vec<Option<u64>> = modes
            .into_iter()
            .map(|mode| {
                let p = Picture {
                    composite_mode: Some(mode),
                    ..Picture::default()
                };
                effects(&p, 0, 0)
                    .iter()
                    .find(|e| e["metadata"][EDITOR]["Effect Name"] == COMPOSITE)
                    .and_then(|e| e["metadata"][EDITOR]["Parameters"].as_array())
                    .and_then(|ps| ps.iter().find(|q| q["Parameter ID"] == MODE))
                    .and_then(|q| q["Parameter Value"].as_u64())
            })
            .collect();
        assert_eq!(codes, [Some(27), Some(28), Some(29), Some(30), Some(31)]);
    }

    #[test]
    fn written_matte_composite_modes_read_back_without_carried_effects() {
        let modes = [
            CompositeMode::Foreground,
            CompositeMode::Alpha,
            CompositeMode::InvertedAlpha,
            CompositeMode::Lum,
            CompositeMode::InvertedLum,
        ];
        let got: Vec<(bool, Option<Picture>)> = modes
            .into_iter()
            .map(|mode| {
                let p = Picture {
                    composite_mode: Some(mode),
                    ..Picture::default()
                };
                let written = effects(&p, 0, 0);
                (written.iter().all(is_placing), read(&written))
            })
            .collect();
        let want: Vec<(bool, Option<Picture>)> = modes
            .into_iter()
            .map(|mode| {
                (
                    true,
                    Some(Picture {
                        composite_mode: Some(mode),
                        ..Picture::default()
                    }),
                )
            })
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn unknown_composite_mode_code_stays_carried() {
        let effect = json!({
            "OTIO_SCHEMA": "Effect.1",
            "metadata": { EDITOR: {
                "Effect Name": COMPOSITE, "Enabled": true, "Name": COMPOSITE,
                "Parameters": [{ "Parameter ID": MODE, "Parameter Value": 32 }],
                "Type": 1,
            } },
        });
        assert!(!is_placing(&effect));
    }

    #[test]
    fn lens_correction_writes_type_43_and_round_trips() {
        let p = Picture {
            distortion: Some(0.35),
            ..Picture::default()
        };
        let written = effects(&p, 0, 0);
        let lens = written
            .iter()
            .find(|e| e["metadata"][EDITOR]["Effect Name"] == LENS)
            .expect("lens effect");
        assert_eq!(lens["metadata"][EDITOR]["Type"], 43);
        assert_eq!(lens["metadata"][EDITOR]["Display Type"], 1);
        assert_eq!(lens["metadata"][EDITOR]["Enabled"], true);
        let param = &lens["metadata"][EDITOR]["Parameters"][0];
        assert_eq!(param["Parameter ID"], DISTORTION);
        assert_eq!(param["Parameter Value"], 0.35);
        assert_eq!(param["Default Parameter Value"], 0.0);
        assert_eq!(param["minValue"], -1.0);
        assert_eq!(param["maxValue"], 1.0);
        assert_eq!(read(&written), Some(p));
    }

    #[test]
    fn lens_correction_disabled_and_keyframed_round_trips() {
        let k0 = Keyframe {
            frame: 0,
            value: -0.25,
            in_handle: None,
            out_handle: None,
            step: None,
            repeat: None,
        };
        let k1 = Keyframe {
            frame: 24,
            value: 0.4,
            in_handle: None,
            out_handle: None,
            step: None,
            repeat: None,
        };
        let p = Picture {
            distortion: Some(-0.25),
            distortion_keys: vec![k0, k1],
            lens_correction_off: true,
            ..Picture::default()
        };
        let written = effects(&p, 0, 10);
        let lens = written
            .iter()
            .find(|e| e["metadata"][EDITOR]["Effect Name"] == LENS)
            .expect("lens effect");
        assert_eq!(lens["metadata"][EDITOR]["Enabled"], false);
        let (rest, imported) = take(&written, None, 10).expect("take");
        assert!(rest.is_empty());
        assert_eq!(imported, Some(p));
    }
}
