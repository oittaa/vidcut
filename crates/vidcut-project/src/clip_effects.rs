use serde_json::{Value, json};

use crate::fader::GAIN;
use crate::model::{
    ClipAudio, EffectOp, Effects, EqKind, Equalizer, Handle, KeptEffect, Keyframe, SoundFade,
    USUAL_X_LEVEL, USUAL_X_POINT,
};
use crate::otio_json::{EDITOR, schema};

const VOLUME: &str = "Fairlight Clip Volume and Fades";
const PAN: &str = "Fairlight Clip Pan";
const EQUALIZER: &str = "Fairlight Clip Equaliser";
const EQ_BAND: &str = "Fairlight Equaliser Band";

const FADES: [(&str, bool); 4] = [
    ("videoFaderIn", true),
    ("videoFaderOut", false),
    ("faderIn", true),
    ("faderOut", false),
];

const SOUND_FADES: [(&str, &str); 2] = [
    ("faderIn", "fadeInCurvePoint"),
    ("faderOut", "fadeOutCurvePoint"),
];

pub fn rounded(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

pub fn handle_value(name: &str, frames: f64, value: f64) -> Value {
    let mut v = json!({ "Variant Type": "POINTF" });
    v[name] = json!([rounded(frames), rounded(value)]);
    v
}

pub fn handle_point<'a>(key: &'a Value, name: &str) -> Option<&'a Vec<Value>> {
    key.get(name)?.get(name)?.as_array()
}

pub fn plain(id: &str, value: Value, usual: Value, variant: &str) -> Value {
    json!({
        "Default Parameter Value": usual,
        "Parameter ID": id,
        "Parameter Value": value,
        "Variant Type": variant,
    })
}

pub fn keyed(id: &str, value: Value, usual: Value, variant: &str) -> Value {
    let mut p = plain(id, value, usual, variant);
    p["Key Frames"] = json!({});
    p
}

pub fn ranged(mut p: Value, low: f64, high: f64) -> Value {
    p["minValue"] = json!(low);
    p["maxValue"] = json!(high);
    p
}

pub fn group(name: &str, kind: u32, shown: u32, parameters: Vec<Value>) -> Value {
    json!({
        "Display Type": shown,
        "Effect Name": name,
        "Enabled": true,
        "Name": name,
        "Parameters": parameters,
        "Type": kind,
    })
}

pub fn effect(group: Value) -> Value {
    json!({
        "OTIO_SCHEMA": "Effect.1",
        "metadata": { EDITOR: group },
        "name": "",
        "effect_name": "Resolve Effect",
    })
}

pub(super) fn volume(db: f64) -> Value {
    json!({
        "OTIO_SCHEMA": "Effect.1",
        "name": "",
        "effect_name": "Resolve Effect",
        "metadata": { EDITOR: {
            "Effect Name": VOLUME,
            "Enabled": true,
            "Name": "Volume",
            "Type": 62,
            "Parameters": [
                { "Parameter ID": "volume", "Parameter Value": db, "Variant Type": "Double" }
            ],
        } },
    })
}

fn pan_effect(au: &ClipAudio, origin: i64) -> Value {
    let value = au.pan_keys.first().map_or(au.pan, |k| k.value);
    let mut p = ranged(
        keyed("pan", json!(value), json!(0.0), "Double"),
        *crate::fader::PAN.start(),
        *crate::fader::PAN.end(),
    );
    if au.is_pan_keyed() {
        p["Key Frames"] = key_frames(&au.pan_keys, origin);
    }
    let mut g = group(PAN, 72, 1, vec![p]);
    g["Name"] = json!("Pan");
    g["Enabled"] = json!(au.pan_on);
    effect(g)
}

fn is_pan(e: &Value) -> bool {
    e["metadata"][EDITOR]["Effect Name"] == PAN
}

fn pan_param(e: &Value) -> Option<&Value> {
    params(e).find(|p| p["Parameter ID"] == "pan")
}

fn pan_node(item: &Value) -> Option<&Value> {
    item["effects"].as_array()?.iter().find(|e| is_pan(e))
}

pub fn pan_on(item: &Value) -> Option<bool> {
    Some(pan_node(item)?["metadata"][EDITOR]["Enabled"] != false)
}

pub fn pan(item: &Value) -> Option<f64> {
    pan_param(pan_node(item)?)?["Parameter Value"].as_f64()
}

pub fn pan_keys(item: &Value) -> Vec<Keyframe> {
    read_keys(pan_node(item).and_then(pan_param), crate::fader::PAN)
}

pub fn drop_pan(list: &mut Vec<Value>) {
    list.retain(|e| !is_pan(e));
}

fn eq_kind_code(kind: EqKind) -> i64 {
    match kind {
        EqKind::LoShelf => 1,
        EqKind::Bell => 2,
        EqKind::HiShelf => 3,
        EqKind::Notch => 4,
        EqKind::LoPass => 5,
        EqKind::HiPass => 6,
    }
}

fn eq_kind_of(code: i64) -> Option<EqKind> {
    match code {
        1 => Some(EqKind::LoShelf),
        2 => Some(EqKind::Bell),
        3 => Some(EqKind::HiShelf),
        4 => Some(EqKind::Notch),
        5 => Some(EqKind::LoPass),
        6 => Some(EqKind::HiPass),
        _ => None,
    }
}

fn is_equalizer(e: &Value) -> bool {
    e["metadata"][EDITOR]["Effect Name"] == EQUALIZER
}

fn is_eq_band(e: &Value) -> bool {
    e["metadata"][EDITOR]["Effect Name"] == EQ_BAND
}

fn has_keys(e: &Value) -> bool {
    params(e).any(|p| {
        p["Key Frames"]
            .as_object()
            .is_some_and(|keys| !keys.is_empty())
    })
}

fn int_param(id: &str, value: i64, default: i64, low: f64, high: f64) -> Value {
    ranged(keyed(id, json!(value), json!(default), "Int"), low, high)
}

fn equalizer_effects(eq: &Equalizer) -> Vec<Value> {
    let mut out = vec![effect(json!({
        "Display Type": 3,
        "Effect Name": EQUALIZER,
        "Enabled": eq.on,
        "Name": "Equalizer",
        "Parameters": [],
        "Type": 64,
    }))];
    let defaults = crate::equalizer::first();
    let default_q = (crate::equalizer::FIRST_Q * 1000.0).round() as i64;
    for (i, (band, usual)) in eq.bands.iter().zip(&defaults.bands).enumerate() {
        let mut ps = Vec::new();
        if band.kind != usual.kind {
            ps.push(int_param("eq type", eq_kind_code(band.kind), 0, 0.0, 0.0));
        }
        let freq = band.freq.round() as i64;
        if freq != usual.freq.round() as i64 {
            ps.push(int_param("eq frequency", freq, 0, 0.0, 19000.0));
        }
        let gain = (band.gain * 10.0).round() as i64;
        if gain != 0 {
            ps.push(int_param("eq dB gain", gain, 0, -700.0, 240.0));
        }
        let q = (band.q * 1000.0).round() as i64;
        if q != default_q {
            ps.push(int_param("eq qFactor", q, 0, 0.0, 100000.0));
        }
        ps.push(int_param("eq band index", i as i64, i as i64, -1.0, 5.0));
        out.push(effect(json!({
            "Display Type": 3,
            "Effect Name": EQ_BAND,
            "Enabled": band.on,
            "Name": "Equalizer Band",
            "Parameters": ps,
            "Type": 63,
        })));
    }
    out
}

pub fn equalizer(item: &Value) -> Option<Equalizer> {
    let list = item["effects"].as_array()?;
    let main = list.iter().find(|e| is_equalizer(e))?;
    let bands: Vec<&Value> = list.iter().filter(|e| is_eq_band(e)).collect();
    if has_keys(main) || bands.iter().any(|e| has_keys(e)) {
        return None;
    }
    let mut eq = Equalizer {
        on: main["metadata"][EDITOR]["Enabled"] != false,
        ..crate::equalizer::first()
    };
    let mut seen = [false; crate::equalizer::BANDS];
    for e in bands {
        let idx = params(e)
            .find(|p| p["Parameter ID"] == "eq band index")
            .and_then(|p| p["Parameter Value"].as_i64())
            .and_then(|i| usize::try_from(i).ok())
            .filter(|&i| i < crate::equalizer::BANDS)?;
        if std::mem::replace(&mut seen[idx], true) {
            return None;
        }
        let band = &mut eq.bands[idx];
        band.on = e["metadata"][EDITOR]["Enabled"] != false;
        for p in params(e) {
            let v = &p["Parameter Value"];
            match p["Parameter ID"].as_str()? {
                "eq band index" => {}
                "eq type" => band.kind = eq_kind_of(v.as_i64()?)?,
                "eq frequency" => band.freq = v.as_f64()?,
                "eq dB gain" => band.gain = v.as_f64()? / 10.0,
                "eq qFactor" => band.q = v.as_f64()? / 1000.0,
                _ => return None,
            }
        }
    }
    crate::equalizer::problem(&eq).is_none().then_some(eq)
}

pub fn drop_equalizer(list: &mut Vec<Value>, taken: bool) {
    if taken {
        list.retain(|e| !is_equalizer(e) && !is_eq_band(e));
    }
}

pub fn gain(item: &Value) -> Option<f64> {
    let level = volume_param(item)?;
    level["Parameter Value"]
        .as_f64()
        .map(|g| (g * 100.0).round() / 100.0)
}

fn volume_param(item: &Value) -> Option<&Value> {
    let e = item["effects"]
        .as_array()?
        .iter()
        .find(|e| is_volume(e))
        .filter(|e| e["metadata"][EDITOR]["Enabled"] != false)?;
    params(e).find(|p| p["Parameter ID"] == "volume")
}

fn is_volume(e: &Value) -> bool {
    e["metadata"][EDITOR]["Effect Name"] == VOLUME
}

fn read_keys(param: Option<&Value>, range: std::ops::RangeInclusive<f64>) -> Vec<Keyframe> {
    let Some(keys) = param.and_then(|p| p["Key Frames"].as_object()) else {
        return Vec::new();
    };
    let handle = |k: &Value, name: &str, before: bool| {
        let b = handle_point(k, name)?;
        let h = Handle {
            frames: b.first()?.as_f64()?,
            value: b.get(1)?.as_f64()?,
        };
        crate::keyframes::checked_handle(h, before).ok()
    };
    let [before, after] = ["InBez", "OutBez"];
    let mut out: Vec<Keyframe> = keys
        .iter()
        .filter_map(|(t, k)| {
            Some(Keyframe {
                frame: t.parse::<f64>().ok()?.round() as i64,
                value: k["Value"].as_f64()?.clamp(*range.start(), *range.end()),
                in_handle: handle(k, before, true),
                out_handle: handle(k, after, false),
                step: None,
                repeat: None,
            })
        })
        .collect();
    out.sort_by_key(|k| k.frame);
    out.dedup_by_key(|k| k.frame);
    out
}

pub fn sound_fade(item: &Value, head: bool) -> Option<SoundFade> {
    let (length, curve) = SOUND_FADES[usize::from(!head)];
    let all: Vec<&Value> = item["effects"]
        .as_array()?
        .iter()
        .filter(|e| e["metadata"][EDITOR]["Enabled"] != false)
        .flat_map(params)
        .collect();
    let find = |id: &str| all.iter().find(|p| p["Parameter ID"] == id);
    let frames = find(length)?["Parameter Value"]
        .as_f64()
        .filter(|v| *v > 0.0)?;
    let point = find(curve).and_then(|p| {
        let v = p["Parameter Value"].as_array()?;
        Some((v.first()?.as_f64()?, v.get(1)?.as_f64()?))
    });
    let shaped = point.map(|(x, y)| SoundFade {
        frames,
        x_level: y,
        x_point: x,
    });
    let plain = SoundFade::linear(frames);
    match shaped.filter(|f| crate::fades::problem(f).is_none()) {
        Some(f) => Some(f),
        None => crate::fades::problem(&plain).is_none().then_some(plain),
    }
}

pub fn drop_fades(list: &mut Vec<Value>) {
    let ids: Vec<&str> = SOUND_FADES.iter().flat_map(|&(a, b)| [a, b]).collect();
    let is_fade = |p: &Value| ids.iter().any(|id| p["Parameter ID"] == *id);
    let mut faded = Vec::new();
    for e in list.iter_mut() {
        let had = params(e).any(is_fade);
        if had && let Some(ps) = params_of(e) {
            ps.retain(|p| !is_fade(p));
        }
        faded.push(had);
    }
    let mut faded = faded.into_iter();
    list.retain(|e| !faded.next().unwrap_or(false) || in_use(e));
}

fn fade_params(au: &ClipAudio, (head, tail): (bool, bool)) -> Vec<Value> {
    let mut out = Vec::new();
    for ((length, curve), fade, cut) in SOUND_FADES
        .into_iter()
        .zip([au.fade_in, au.fade_out])
        .zip([head, tail])
        .map(|((ids, f), cut)| (ids, f, cut))
    {
        let Some(f) = fade.filter(|_| !cut) else {
            continue;
        };
        out.push(plain(
            length,
            json!(rounded(f.frames)),
            json!(0.0),
            "Double",
        ));
        if !f.is_linear() {
            out.push(plain(
                curve,
                json!([f.x_point, f.x_level]),
                json!([USUAL_X_POINT, USUAL_X_LEVEL]),
                "POINT",
            ));
        }
    }
    out
}

pub fn gain_keys(item: &Value) -> Vec<Keyframe> {
    read_keys(volume_param(item), GAIN)
}

pub fn drop_gain_keys(list: &mut Vec<Value>) {
    for e in list.iter_mut().filter(|e| is_volume(e)) {
        for p in params_of(e).into_iter().flatten() {
            if p["Parameter ID"] == "volume"
                && let Some(o) = p.as_object_mut()
            {
                o.remove("Key Frames");
            }
        }
    }
    list.retain(|e| !is_volume(e) || in_use(e));
}

pub fn key_frames(keys: &[Keyframe], origin: i64) -> Value {
    let [before, after] = ["InBez", "OutBez"];
    let mut out = serde_json::Map::new();
    for k in keys {
        let at = (k.frame - origin) as f64;
        let mut v = json!({ "Value": k.value, "Variant Type": "Double" });
        if let Some(h) = k.in_handle {
            v[before] = handle_value(before, h.frames, h.value);
        }
        if let Some(h) = k.out_handle {
            v[after] = handle_value(after, h.frames, h.value);
        }
        out.insert(frame_key(at), v);
    }
    Value::Object(out)
}

pub fn read(item: &Value) -> (Vec<Value>, Option<Value>) {
    let (mut kept, mut speed) = (Vec::new(), None);
    let all = item["effects"].as_array();
    let eq_on = all
        .into_iter()
        .flatten()
        .any(|e| is_equalizer(e) && e["metadata"][EDITOR]["Enabled"] != false);
    for e in all.into_iter().flatten() {
        let s = schema(e);
        if s.starts_with("LinearTimeWarp")
            || s.starts_with("FreezeFrame")
            || s.starts_with("TimeEffect")
        {
            speed.get_or_insert_with(|| e.clone());
        } else if in_use(e) || (eq_on && is_eq_band(e)) {
            kept.push(e.clone());
        }
    }
    (kept, speed)
}

pub(crate) fn name(e: &Value) -> String {
    let r = &e["metadata"][EDITOR];
    [&r["Name"], &r["Effect Name"], &e["effect_name"], &e["name"]]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|n| !n.is_empty())
        .unwrap_or("")
        .to_string()
}

fn in_use(e: &Value) -> bool {
    let r = &e["metadata"][EDITOR];
    let Some(effect) = r["Effect Name"].as_str() else {
        return !name(e).is_empty();
    };
    if r["Enabled"] == false || effect == EQ_BAND {
        return false;
    }
    let off = |v: &Value, default: &Value| !same_value(v, default);
    effect == "Dynamic Zoom"
        || effect == EQUALIZER
        || params(e).any(|p| {
            let default = &p["Default Parameter Value"];
            let value = &p["Parameter Value"];
            let set = if is_fade(p) {
                value.as_f64().is_some_and(|v| v > 0.0)
            } else {
                !(effect == VOLUME && p["Parameter ID"] == "volume") && off(value, default)
            };
            set || p["Key Frames"]
                .as_object()
                .into_iter()
                .flatten()
                .any(|(_, k)| off(&k["Value"], default))
        })
}

fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (
                x.as_f64().unwrap_or(f64::NAN),
                y.as_f64().unwrap_or(f64::NAN),
            );
            (x - y).abs() <= 1e-6 * x.abs().max(y.abs()).max(1.0)
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same_value(x, y))
        }
        _ => a == b,
    }
}

fn params(e: &Value) -> impl Iterator<Item = &Value> {
    e["metadata"][EDITOR]["Parameters"]
        .as_array()
        .into_iter()
        .flatten()
}

fn params_of(e: &mut Value) -> Option<&mut Vec<Value>> {
    e.pointer_mut(&format!("/metadata/{EDITOR}/Parameters"))
        .and_then(Value::as_array_mut)
}

fn params_mut(list: &mut [Value]) -> impl Iterator<Item = &mut Value> {
    list.iter_mut()
        .flat_map(|e| params_of(e).into_iter().flatten())
}

fn fade(p: &Value) -> Option<bool> {
    FADES
        .iter()
        .find(|(id, _)| p["Parameter ID"] == *id)
        .map(|&(_, head)| head)
}

fn is_fade(p: &Value) -> bool {
    fade(p).is_some()
}

fn zero_fades(e: &mut Value) {
    for p in params_of(e).into_iter().flatten() {
        if is_fade(p) {
            p["Parameter Value"] = json!(0.0);
        }
    }
}

fn hash_value(v: &Value, hasher: &mut sha2::Sha256) {
    use sha2::Digest;
    match v {
        Value::Null => hasher.update([0]),
        Value::Bool(b) => hasher.update([1, u8::from(*b)]),
        Value::Number(n) => {
            hasher.update([2]);
            if let Some(i) = n.as_i64() {
                hasher.update([0]);
                hasher.update(i.to_le_bytes());
            } else if let Some(u) = n.as_u64() {
                hasher.update([1]);
                hasher.update(u.to_le_bytes());
            } else if let Some(f) = n.as_f64() {
                let f = if f == 0.0 { 0.0 } else { f };
                hasher.update([2]);
                hasher.update(f.to_bits().to_le_bytes());
            }
        }
        Value::String(s) => {
            hasher.update([3]);
            hasher.update((s.len() as u64).to_le_bytes());
            hasher.update(s.as_bytes());
        }
        Value::Array(arr) => {
            hasher.update([4]);
            hasher.update((arr.len() as u64).to_le_bytes());
            for x in arr {
                hash_value(x, hasher);
            }
        }
        Value::Object(map) => {
            hasher.update([5]);
            hasher.update((map.len() as u64).to_le_bytes());
            for (k, x) in map {
                hasher.update((k.len() as u64).to_le_bytes());
                hasher.update(k.as_bytes());
                hash_value(x, hasher);
            }
        }
    }
}

fn value_hash(v: &Value) -> [u64; 2] {
    use sha2::Digest;
    let mut hasher = sha2::Sha256::new();
    hash_value(v, &mut hasher);
    let digest = hasher.finalize();
    [
        u64::from_le_bytes(digest[0..8].try_into().expect("8 bytes")),
        u64::from_le_bytes(digest[8..16].try_into().expect("8 bytes")),
    ]
}

fn kept_item(e: &Value) -> KeptEffect {
    let mut head_fade = 0.0_f64;
    let mut tail_fade_video = 0.0_f64;
    let mut tail_fade_audio = 0.0_f64;
    let mut has_tail_video_param = false;
    let mut has_tail_audio_param = false;
    for p in params(e) {
        let val = p["Parameter Value"].as_f64().unwrap_or(0.0).max(0.0);
        match p["Parameter ID"].as_str() {
            Some("videoFaderIn" | "faderIn") => head_fade = head_fade.max(val),
            Some("videoFaderOut") => {
                has_tail_video_param = true;
                tail_fade_video = tail_fade_video.max(val);
            }
            Some("faderOut") => {
                has_tail_audio_param = true;
                tail_fade_audio = tail_fade_audio.max(val);
            }
            _ => {}
        }
    }
    let r = &e["metadata"][EDITOR];
    let effect = r["Effect Name"].as_str();
    let enabled = r["Enabled"] != false;
    let eq_on = is_equalizer(e) && enabled;
    let eq_band = is_eq_band(e);
    let fade_keeps_active = effect.is_some() && enabled && !eq_band;
    let mut zeroed = e.clone();
    zero_fades(&mut zeroed);
    let active_without_fades = in_use(&zeroed);
    KeptEffect {
        name: name(e),
        head_fade,
        tail_fade_video,
        tail_fade_audio,
        has_tail_video_param,
        has_tail_audio_param,
        active_without_fades,
        fade_keeps_active,
        eq_on,
        eq_band,
        has_keys: has_keys(e),
        without_fades_hash: value_hash(&zeroed),
        stretches: Vec::new(),
    }
}

pub fn carried(list: Vec<Value>, from: i64) -> Option<Effects> {
    if list.is_empty() {
        return None;
    }
    let items = list.iter().map(kept_item).collect();
    Some(Effects {
        from,
        list: list.into_iter().map(Into::into).collect(),
        items,
        ops: Vec::new(),
    })
}

fn move_keys(list: &mut [Value], f: &dyn Fn(f64) -> f64) {
    for p in params_mut(list) {
        if let Some(Value::Object(keys)) = p.get_mut("Key Frames") {
            *keys = std::mem::take(keys)
                .into_iter()
                .map(|(t, k)| match t.parse::<f64>() {
                    Ok(at) => (frame_key(f(at)), k),
                    Err(_) => (t, k),
                })
                .collect();
        }
    }
}

fn frame_key(at: f64) -> String {
    if at.fract() == 0.0 {
        format!("{}", at as i64)
    } else {
        at.to_string()
    }
}

pub fn cut(effects: &mut Option<Effects>, head: bool, tail: bool) {
    if let Some(e) = effects {
        e.cut(head, tail);
        if e.items.is_empty() {
            *effects = None;
        }
    }
}

pub fn join(first: &Option<Effects>, second: &Option<Effects>) -> Option<Option<Effects>> {
    let has_fade = |e: &Option<Effects>, head: bool| {
        e.as_ref().is_some_and(|e| {
            e.items.iter().any(|it| {
                if head {
                    it.head_fade > 0.0
                } else {
                    it.tail_fade() > 0.0
                }
            })
        })
    };
    if has_fade(first, false) || has_fade(second, true) {
        return None;
    }
    fn non_fade(e: &Option<Effects>) -> Vec<&KeptEffect> {
        let Some(e) = e.as_ref() else {
            return Vec::new();
        };
        let eq_on = e.items.iter().any(|it| it.eq_on);
        e.items
            .iter()
            .filter(|it| it.active_without_fades || (eq_on && it.eq_band))
            .collect()
    }
    let (a_items, b_items) = (non_fade(first), non_fade(second));
    if a_items.is_empty() != b_items.is_empty() {
        return None;
    }
    if !a_items.is_empty() {
        let (Some(a), Some(b)) = (first.as_ref(), second.as_ref()) else {
            return None;
        };
        if a.from != b.from || a_items.len() != b_items.len() {
            return None;
        }
        for (x, y) in a_items.iter().zip(&b_items) {
            if x.without_fades_hash != y.without_fades_hash
                || (x.has_keys && x.stretches != y.stretches)
            {
                return None;
            }
        }
    }
    let Some(second) = second else {
        return Some(first.clone());
    };
    let mut joined = first.clone().unwrap_or_else(|| Effects {
        from: second.from,
        list: Vec::new(),
        items: Vec::new(),
        ops: Vec::new(),
    });
    let mut changed = false;
    for it in &second.items {
        let mut missing = false;
        if it.has_tail_video_param {
            match joined.items.iter_mut().find(|q| q.has_tail_video_param) {
                Some(q) => {
                    q.tail_fade_video = it.tail_fade_video;
                    changed = true;
                }
                None => missing = true,
            }
        }
        if it.has_tail_audio_param {
            match joined.items.iter_mut().find(|q| q.has_tail_audio_param) {
                Some(q) => {
                    q.tail_fade_audio = it.tail_fade_audio;
                    changed = true;
                }
                None => missing = true,
            }
        }
        if missing {
            let mut added = it.clone();
            added.head_fade = 0.0;
            joined.items.push(added);
            changed = true;
        }
    }
    if changed {
        joined.ops.push(EffectOp::Join {
            second: Box::new(second.clone()),
        });
    }
    Some(Some(joined))
}

fn apply_cut(list: &mut Vec<Value>, head: bool, tail: bool) {
    for p in params_mut(list) {
        if fade(p).is_some_and(|at_head| if at_head { head } else { tail }) {
            p["Parameter Value"] = json!(0.0);
        }
    }
    let eq_on = list
        .iter()
        .any(|k| is_equalizer(k) && k["metadata"][EDITOR]["Enabled"] != false);
    list.retain(|k| in_use(k) || (eq_on && is_eq_band(k)));
}

fn scale_handles(list: &mut [Value], ratio: f64) {
    for p in params_mut(list) {
        let Some(Value::Object(keys)) = p.get_mut("Key Frames") else {
            continue;
        };
        for k in keys.values_mut() {
            for name in ["InBez", "OutBez"] {
                if let Some(b) = k
                    .get_mut(name)
                    .and_then(|h| h.get_mut(name))
                    .and_then(Value::as_array_mut)
                    && let Some(frames) = b.first().and_then(Value::as_f64)
                {
                    b[0] = json!(frames * ratio);
                }
            }
        }
    }
}

fn apply_stretch(list: &mut [Value], ratio: f64) {
    if ratio != 1.0 {
        move_keys(list, &|x| (x * ratio).round());
        for p in params_mut(list) {
            if is_fade(p)
                && let Some(v) = p["Parameter Value"].as_f64()
            {
                p["Parameter Value"] = json!((v * ratio).round());
            }
        }
        scale_handles(list, ratio);
    }
}

fn apply_join(list: &mut Vec<Value>, second: &[Value]) {
    for e in second {
        let mut missing = false;
        for p in params(e).filter(|p| fade(p) == Some(false)) {
            match params_mut(list).find(|q| q["Parameter ID"] == p["Parameter ID"]) {
                Some(q) => q["Parameter Value"] = p["Parameter Value"].clone(),
                None => missing = true,
            }
        }
        if missing {
            list.push(e.clone());
        }
    }
}

impl Effects {
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for n in self.items.iter().map(|it| &it.name) {
            if !n.is_empty() && !names.contains(n) {
                names.push(n.clone());
            }
        }
        names
    }

    fn cut(&mut self, head: bool, tail: bool) {
        for it in &mut self.items {
            if head {
                it.head_fade = 0.0;
            }
            if tail {
                it.tail_fade_video = 0.0;
                it.tail_fade_audio = 0.0;
            }
        }
        let eq_on = self.items.iter().any(|it| it.eq_on);
        let before = self.items.len();
        self.items.retain(|it| it.is_active(eq_on));
        if head || tail || self.items.len() != before {
            self.ops.push(EffectOp::Cut { head, tail });
        }
    }

    pub(crate) fn stretch(&mut self, ratio: f64) {
        if ratio != 1.0 {
            for it in &mut self.items {
                it.head_fade = (it.head_fade * ratio).round();
                it.tail_fade_video = (it.tail_fade_video * ratio).round();
                it.tail_fade_audio = (it.tail_fade_audio * ratio).round();
                if it.has_keys {
                    it.stretches.push(ratio);
                }
            }
            self.ops.push(EffectOp::Stretch { ratio });
        }
    }

    fn applied_list(&self) -> Vec<Value> {
        let mut list: Vec<Value> = self.list.iter().map(|k| (**k).clone()).collect();
        for op in &self.ops {
            match op {
                EffectOp::Cut { head, tail } => apply_cut(&mut list, *head, *tail),
                EffectOp::Stretch { ratio } => apply_stretch(&mut list, *ratio),
                EffectOp::Join { second } => apply_join(&mut list, &second.applied_list()),
            }
        }
        list
    }

    pub fn written(&self, origin: i64, head: bool, tail: bool) -> Vec<Value> {
        let mut list = self.applied_list();
        let by = (self.from - origin) as f64;
        if by != 0.0 {
            move_keys(&mut list, &|at| at + by);
        }
        if head || tail {
            apply_cut(&mut list, head, tail);
        }
        list
    }
}

pub fn sound(au: &ClipAudio, (head, tail): (bool, bool), origin: i64) -> Vec<Value> {
    let mut list = au
        .effects
        .as_ref()
        .map_or_else(Vec::new, |e| e.written(origin, head, tail));
    let db = au.gain_keys.first().map_or(au.gain_db, |k| k.value);
    let fades = fade_params(au, (head, tail));
    let mut level = volume(db)["metadata"][EDITOR]["Parameters"][0].clone();
    if au.is_keyed() {
        level["Key Frames"] = key_frames(&au.gain_keys, origin);
    }
    let carried = list.iter_mut().find(|e| is_volume(e)).and_then(params_of);
    match carried {
        Some(ps) => match ps.iter_mut().find(|p| p["Parameter ID"] == "volume") {
            Some(p) => {
                p["Parameter Value"] = json!(db);
                if let Some(keys) = level.get("Key Frames") {
                    p["Key Frames"] = keys.clone();
                }
            }
            None => ps.push(level),
        },
        None if db != 0.0 || au.is_keyed() || !fades.is_empty() => {
            let mut v = volume(db);
            v["metadata"][EDITOR]["Parameters"][0] = level;
            list.insert(0, v);
        }
        None => {}
    }
    if let Some(ps) = list.iter_mut().find(|e| is_volume(e)).and_then(params_of) {
        ps.extend(fades);
    }
    if au.pan != 0.0 || au.is_pan_keyed() || !au.pan_on {
        list.push(pan_effect(au, origin));
    }
    if let Some(eq) = &au.equalizer
        && (eq.on || *eq != crate::equalizer::usual())
    {
        drop_equalizer(&mut list, true);
        list.extend(equalizer_effects(eq));
    }
    list
}
