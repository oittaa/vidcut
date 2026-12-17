use std::collections::BTreeMap;
use vidcut_project::model::SheetId;

use serde_json::{Value, json};

use super::{Words, db};
use vidcut_project::duck::{AMOUNT_DB, HOLD_MS, LOOKAHEAD_MS, RECOVERY_MS, RISE_MS, THRESHOLD_DB};
use vidcut_project::lookup;
use vidcut_project::model::{
    Clip, DynamicZoom, Marks, Media, Picture, Project, SubtitleStyle, Timed, Title, TitleKind,
};
use vidcut_project::time::{Rational, TimeSpec};

type Show<'a> = &'a dyn Fn(&Value) -> String;

#[derive(Clone)]
struct Shown {
    text: String,
    value: String,
}

impl Shown {
    fn of(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            value: text.clone(),
            text,
        }
    }
}

struct Field {
    name: String,
    old: Option<Shown>,
    new: Shown,
    names: bool,
    quiet: bool,
}

struct Fields {
    thing: String,
    kind: &'static str,
    list: Vec<Field>,
}

impl Fields {
    fn new(thing: impl Into<String>, kind: &'static str) -> Self {
        Self {
            thing: thing.into(),
            kind,
            list: Vec::new(),
        }
    }

    fn shown(&mut self, name: impl Into<String>, olds: Vec<Shown>, new: Shown) {
        let old = match olds.split_first() {
            Some((first, rest)) if rest.iter().all(|o| o.value == first.value) => {
                Some(first.clone())
            }
            _ => None,
        };
        self.list.push(Field {
            name: name.into(),
            old,
            new,
            names: false,
            quiet: false,
        });
    }

    fn put(
        &mut self,
        name: impl Into<String>,
        olds: &[Value],
        new: &Value,
        show: Show,
        usual: &Value,
    ) {
        let shown = |v: &Value| match v {
            v if cleared(v) => Shown {
                text: "usual".into(),
                value: if usual.is_null() {
                    "usual".into()
                } else {
                    show(usual)
                },
            },
            v => Shown::of(show(v)),
        };
        self.shown(name, olds.iter().map(shown).collect(), shown(new));
    }

    fn naming(&mut self) {
        if let Some(f) = self.list.last_mut() {
            f.names = true;
        }
    }

    fn quiet(&mut self) {
        if let Some(f) = self.list.last_mut() {
            f.quiet = true;
        }
    }

    fn text(&self) -> String {
        let changed: Vec<&Field> = self
            .list
            .iter()
            .filter(|f| f.old.as_ref().is_none_or(|o| o.value != f.new.value))
            .collect();
        let moved = !changed.is_empty();
        let shown = if moved {
            changed
        } else {
            self.list.iter().collect()
        };
        let loud = shown.iter().filter(|f| !f.quiet).count();
        let parts: Vec<String> = match (shown.len(), loud) {
            (0, _) => vec!["unchanged".into()],
            (_, 0..=2) => shown
                .iter()
                .map(|f| match &f.old {
                    _ if f.quiet => f.name.clone(),
                    Some(o) if moved => format!("{} {} \u{2192} {}", f.name, o.text, f.new.text),
                    _ => format!("{} {}", f.name, f.new.text),
                })
                .collect(),
            _ => shown.iter().map(|f| f.name.clone()).collect(),
        };
        let bare = moved && loud <= 2 && shown.iter().any(|f| f.names && f.old.is_some());
        let thing = if bare { self.kind } else { &self.thing };
        format!("{thing}: {}", parts.join(", "))
    }
}

struct Set<'a, T> {
    f: Fields,
    of: Vec<&'a T>,
    p: &'a Value,
}

impl<'a, T> Set<'a, T> {
    fn new(f: Fields, of: Vec<&'a T>, p: &'a Value) -> Self {
        Self { f, of, p }
    }

    fn olds(&self, old: impl Fn(&T) -> Value) -> Vec<Value> {
        self.of.iter().map(|x| old(x)).collect()
    }

    fn add(
        &mut self,
        name: impl Into<String>,
        new: &Value,
        show: Show,
        usual: Value,
        old: impl Fn(&T) -> Value,
    ) {
        let olds = self.olds(old);
        self.f.put(name, &olds, new, show, &usual);
    }

    fn put(&mut self, key: &str, name: &str, show: Show, old: impl Fn(&T) -> Value) -> bool {
        self.usual(key, name, show, Value::Null, old)
    }

    fn usual(
        &mut self,
        key: &str,
        name: &str,
        show: Show,
        usual: Value,
        old: impl Fn(&T) -> Value,
    ) -> bool {
        let p = self.p;
        let given = !p[key].is_null();
        if given {
            self.add(name, &p[key], show, usual, old);
        }
        given
    }

    fn zooms(&mut self, show: Show, zoom: impl Fn(&T) -> Option<[f64; 2]>) {
        let p = self.p;
        if p["zoom"].is_null() {
            return;
        }
        let [zx, zy] = match &p["zoom"] {
            Value::Array(a) => [0, 1].map(|k| a.get(k).cloned().unwrap_or(Value::Null)),
            one => [one.clone(), one.clone()],
        };
        let linked = zx == zy && self.of.iter().all(|q| zoom(q).is_none_or(|[a, b]| a == b));
        if linked {
            self.add("Zoom", &zx, show, json!(1.0), |q| {
                json!(zoom(q).map(|[a, _]| a))
            });
        } else {
            self.add("Zoom X", &zx, show, json!(1.0), |q| {
                json!(zoom(q).map(|[a, _]| a))
            });
            self.add("Zoom Y", &zy, show, json!(1.0), |q| {
                json!(zoom(q).map(|[_, b]| b))
            });
        }
    }

    fn told(&mut self, key: &str, name: &str, show: Show) {
        let p = self.p;
        if !p[key].is_null() {
            self.f.put(name, &[], &p[key], show, &Value::Null);
        }
    }
}

fn cleared(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

fn effect_names(v: &Value) -> String {
    let names: Vec<&str> = (v.as_array().into_iter().flatten())
        .map(|i| super::effect_title(&i["effect"]))
        .collect();
    match names.is_empty() {
        true => "none".into(),
        false => names.join(", "),
    }
}

fn trim(n: f64) -> String {
    let s = format!("{n:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn raw(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => on(*b).into(),
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), trim),
        other => other.to_string(),
    }
}

fn on(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

fn number(v: &Value) -> String {
    v.as_f64().map_or_else(|| raw(v), trim)
}

fn percent(v: &Value) -> String {
    v.as_f64()
        .map_or_else(|| raw(v), |n| format!("{}%", trim(n * 100.0)))
}

fn numbers(v: &Value) -> String {
    match v.as_array() {
        Some(a) => a.iter().map(number).collect::<Vec<_>>().join(", "),
        None => number(v),
    }
}

fn percents(v: &Value) -> String {
    match v.as_array() {
        Some(a) => a.iter().map(percent).collect::<Vec<_>>().join(", "),
        None => percent(v),
    }
}

fn degrees(v: &Value) -> String {
    v.as_f64()
        .map_or_else(|| raw(v), |n| format!("{}\u{b0}", trim(n)))
}

fn decibels(v: &Value) -> String {
    db(v)
}

fn ms(v: &Value) -> String {
    v.as_f64()
        .map_or_else(|| raw(v), |n| format!("{} ms", trim(n)))
}

fn level(v: &Value) -> String {
    v.as_f64()
        .map_or_else(|| raw(v), |n| format!("{} dB", trim(n)))
}

fn word(v: &Value) -> String {
    v.as_str().map_or_else(|| raw(v), title_case)
}

fn words(v: &Value) -> String {
    match v.as_array().map(|a| a.iter().map(word).collect::<Vec<_>>()) {
        Some(a) if a.is_empty() => "none".into(),
        Some(a) => a.join(", "),
        None => word(v),
    }
}

pub(super) fn title_case(s: &str) -> String {
    s.split(['_', ' ', '.'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn text(v: &Value) -> String {
    let Some(s) = v.as_str() else {
        return raw(v);
    };
    let plain = vidcut_project::cue_text::plain(s).replace('\n', " ");
    let short: String = plain.chars().take(24).collect();
    if short.len() < plain.len() {
        format!("\u{201c}{}\u{2026}\u{201d}", short.trim_end())
    } else {
        format!("\u{201c}{short}\u{201d}")
    }
}

fn ease(v: &Value) -> String {
    match v.as_str() {
        Some("ease_in_out") => "Ease In and Out".into(),
        _ => word(v),
    }
}

fn upscaler(v: &Value) -> String {
    match v.as_str() {
        Some("project") => "Project Settings".into(),
        Some("macos") => "AI".into(),
        Some("ai_fast") => "AI Fast".into(),
        Some("ai_slow") => "AI Slow".into(),
        _ => word(v),
    }
}

fn retime(v: &Value) -> String {
    if let Ok(r) = serde_json::from_value::<vidcut_project::model::ClipRetime>(v.clone()) {
        return r.title().to_string();
    }
    serde_json::from_value::<vidcut_project::model::ProjectRetime>(v.clone())
        .map_or_else(|_| word(v), |r| r.title().to_string())
}

fn scaling(v: &Value) -> String {
    if let Ok(s) = serde_json::from_value::<vidcut_project::model::ClipScaling>(v.clone()) {
        return s.title().to_string();
    }
    serde_json::from_value::<vidcut_project::model::Scaling>(v.clone())
        .map_or_else(|_| word(v), |s| s.title().to_string())
}

fn resize_filter(v: &Value) -> String {
    if let Ok(f) = serde_json::from_value::<vidcut_project::model::ClipResizeFilter>(v.clone()) {
        return f.title().to_string();
    }
    serde_json::from_value::<vidcut_project::model::ResizeFilter>(v.clone())
        .map_or_else(|_| word(v), |f| f.title().to_string())
}

fn on_off(v: &Value) -> String {
    match v.as_bool() {
        Some(true) => "On".into(),
        Some(false) => "Off".into(),
        None => raw(v),
    }
}

fn color_space(v: &Value) -> String {
    match v.as_str() {
        Some("bt709") => "BT.709".into(),
        Some("bt601") => "BT.601".into(),
        Some("pq") => "BT.2100 PQ".into(),
        Some("hlg") => "BT.2100 HLG".into(),
        _ => word(v),
    }
}

fn rate(v: &Value) -> String {
    v.as_str()
        .and_then(|s| s.parse::<Rational>().ok())
        .map_or_else(|| raw(v), Rational::decimal)
}

const STYLE: [(&str, &str); 32] = [
    ("font", "Font"),
    ("size", "Size"),
    ("line_spacing", "Line Spacing"),
    ("tracking", "Tracking"),
    ("color", "Color"),
    ("bold", "Bold"),
    ("case", "Case"),
    ("outline.color", "Outline"),
    ("outline.size", "Outline Size"),
    ("outline.outside", "Outside Only"),
    ("background.color", "Background"),
    ("background.opacity", "Opacity"),
    ("background.off", "Background Off"),
    ("shape.size", "Box Size"),
    ("shape.center", "Box Center"),
    ("shape.corner", "Box Corner Radius"),
    ("shape.outline_color", "Box Outline"),
    ("shape.outline_width", "Box Outline Width"),
    ("shadow", "Shadow"),
    ("shadow.color", "Shadow Color"),
    ("shadow.opacity", "Shadow Opacity"),
    ("shadow.offset", "Shadow Offset"),
    ("shadow.blur", "Shadow Blur"),
    ("shadow.off", "Shadow Off"),
    ("margin", "Margin"),
    ("position", "Position"),
    ("anchor", "Anchor"),
    ("words", "Words"),
    ("words.show", "Show Words"),
    ("words.color", "Spoken Word"),
    ("words.pop", "Pop"),
    ("speaker_color", "Speaker Color"),
];

fn style_show(key: &str) -> Show<'static> {
    match key {
        "size" | "background.opacity" | "shadow.opacity" | "margin" | "words.pop" => &percent,
        "shape.center" => &percents,
        "shape.size" => &numbers,
        "outline.size"
        | "shadow.blur"
        | "line_spacing"
        | "tracking"
        | "shape.outline_width"
        | "shape.corner" => &number,
        "case" | "words.show" | "speaker_color" | "anchor" => &word,
        _ => &raw,
    }
}

fn leaves(style: &Value) -> BTreeMap<String, Value> {
    fn walk(v: &Value, path: &str, out: &mut BTreeMap<String, Value>) {
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    let at = if path.is_empty() {
                        k.clone()
                    } else {
                        format!("{path}.{k}")
                    };
                    walk(x, &at, out);
                }
            }
            Value::Null => {}
            other => {
                out.insert(path.to_string(), other.clone());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(style, "", &mut out);
    for key in PRESENT {
        if style[key].is_object() {
            out.insert(key.to_string(), json!(true));
        }
    }
    out
}

const PRESENT: [&str; 2] = ["shadow", "words"];

fn style(f: &mut Fields, before: &[Value], after: &Value, size: f64, frame: Option<[f64; 2]>) {
    let pixels = |v: &Value, up: bool| match (v.as_array(), frame) {
        (Some(a), Some(size)) => a
            .iter()
            .zip(size)
            .zip([false, up])
            .map(|((n, side), flip)| match n.as_f64() {
                Some(n) if flip => trim((1.0 - n) * side),
                Some(n) => trim(n * side),
                None => raw(n),
            })
            .collect::<Vec<_>>()
            .join(", "),
        _ => percents(v),
    };
    let offset = |v: &Value| pixels(v, false);
    let place = |v: &Value| pixels(v, true);
    let new = leaves(after);
    let old: Vec<BTreeMap<String, Value>> = before.iter().map(leaves).collect();
    let rank = |k: &str| STYLE.iter().position(|(key, _)| *key == k);
    let mut keys: Vec<&String> = new
        .keys()
        .chain(old.iter().flat_map(|m| m.keys()))
        .collect();
    keys.sort_by(|a, b| (rank(a).is_none(), rank(a), a).cmp(&(rank(b).is_none(), rank(b), b)));
    keys.dedup();
    for key in keys {
        let name = rank(key).map_or_else(|| title_case(key), |i| STYLE[i].1.to_string());
        let usual = if key == "size" {
            json!(size)
        } else {
            Value::Null
        };
        let absent = if PRESENT.contains(&key.as_str()) {
            json!(false)
        } else {
            Value::Null
        };
        let olds: Vec<Value> = old
            .iter()
            .map(|m| m.get(key).cloned().unwrap_or_else(|| absent.clone()))
            .collect();
        let now = new.get(key).cloned().unwrap_or(absent);
        let show: Show = match key.as_str() {
            "shadow.offset" => &offset,
            "position" => &place,
            _ => style_show(key),
        };
        f.put(name, &olds, &now, show, &usual);
    }
}

impl Words<'_> {
    fn tc(&self) -> impl Fn(&Value) -> String + '_ {
        move |v| match (v.as_i64(), self.project) {
            (Some(n), Some(p)) => p.timecode(n),
            _ => raw(v),
        }
    }

    fn frame_at(&self, sheet_id: &SheetId, key: &str) -> Value {
        match &self.params[key] {
            Value::Null => Value::Null,
            v => self
                .frame(sheet_id, v)
                .map_or_else(|| v.clone(), |n| json!(n)),
        }
    }

    fn clip_list(&self, sheet_id: &SheetId, key: &str) -> Vec<Timed<&Clip>> {
        let Some(p) = self.project else {
            return Vec::new();
        };
        let ids = self.ids(sheet_id, key);
        ids.iter()
            .filter_map(|id| p.clip(sheet_id, super::clip_of(id)?))
            .collect()
    }

    pub(super) fn title_set(&self, sheet_id: &SheetId) -> String {
        let clips = self.clip_list(sheet_id, "clip");
        let unnamed = clips
            .iter()
            .all(|c| c.name.as_deref().is_none_or(str::is_empty));
        let titles = clips.iter().filter_map(|c| c.title()).collect();
        let fields = Fields::new(format!("Title {}", self.clips(sheet_id, "clip")), "Title");
        let mut s = Set::new(fields, titles, self.params);
        if s.put("text", "Text", &text, |t| json!(t.text)) && unnamed {
            s.f.naming();
        }
        s.put("kind", "Kind", &word, |t| json!(t.kind));
        let first = s.of.first().copied();
        let align = first.map_or(Value::Null, |t| json!(t.align()));
        s.usual("align", "Align", &word, align, |t| json!(t.align));
        let anchor = first.map_or(Value::Null, |t| {
            json!(Title::usual_anchor(
                t.kind,
                t.align(),
                vidcut_project::model::TitlePart::Lower
            ))
        });
        s.usual("anchor", "Anchor", &word, anchor, |t| json!(t.anchor));
        if self.params["style"].is_object() {
            let kind = first.map_or(TitleKind::Text, |t| t.kind);
            let size = Title::usual_size(kind, self.project.map_or(1080, |pr| pr.height()));
            let olds = s.olds(|t| json!(t.style));
            style(&mut s.f, &olds, &self.params["style"], size, None);
        }
        let place = first.map_or(Value::Null, |t| {
            json!(Title::usual_position(t.kind, t.align()))
        });
        s.usual("position", "Position", &percents, place, |t| {
            json!(t.position)
        });
        s.zooms(&percent, |t| t.zoom);
        s.usual("zoom_link", "Zoom Link", &on_off, json!(true), |t| {
            json!(t.zoom_link)
        });
        s.usual("rotation", "Rotation", &degrees, json!(0.0), |t| {
            json!(t.rotation)
        });
        s.told("look", "Look", &text);
        s.f.text()
    }

    pub(super) fn cue_set(&self, sheet_id: &SheetId) -> String {
        let p = self.params;
        let cue = self.project.and_then(|pr| {
            let r = p["cue"].as_str()?.parse().ok()?;
            let id = crate::editor::resolve_cue(pr, sheet_id, &r, self.playhead).ok()?;
            pr.cue(sheet_id, id)
        });
        let fields = Fields::new(
            format!("Subtitle {}", self.cues(sheet_id, "cue")),
            "Subtitle",
        );
        let mut s = Set::new(fields, cue.into_iter().collect(), p);
        if s.put("text", "Text", &text, |c| json!(c.text)) {
            s.f.naming();
        }
        let tc = self.tc();
        for key in ["start", "end"] {
            if !p[key].is_null() {
                let name = title_case(key);
                let at = self.frame_at(sheet_id, key);
                s.add(name, &at, &tc, Value::Null, |c| {
                    json!(if key == "start" { c.start } else { c.end() })
                });
            }
        }
        s.put("place", "Place", &word, |c| json!(c.place));
        if s.put("words", "Word Times", &raw, |c| json!(c.words)) {
            s.f.quiet();
        }
        let speaker = |v: &Value| match (v.as_str(), self.project) {
            (Some(name), Some(pr)) => pr.speakers.name(name),
            _ => raw(v),
        };
        s.put("speaker", "Speaker", &speaker, |c| json!(c.speaker));
        s.put("color", "Color", &raw, |c| json!(c.color));
        s.f.text()
    }

    pub(super) fn picture_set(&self, sheet_id: &SheetId) -> String {
        let p = self.params;
        let pictures: Vec<Picture> = self
            .clip_list(sheet_id, "clips")
            .iter()
            .map(|c| c.picture.as_deref().cloned().unwrap_or_default())
            .collect();
        let (w, h) = self.project.map_or((1920.0, 1080.0), |pr| {
            (f64::from(pr.width()), f64::from(pr.height()))
        });
        let mut s = Set::new(
            Fields::new(self.clips(sheet_id, "clips"), "Clip"),
            pictures.iter().collect(),
            p,
        );
        if let Some(at) = p["position"].as_array() {
            let x = |v: f64| (v - 0.5) * w;
            let y = |v: f64| (0.5 - v) * h;
            let new_x = json!(at.first().and_then(Value::as_f64).map(x));
            let new_y = json!(at.get(1).and_then(Value::as_f64).map(y));
            s.add("Position X", &new_x, &number, json!(0.0), |q| {
                json!(q.position.map(|[a, _]| x(a)))
            });
            s.add("Position Y", &new_y, &number, json!(0.0), |q| {
                json!(q.position.map(|[_, b]| y(b)))
            });
        }
        s.zooms(&number, |q| q.zoom);
        s.usual("zoom_link", "Zoom Link", &on_off, json!(true), |q| {
            json!(q.zoom_link)
        });
        s.usual("rotation", "Rotation", &degrees, json!(0.0), |q| {
            json!(q.rotation)
        });
        s.usual("anchor", "Anchor", &percents, json!(Picture::MIDDLE), |q| {
            json!(q.anchor)
        });
        s.usual("pitch", "Pitch", &number, json!(0.0), |q| json!(q.pitch));
        s.usual("yaw", "Yaw", &number, json!(0.0), |q| json!(q.yaw));
        s.put("flip_horizontal", "Flip Horizontal", &raw, |q| {
            json!(q.flip_horizontal)
        });
        s.put("flip_vertical", "Flip Vertical", &raw, |q| {
            json!(q.flip_vertical)
        });
        s.put("transform_off", "Transform Off", &raw, |q| {
            json!(q.transform_off)
        });
        s.put("crop_off", "Crop Off", &raw, |q| json!(q.crop_off));
        s.put("crop_left", "Crop Left", &percent, |q| json!(q.crop.left));
        s.put("crop_right", "Crop Right", &percent, |q| {
            json!(q.crop.right)
        });
        s.put("crop_top", "Crop Top", &percent, |q| json!(q.crop.top));
        s.put("crop_bottom", "Crop Bottom", &percent, |q| {
            json!(q.crop.bottom)
        });
        s.usual("crop_softness", "Crop Softness", &number, json!(0.0), |q| {
            json!(q.crop_softness)
        });
        s.usual("distortion", "Distortion", &number, json!(0.0), |q| {
            json!(q.distortion)
        });
        s.put("lens_correction_off", "Lens Correction Off", &raw, |q| {
            json!(q.lens_correction_off)
        });
        s.usual(
            "composite_mode",
            "Composite Mode",
            &word,
            json!("normal"),
            |q| json!(q.composite_mode),
        );
        s.usual("opacity", "Opacity", &percent, json!(1.0), |q| {
            json!(q.opacity)
        });
        s.put("scaling", "Scaling", &scaling, |q| json!(q.scaling));
        s.put("resize_filter", "Resize Filter", &resize_filter, |q| {
            json!(q.resize_filter)
        });
        if let Some(zoom) = p.get("dynamic_zoom") {
            let on = json!(!zoom.is_null());
            s.add("Dynamic Zoom", &on, &raw, Value::Null, |q| {
                json!(q.dynamic_zoom.is_some())
            });
            let had = s.of.iter().all(|q| q.dynamic_zoom.is_some());
            let was = |q: &Picture| q.dynamic_zoom.unwrap_or_default();
            for side in ["start", "end"].into_iter().filter(|_| had) {
                let of = |z: DynamicZoom| if side == "start" { z.start } else { z.end };
                let label = title_case(side);
                if let Some(size) = zoom[side]["size"].as_f64() {
                    let new = json!(1.0 / size);
                    s.add(format!("{label} Zoom"), &new, &percent, Value::Null, |q| {
                        json!(1.0 / of(was(q)).size)
                    });
                }
                if zoom[side]["center"].is_array() {
                    let center = &zoom[side]["center"];
                    s.add(
                        format!("{label} Position"),
                        center,
                        &percents,
                        Value::Null,
                        |q| json!(of(was(q)).center),
                    );
                }
            }
            if had && !zoom["ease"].is_null() {
                s.add("Ease", &zoom["ease"], &ease, Value::Null, |q| {
                    json!(was(q).ease)
                });
            }
        }
        if let Some(st) = p.get("stabilization") {
            let of = |q: &Picture| q.stabilization.clone().unwrap_or_default().values;
            if !st["on"].is_null() {
                s.add("Stabilization", &st["on"], &raw, Value::Null, |q| {
                    json!(q.stabilization.as_ref().is_none_or(|x| !x.off))
                });
            }
            if !st["mode"].is_null() {
                s.add("Mode", &st["mode"], &word, Value::Null, |q| {
                    json!(of(q).mode)
                });
            }
            if !st["camera_lock"].is_null() {
                s.add("Camera Lock", &st["camera_lock"], &raw, Value::Null, |q| {
                    json!(of(q).camera_lock)
                });
            }
            if !st["zoom"].is_null() {
                s.add("Stabilization Zoom", &st["zoom"], &raw, Value::Null, |q| {
                    json!(of(q).zoom)
                });
            }
            for (key, label) in [
                ("cropping_ratio", "Cropping Ratio"),
                ("smooth", "Smooth"),
                ("strength", "Strength"),
            ] {
                if !st[key].is_null() {
                    s.add(label, &st[key], &number, Value::Null, |q| {
                        let v = of(q);
                        match key {
                            "cropping_ratio" => json!(v.cropping_ratio()),
                            "smooth" => json!(v.smooth()),
                            _ => json!(v.strength()),
                        }
                    });
                }
            }
        }
        s.f.text()
    }

    pub(super) fn track_set(&self, sheet_id: &SheetId) -> String {
        let p = self.params;
        let id = self.text("track");
        let old = self.project.and_then(|pr| {
            match (
                crate::editor::track_view(pr, sheet_id, &id),
                crate::editor::subtitle_view(pr, sheet_id, &id),
            ) {
                (Some(t), _) => Some(json!({
                    "locked": t.locked,
                    "muted": t.muted,
                    "solo": t.solo,
                    "solo_safe": t.solo_safe,
                    "volume_db": t.volume_db,
                    "voice_isolation": t.voice_isolation,
                    "dialogue_leveler": t.dialogue_leveler,
                    "video_enabled": t.video_enabled,
                    "name": t.name,
                    "duck": t.duck.as_ref().map(|d| pr.tracks(sheet_id).write_duck(d)),
                    "dynamics": t.dynamics.as_ref().map(|d| pr.tracks(sheet_id).write_dynamics(d)),
                    "equalizer": t.equalizer,
                    "pan": t.pan,
                    "pan_on": t.pan_on,
                    "format": t.format,
                    "outputs": t.outputs,
                    "sync_lock": t.sync_lock,
                    "auto_select": t.auto_select,
                    "color": lookup::track_color(t),
                    "position_lock": t.position_lock,
                    "effects_in": t.effects_in,
                    "effects_order": t.effects_order,
                    "trim_db": t.trim_db,
                    "polarity": t.polarity,
                    "inserts": t.inserts,
                    "automation_armed": t.automation_armed,
                    "monitor": t.monitor,
                    "adc": t.adc,
                })),
                (None, Some(t)) => Some(json!({
                    "locked": t.locked,
                    "name": t.name,
                    "shown": t.shown,
                    "destination": t.destination,
                    "language": t.language,
                    "style": t.style,
                })),
                _ => None,
            }
        });
        let mut s = Set::new(Fields::new(id.clone(), "Track"), old.iter().collect(), p);
        s.put("locked", "Lock", &raw, |t| t["locked"].clone());
        s.put("position_lock", "Position Lock", &raw, |t| {
            t["position_lock"].clone()
        });
        s.put("sync_lock", "Sync Lock", &raw, |t| t["sync_lock"].clone());
        s.put("auto_select", "Auto Select", &raw, |t| {
            t["auto_select"].clone()
        });
        let usual = self
            .project
            .and_then(|pr| crate::editor::track_view(pr, sheet_id, &id))
            .map_or(Value::Null, |t| json!(lookup::usual_track_color(t.kind)));
        s.usual("color", "Color", &raw, usual, |t| t["color"].clone());
        s.put("muted", "Mute", &raw, |t| t["muted"].clone());
        s.put("solo", "Solo", &raw, |t| t["solo"].clone());
        s.put("solo_safe", "Solo Safe", &raw, |t| t["solo_safe"].clone());
        s.put("volume_db", "Volume", &decibels, |t| t["volume_db"].clone());
        s.put("voice_isolation", "Voice Isolation Amount", &number, |t| {
            t["voice_isolation"]["amount"].clone()
        });
        s.put("voice_isolation_on", "Voice Isolation", &raw, |t| {
            t["voice_isolation"]["on"].clone()
        });
        s.put("video_enabled", "Video", &raw, |t| {
            t["video_enabled"].clone()
        });
        s.put("dialogue_leveler", "Dialogue Leveler", &raw, |t| {
            t["dialogue_leveler"].clone()
        });
        s.put("dynamics", "Dynamics", &raw, |t| t["dynamics"].clone());
        s.put("equalizer", "Equalizer", &raw, |t| t["equalizer"].clone());
        s.put("pan", "Pan", &number, |t| t["pan"].clone());
        s.put("pan_on", "Pan On", &raw, |t| t["pan_on"].clone());
        s.put("format", "Track Type", &raw, |t| t["format"].clone());
        s.put("outputs", "Bus Outputs", &raw, |t| t["outputs"].clone());
        s.put("effects_in", "Effects In", &raw, |t| {
            t["effects_in"].clone()
        });
        s.put("effects_order", "Effects Order", &raw, |t| {
            t["effects_order"].clone()
        });
        s.put("trim_db", "Trim", &decibels, |t| t["trim_db"].clone());
        s.put("polarity", "Polarity", &raw, |t| t["polarity"].clone());
        s.put("inserts", "Effects", &effect_names, |t| {
            t["inserts"].clone()
        });
        s.put("automation_armed", "Automation Arm", &raw, |t| {
            t["automation_armed"].clone()
        });
        s.put("monitor", "Monitor", &raw, |t| t["monitor"].clone());
        s.put("adc", "ADC", &raw, |t| t["adc"].clone());
        s.put("shown", "Show", &raw, |t| t["shown"].clone());
        s.put("destination", "Destination", &raw, |t| {
            t["destination"].clone()
        });
        if let Some(duck) = p.get("duck") {
            let before = s.olds(|t| t["duck"].clone());
            ducking(&mut s.f, &before, duck);
        }
        s.put("name", "Name", &text, |t| t["name"].clone());
        s.put("language", "Language", &raw, |t| t["language"].clone());
        if p["style"].is_object() {
            let size = SubtitleStyle::default().text_fraction();
            let before = s.olds(|t| t["style"].clone());
            let frame = self.project.map_or([1920.0, 1080.0], |pr| {
                [f64::from(pr.width()), f64::from(pr.height())]
            });
            style(&mut s.f, &before, &p["style"], size, Some(frame));
        }
        s.told("look", "Look", &text);
        s.f.text()
    }

    pub(super) fn bus_set(&self) -> String {
        let id = self.text("bus");
        let old = self.project.and_then(|pr| {
            let buses = pr.buses();
            let b = buses.iter().find(|b| b.id.to_string() == id)?;
            Some(json!({
                "name": b.name,
                "format": b.format,
                "volume_db": b.volume_db,
                "muted": b.muted,
                "outputs": b.outputs,
                "pan": b.pan,
                "effects_in": b.effects_in,
                "effects_order": b.effects_order,
                "inserts": b.inserts,
                "dynamics": b.dynamics.as_ref().map(|d| pr.tracks(&pr.open_sheet()).write_dynamics(d)),
            }))
        });
        let mut s = Set::new(Fields::new(id, "Bus"), old.iter().collect(), self.params);
        s.put("name", "Name", &text, |b| b["name"].clone());
        s.put("format", "Format", &raw, |b| b["format"].clone());
        s.put("volume_db", "Volume", &decibels, |b| b["volume_db"].clone());
        s.put("muted", "Mute", &raw, |b| b["muted"].clone());
        s.put("outputs", "Bus Outputs", &raw, |b| b["outputs"].clone());
        s.put("pan", "Pan", &number, |b| b["pan"].clone());
        s.put("effects_in", "Effects In", &raw, |b| {
            b["effects_in"].clone()
        });
        s.put("effects_order", "Effects Order", &raw, |b| {
            b["effects_order"].clone()
        });
        s.put("inserts", "Effects", &effect_names, |b| {
            b["inserts"].clone()
        });
        s.put("dynamics", "Dynamics", &raw, |b| b["dynamics"].clone());
        s.f.text()
    }

    pub(super) fn vca_set(&self) -> String {
        let id = self.text("vca");
        let old = self.project.and_then(|pr| {
            let v = pr.vcas().iter().find(|v| v.id.to_string() == id)?;
            Some(json!({
                "volume_db": v.volume_db,
                "muted": v.muted,
                "solo": v.solo,
                "automation_armed": v.automation_armed,
            }))
        });
        let mut s = Set::new(Fields::new(id, "VCA"), old.iter().collect(), self.params);
        s.put("volume_db", "Volume", &decibels, |v| v["volume_db"].clone());
        s.put("muted", "Mute", &raw, |v| v["muted"].clone());
        s.put("solo", "Solo", &raw, |v| v["solo"].clone());
        s.put("automation_armed", "Arm", &raw, |v| {
            v["automation_armed"].clone()
        });
        s.f.text()
    }

    pub(super) fn clip_set(&self, sheet_id: &SheetId) -> String {
        let clips = self.clip_list(sheet_id, "clips");
        let named =
            matches!(clips.as_slice(), [c] if c.name.as_deref().is_some_and(|n| !n.is_empty()));
        let mut s = Set::new(
            Fields::new(self.clips(sheet_id, "clips"), "Clip"),
            clips.iter().collect(),
            self.params,
        );
        let audio = |c: &Clip, get: fn(&vidcut_project::model::ClipAudio) -> Value| {
            c.audio.as_ref().map_or(Value::Null, get)
        };
        s.put("enabled", "Enabled", &raw, |c| json!(c.enabled));
        s.put("muted", "Mute", &raw, |c| audio(c, |a| json!(a.muted)));
        let at = self.frame(sheet_id, &self.params["at"]);
        s.put("gain_db", "Volume", &decibels, |c| match (&c.audio, at) {
            (Some(a), Some(t)) if a.is_keyed() => json!(c.gain_at(t as f64)),
            _ => audio(c, |a| json!(a.gain_db)),
        });
        if let Some(by) = self.params.get("gain_by").filter(|v| !v.is_null()) {
            s.f.shown("Volume Change", Vec::new(), Shown::of(decibels(by)));
        }
        s.put("pan", "Pan", &number, |c| match (&c.audio, at) {
            (Some(a), Some(t)) if a.is_pan_keyed() => json!(c.pan_at(t as f64)),
            _ => audio(c, |a| json!(a.pan)),
        });
        s.put("pan_on", "Pan On", &raw, |c| audio(c, |a| json!(a.pan_on)));
        s.put("equalizer", "Equalizer", &raw, |c| {
            audio(c, |a| json!(a.equalizer))
        });
        s.put("dialogue_leveler", "Dialogue Leveler", &raw, |c| {
            audio(c, |a| json!(a.dialogue_leveler))
        });
        s.put("compressor", "Compressor", &raw, |c| {
            audio(c, |a| json!(a.compressor))
        });
        s.put("noise_reduction", "Noise Reduction", &raw, |c| {
            audio(c, |a| json!(a.noise_reduction))
        });
        s.put("reverb", "Reverb", &raw, |c| audio(c, |a| json!(a.reverb)));
        s.put("fade_in", "Fade In", &raw, |c| {
            audio(c, |a| json!(a.fade_in))
        });
        s.put("fade_out", "Fade Out", &raw, |c| {
            audio(c, |a| json!(a.fade_out))
        });
        if s.put("name", "Name", &text, |c| json!(c.name)) && named {
            s.f.naming();
        }
        s.put("color", "Color", &raw, |c| json!(c.color));
        s.put("voice_isolation", "Voice Isolation Amount", &number, |c| {
            audio(c, |a| json!(a.voice_isolation.map(|v| v.amount)))
        });
        s.put("voice_isolation_on", "Voice Isolation", &raw, |c| {
            audio(c, |a| json!(a.voice_isolation.map(|v| v.on)))
        });
        s.put("retime", "Retime Process", &retime, |c| json!(c.retime));
        s.put("render_cache", "Render Cache", &word, |c| {
            json!(c.render_cache)
        });
        let project = self.project;
        s.put("channel", "Audio Channel", &number, |c| {
            let m = project.and_then(|p| p.clip_media(c));
            match (m, &c.audio) {
                (Some(m), Some(a)) => match m.info.heard(a).as_slice() {
                    [ch] => json!(m.info.embedded(a.stream, *ch)),
                    _ => Value::Null,
                },
                _ => Value::Null,
            }
        });
        s.f.text()
    }

    pub(super) fn media_set(&self) -> String {
        let media = match self.project {
            Some(pr) => self
                .list("media")
                .iter()
                .filter_map(|id| super::media_named(pr, id))
                .collect(),
            None => Vec::new(),
        };
        let mut s = Set::new(
            Fields::new(self.media("media"), "Media"),
            media,
            self.params,
        );
        s.put("color", "Color", &raw, |m| json!(m.color));
        s.put("camera", "Camera", &text, |m| json!(m.camera));
        s.put("reel", "Reel Name", &text, |m| json!(m.reel));
        s.put("created", "Date Created", &text, |m| json!(m.created));
        s.put("scene", "Scene", &text, |m| json!(m.scene));
        s.put("shot", "Shot", &text, |m| json!(m.shot));
        s.put("take", "Take", &text, |m| json!(m.take));
        s.put("comment", "Comment", &text, |m| json!(m.comment));
        s.put("color_space", "Color Space", &color_space, |m| {
            json!(m.color_space)
        });
        s.put("input_lut", "Input LUT", &text, |m| json!(m.input_lut));
        s.put("alpha_mode", "Alpha Mode", &word, |m| json!(m.alpha_mode));
        s.put("upscale", "Upscale", &on_off, |m| json!(m.upscale.on));
        s.put("sharpness", "Sharpness", &word, |m| {
            json!(m.upscale.sharpness)
        });
        s.put("upscaler", "Upscaler", &upscaler, |m| {
            json!(m.upscale.upscaler)
        });
        s.f.text()
    }

    pub(super) fn speaker_set(&self) -> String {
        let person = self.text("person");
        let speakers: Vec<_> = self.project.map(|pr| &pr.speakers).into_iter().collect();
        let thing = speakers.first().map_or(person.clone(), |s| s.name(&person));
        let named = speakers.iter().any(|s| s.names.contains_key(&person));
        let mut s = Set::new(Fields::new(thing, "Speaker"), speakers, self.params);
        if s.put("name", "Name", &text, |x| json!(x.names.get(&person))) && named {
            s.f.naming();
        }
        s.put("color", "Color", &raw, |x| json!(x.colors.get(&person)));
        s.f.text()
    }

    pub(super) fn marker_set(&self, sheet_id: &SheetId) -> String {
        let given = self.text("marker");
        let found = self.project.and_then(|pr| {
            pr.markers(sheet_id)
                .iter()
                .chain(pr.media.iter().flat_map(|m| &m.markers))
                .chain((pr.tracks(sheet_id).every_clip()).flat_map(|c| &c.clip.markers))
                .find(|k| k.id.to_string() == given)
                .map(|m| (pr, m))
        });
        let id = found.map(|(_, m)| m.id);
        let media = self.marker_media(&given);
        let clip_at = self.project.and_then(|pr| {
            pr.tracks(sheet_id)
                .iter()
                .flat_map(|t| t.every_clip())
                .find_map(|c| {
                    lookup::clip_markers::placed(pr, c)
                        .find(|(k, _)| Some(k.id) == id)
                        .map(|(_, on)| on.start)
                })
        });
        let at = |pr: &Project, n: i64| match (media, clip_at) {
            (Some(media), _) => pr.clip_timecode(media, n),
            (None, Some(tl_at)) => pr.timecode(tl_at),
            (None, None) => pr.timecode(n),
        };
        let thing = found.map_or_else(
            || format!("Marker {given}"),
            |(pr, m)| format!("Marker at {}", at(pr, m.at)),
        );
        let markers = found.map(|(_, m)| m).into_iter().collect();
        let mut s = Set::new(Fields::new(thing, "Marker"), markers, self.params);
        s.put("name", "Name", &text, |m| json!(m.name));
        s.put("color", "Color", &raw, |m| json!(m.color));
        s.put("note", "Note", &text, |m| json!(m.note));
        s.put("keywords", "Keywords", &words, |m| json!(m.keywords));
        if !self.params["duration"].is_null() {
            let length = |v: &Value| match (v.as_i64(), self.project, media) {
                (Some(n), Some(pr), Some(media)) => pr.clip_timecode(media, n),
                (Some(n), Some(pr), None) => pr.length_timecode(n),
                _ => raw(v),
            };
            let new = match (&self.params["duration"], self.project) {
                (Value::String(t), Some(pr)) => TimeSpec::parse(t)
                    .ok()
                    .and_then(|t| match media {
                        Some(media) => crate::editor::media_context(pr, media, None)
                            .duration(&t)
                            .ok(),
                        None => pr.time_context(sheet_id, None).duration(&t).ok(),
                    })
                    .map_or_else(|| json!(t), |n| json!(n)),
                (v, _) => v.clone(),
            };
            s.add("Duration", &new, &length, Value::Null, |m| {
                json!(m.duration)
            });
        }
        s.f.text()
    }

    pub(super) fn project_set(&self) -> String {
        let p = self.params;
        let settings: Vec<_> = self.project.map(|pr| &pr.settings).into_iter().collect();
        let first = settings.first().copied();
        let mut s = Set::new(Fields::new("Project", "Project"), settings, p);
        s.put("fps", "Frame Rate", &rate, |x| json!(x.fps));
        if !p["width"].is_null() || !p["height"].is_null() {
            let side = |key: &str, old: Option<u32>| match (&p[key], old) {
                (Value::Null, Some(n)) => json!(n),
                (v, _) => v.clone(),
            };
            let size = json!([
                side("width", first.map(|x| x.width)),
                side("height", first.map(|x| x.height))
            ]);
            let show = |v: &Value| match v.as_array().map(Vec::as_slice) {
                Some([w, h]) => format!("{}\u{d7}{}", raw(w), raw(h)),
                _ => raw(v),
            };
            s.add("Size", &size, &show, Value::Null, |x| {
                json!([x.width, x.height])
            });
        }
        let hz = |v: &Value| format!("{} Hz", raw(v));
        s.put("sample_rate", "Sample Rate", &hz, |x| json!(x.sample_rate));
        s.put("channels", "Channels", &raw, |x| json!(x.channels));
        s.put("ripple_on", "Ripple", &raw, |x| json!(x.ripple_on));
        s.put("position_lock", "Position Lock", &raw, |x| {
            json!(x.position_lock)
        });
        s.put(
            "automation_follows_edit",
            "Automation Follows Edit",
            &raw,
            |x| json!(x.automation_follows_edit),
        );
        s.put("automation_mode", "Automation Mode", &word, |x| {
            json!(x.automation_mode)
        });
        s.put("automation_touch", "Touch", &word, |x| {
            json!(x.automation_touch)
        });
        s.put("automation_on_stop", "On Stop", &word, |x| {
            json!(x.automation_on_stop)
        });
        s.put("automation_enables", "Enables", &words, |x| {
            json!(x.automation_enables)
        });
        s.put("drop_frame", "Drop Frame", &raw, |x| json!(x.drop_frame));
        s.put("use_proxies", "Proxies", &raw, |x| json!(x.use_proxies));
        let colors = |v: &Value| match v.as_str() {
            Some("auto") => "Auto".to_string(),
            Some("same_as_timeline") => "Same as Timeline".to_string(),
            Some("sdr") => "SDR".to_string(),
            Some("p3_d65") => "P3-D65".to_string(),
            Some("p3_d65_gamma24") => "P3-D65 Gamma 2.4".to_string(),
            Some("p3_dci") => "P3-DCI".to_string(),
            Some("p3_d60") => "P3-D60".to_string(),
            Some("rec2020") => "Rec.2020 SDR".to_string(),
            Some("pq") => "HDR PQ".to_string(),
            Some("hlg") => "HDR HLG".to_string(),
            Some("davinci_wide_gamut") => "DaVinci Wide Gamut".to_string(),
            _ => raw(v),
        };
        s.put("timeline_colors", "Timeline Color Space", &colors, |x| {
            json!(x.timeline_colors)
        });
        s.put("output_colors", "Output Color Space", &colors, |x| {
            json!(x.output_colors)
        });
        s.put("retime", "Retime Process", &retime, |x| json!(x.retime));
        s.put("scaling", "Mismatched Resolution Files", &scaling, |x| {
            json!(x.scaling)
        });
        s.put("resize_filter", "Resize Filter", &resize_filter, |x| {
            json!(x.resize_filter)
        });
        s.put("upscaler", "Upscaler", &upscaler, |x| json!(x.upscaler));
        s.put("render_cache", "Render Cache", &word, |x| {
            json!(x.render_cache)
        });
        s.put("input_lut", "Input LUT", &text, |x| json!(x.input_lut));
        s.put("output_lut", "Output LUT", &text, |x| json!(x.output_lut));
        s.put("video_monitor_lut", "Video Monitor LUT", &text, |x| {
            json!(x.video_monitor_lut)
        });
        let monitor = |(lut, follows): (&str, &str)| match (&p[lut], &p[follows]) {
            (_, Value::Bool(true)) => json!(vidcut_project::model::MonitorLut::VideoMonitor),
            (Value::String(path), _) if path.is_empty() => {
                json!(vidcut_project::model::MonitorLut::None)
            }
            (Value::String(path), _) => json!(vidcut_project::model::MonitorLut::File(path.into())),
            _ => Value::Null,
        };
        let show = |v: &Value| match serde_json::from_value(v.clone()) {
            Ok(vidcut_project::model::MonitorLut::VideoMonitor) => "Video Monitor LUT".to_string(),
            Ok(vidcut_project::model::MonitorLut::None) => "none".to_string(),
            Ok(vidcut_project::model::MonitorLut::File(path)) => text(&json!(path)),
            Err(_) => raw(v),
        };
        let viewer = monitor(("color_viewer_lut", "color_viewer_follows"));
        if !viewer.is_null() {
            s.add("Color Viewer LUT", &viewer, &show, Value::Null, |x| {
                json!(x.color_viewer_lut)
            });
        }
        let scopes = monitor(("scopes_lut", "scopes_follow"));
        if !scopes.is_null() {
            s.add("Scopes LUT", &scopes, &show, Value::Null, |x| {
                json!(x.scopes_lut)
            });
        }
        let list = |v: &Value| match v.as_array().map(Vec::len) {
            Some(n) => Shown {
                text: if n == 1 {
                    "1 word".into()
                } else {
                    format!("{n} words")
                },
                value: v.to_string(),
            },
            None => Shown::of("usual"),
        };
        for (language, words) in p["fillers"].as_object().into_iter().flatten() {
            let language = language.trim().to_lowercase();
            let old = s
                .olds(|x| json!(x.fillers.get(&language)))
                .iter()
                .map(list)
                .collect();
            s.f.shown(format!("Filler Words ({language})"), old, list(words));
        }
        if !p["camera_raw"].is_null() {
            s.f.shown("Camera Raw", Vec::new(), Shown::of("updated"));
        }
        s.put(
            "use_labels_on_still_export",
            "Use Labels on Still Export",
            &raw,
            |x| json!(x.use_labels_on_still_export),
        );
        s.f.text()
    }

    pub(super) fn marks_set(
        &self,
        sheet_id: &SheetId,
        thing: String,
        marks: Option<&Marks>,
        media: Option<&Media>,
    ) -> String {
        let mut f = Fields::new(thing, "Marks");
        for (key, name) in [("in", "In"), ("out", "Out")] {
            if self.params[key].is_null() {
                continue;
            }
            let old = marks
                .zip(self.project)
                .map(|(m, pr)| {
                    let at = if key == "in" { m.mark_in } else { m.mark_out };
                    at.map_or_else(
                        || Shown::of("none"),
                        |n| match media {
                            Some(media) => Shown::of(pr.clip_timecode(media, n)),
                            None => Shown::of(pr.timecode(n)),
                        },
                    )
                })
                .into_iter()
                .collect();
            f.shown(name, old, Shown::of(self.on_media(sheet_id, media, key)));
        }
        if !self.params["duration"].is_null() {
            f.shown(
                "Duration",
                Vec::new(),
                Shown::of(self.marked_duration(sheet_id, media)),
            );
        }
        f.text()
    }
}

fn ducking(f: &mut Fields, before: &[Value], duck: &Value) {
    let was_on = |d: &Value| d.is_object() && d["on"].as_bool() != Some(false);
    let old: Vec<Value> = before.iter().map(|d| json!(was_on(d))).collect();
    let now = match duck {
        Value::Object(_) => duck["on"]
            .as_bool()
            .unwrap_or_else(|| before.first().is_none_or(|d| d.is_null() || was_on(d))),
        _ => false,
    };
    f.put("Ducking", &old, &json!(now), &raw, &Value::Null);
    if !duck.is_object() {
        return;
    }
    let names = |a: &[Value]| match a {
        [] => Shown::of("none"),
        a => Shown::of(a.iter().map(raw).collect::<Vec<_>>().join(", ")),
    };
    let new = match duck["sources"].as_array() {
        Some(a) => Some(names(a)),
        None => (duck["all_other_tracks"] == true).then(|| Shown::of("all other tracks")),
    };
    if let Some(new) = new {
        let old = before
            .iter()
            .map(|d| {
                d["sources"]
                    .as_array()
                    .map_or_else(|| Shown::of("usual"), |a| names(a))
            })
            .collect();
        f.shown("Sources", old, new);
    }
    let fields: [(&str, &str, Show, Value); 7] = [
        ("amount_db", "Duck Amount", &level, json!(AMOUNT_DB)),
        ("lookahead_ms", "Lookahead", &ms, json!(LOOKAHEAD_MS)),
        ("rise_ms", "Rise Time", &ms, json!(RISE_MS)),
        ("hold_ms", "Hold", &ms, json!(HOLD_MS)),
        ("recovery_ms", "Recovery Time", &ms, json!(RECOVERY_MS)),
        ("detect", "Detect", &word, json!("speech")),
        ("threshold_db", "Threshold", &level, json!(THRESHOLD_DB)),
    ];
    for (key, name, show, usual) in fields {
        if !duck[key].is_null() {
            let old: Vec<Value> = before.iter().map(|d| d[key].clone()).collect();
            f.put(name, &old, &duck[key], show, &usual);
        }
    }
}

pub(super) fn source_media<'a>(
    project: Option<&'a Project>,
    media: &[String],
) -> Option<&'a Media> {
    let [id] = media else {
        return None;
    };
    super::media_named(project?, id)
}
