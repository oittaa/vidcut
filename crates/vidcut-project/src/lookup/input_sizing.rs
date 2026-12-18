use serde_json::{Value, json};

use crate::grade_keys::LAST_PROFILE;
use crate::model::{InputSizing, Picture, Sizing};
use vidcut_base::error::{Error, Result};

fn values_checked(s: &Sizing) -> Result<()> {
    let (lo, hi) = Sizing::SCALE;
    for (name, v) in [("zoom", s.zoom), ("width", s.width), ("height", s.height)] {
        if !(lo..=hi).contains(&v) {
            return Err(Error::invalid(format!(
                "the Input Sizing {name} goes from {lo} to {hi}, not {v}"
            )));
        }
    }
    let reach = Sizing::REACH;
    for (name, v) in [("pan", s.pan), ("tilt", s.tilt)] {
        if !(-reach..=reach).contains(&v) {
            return Err(Error::invalid(format!(
                "the Input Sizing {name} goes from -{reach} to {reach} frames, not {v}"
            )));
        }
    }
    let turns = Picture::TURNS;
    if !(-turns..=turns).contains(&s.rotate) {
        return Err(Error::invalid(format!(
            "the Input Sizing rotate goes from -{turns} to {turns} degrees, not {}",
            s.rotate
        )));
    }
    let lean = Picture::LEAN;
    for (name, v) in [("pitch", s.pitch), ("yaw", s.yaw)] {
        if !(-lean..=lean).contains(&v) {
            return Err(Error::invalid(format!(
                "the Input Sizing {name} goes from -{lean} to {lean}, not {v}"
            )));
        }
    }
    Ok(())
}

pub fn checked(s: &InputSizing) -> Result<Option<InputSizing>> {
    values_checked(&s.values)?;
    for (i, k) in s.keys.iter().enumerate() {
        values_checked(&k.values)?;
        if k.start > LAST_PROFILE || k.end > LAST_PROFILE {
            return Err(Error::invalid(format!(
                "the start and the end of a keyframe go from 0 to {LAST_PROFILE}"
            )));
        }
        if i > 0 && s.keys[i - 1].frame >= k.frame {
            return Err(Error::invalid(
                "the Input Sizing keyframes go in the order of their frames, one on a frame",
            ));
        }
    }
    Ok((!s.is_usual()).then(|| s.clone()))
}

pub fn shown(s: Option<&InputSizing>) -> Value {
    let usual = InputSizing::default();
    let s = s.unwrap_or(&usual);
    let v = &s.values;
    json!({
        "pan": v.pan,
        "tilt": v.tilt,
        "zoom": v.zoom,
        "rotate": v.rotate,
        "width": v.width,
        "height": v.height,
        "pitch": v.pitch,
        "yaw": v.yaw,
        "flip_horizontal": v.flip_horizontal,
        "flip_vertical": v.flip_vertical,
        "keys": s.keys,
    })
}
