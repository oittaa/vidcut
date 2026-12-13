use serde_json::{Value, json};

use crate::model::InputSizing;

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
