use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use super::Words;
use vidcut_commands::{
    AnyTrackRef, ClipRef, CueRef, OneOrMany, PictureChange, ProjectSet, TitlesChange, TrackOrBusRef,
};
use vidcut_project::duck::{AMOUNT_DB, HOLD_MS, LOOKAHEAD_MS, RECOVERY_MS, RISE_MS, THRESHOLD_DB};
use vidcut_project::lookup;
use vidcut_project::model::{
    AlphaMode, BusId, ClipCache, ClipRetime, ColorSpace, CompositeMode, DynamicZoom, Ease,
    EffectsOrder, Insert, MarkerId, Marks, Media, MediaId, MediaUpscaler, MonitorLut, OutputColors,
    Picture, Place, Project, ProjectRetime, ProjectUpscaler, RenderCache, ResizeFilter, Scaling,
    Sharpness, SheetId, SubtitleOutline, SubtitleStyle, TimelineColors, Title, TitleAlign,
    TitleAnchor, TitleKind, TitleShadow, TitleStyle, TrackFormat, TrackView, VcaId,
};
use vidcut_project::sound_sets::{DuckSet, TrackDynamicsSet};
use vidcut_project::time::{DurationSpec, Rational, TimeSpec};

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

    fn usual() -> Self {
        Self::of("usual")
    }

    fn usual_as(usual: impl Into<String>) -> Self {
        Self {
            text: "usual".into(),
            value: usual.into(),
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
}

impl<'a, T> Set<'a, T> {
    fn new(f: Fields, of: Vec<&'a T>) -> Self {
        Self { f, of }
    }

    fn put_with<V>(
        &mut self,
        name: impl Into<String>,
        new: Option<V>,
        usual: Option<V>,
        show: impl Fn(V) -> String,
        cleared: impl Fn(&V) -> bool,
        old: impl Fn(&T) -> Option<V>,
    ) -> bool {
        let Some(new) = new else {
            return false;
        };
        let usual_str = usual.map(&show);
        let to_shown = |v: Option<V>| match v {
            Some(x) if !cleared(&x) => Shown::of(show(x)),
            _ => match &usual_str {
                Some(u) => Shown::usual_as(u.clone()),
                None => Shown::usual(),
            },
        };
        let olds = self.of.iter().map(|x| to_shown(old(x))).collect();
        self.f.shown(name, olds, to_shown(Some(new)));
        true
    }

    fn put_val<V: Copy>(
        &mut self,
        name: impl Into<String>,
        new: Option<V>,
        show: impl Fn(V) -> String,
        old: impl Fn(&T) -> Option<V>,
    ) -> bool {
        self.put_with(name, new, None, show, |_| false, old)
    }

    fn put_usual<V: Copy>(
        &mut self,
        name: impl Into<String>,
        new: Option<V>,
        usual: Option<V>,
        show: impl Fn(V) -> String,
        old: impl Fn(&T) -> Option<V>,
    ) -> bool {
        self.put_with(name, new, usual, show, |_| false, old)
    }

    fn put_str(
        &mut self,
        name: impl Into<String>,
        new: Option<&str>,
        usual: Option<&str>,
        show: impl Fn(&str) -> String,
        old: impl Fn(&T) -> Option<&str>,
    ) -> bool {
        let Some(new) = new else {
            return false;
        };
        let usual_str = usual.map(&show);
        let to_shown = |v: Option<&str>| match v {
            Some(x) if !x.is_empty() => Shown::of(show(x)),
            _ => match &usual_str {
                Some(u) => Shown::usual_as(u.clone()),
                None => Shown::usual(),
            },
        };
        let olds = self.of.iter().map(|x| to_shown(old(x))).collect();
        self.f.shown(name, olds, to_shown(Some(new)));
        true
    }

    fn put_path(
        &mut self,
        name: impl Into<String>,
        new: Option<&std::path::Path>,
        show: impl Fn(&str) -> String,
        old: impl Fn(&T) -> Option<&std::path::Path>,
    ) -> bool {
        let Some(new) = new else {
            return false;
        };
        let new_s = new.to_string_lossy().into_owned();
        let to_shown = |v: Option<String>| match v {
            Some(x) if !x.is_empty() => Shown::of(show(&x)),
            _ => Shown::usual(),
        };
        let olds = self
            .of
            .iter()
            .map(|t| to_shown(old(t).map(|p| p.to_string_lossy().into_owned())))
            .collect();
        self.f.shown(name, olds, to_shown(Some(new_s)));
        true
    }

    fn put_bool(
        &mut self,
        name: impl Into<String>,
        new: Option<bool>,
        usual: Option<bool>,
        show: impl Fn(bool) -> String,
        old: impl Fn(&T) -> Option<bool>,
    ) -> bool {
        self.put_usual(name, new, usual, show, old)
    }

    fn put_slice<V>(
        &mut self,
        name: impl Into<String>,
        new: Option<&[V]>,
        usual: Option<&[V]>,
        show: impl Fn(&[V]) -> String,
        old: impl Fn(&T) -> Option<&[V]>,
    ) -> bool {
        let Some(new) = new else {
            return false;
        };
        let usual_str = usual.map(&show);
        let to_shown = |v: Option<&[V]>| match v {
            Some(x) if !x.is_empty() => Shown::of(show(x)),
            _ => match &usual_str {
                Some(u) => Shown::usual_as(u.clone()),
                None => Shown::usual(),
            },
        };
        let olds = self.of.iter().map(|x| to_shown(old(x))).collect();
        self.f.shown(name, olds, to_shown(Some(new)));
        true
    }

    fn put_serde<V: Serialize>(
        &mut self,
        name: impl Into<String>,
        new: Option<&V>,
        show: impl Fn(&Value) -> String,
        old: impl Fn(&T) -> Option<Value>,
    ) -> bool {
        let Some(new) = new else {
            return false;
        };
        let Ok(new_v) = serde_json::to_value(new) else {
            return false;
        };
        let to_shown = |v: Option<Value>| match v {
            Some(x) if !x.is_null() => Shown::of(show(&x)),
            _ => Shown::usual(),
        };
        let olds = self.of.iter().map(|x| to_shown(old(x))).collect();
        self.f.shown(name, olds, to_shown(Some(new_v)));
        true
    }

    fn zooms(
        &mut self,
        new: Option<&OneOrMany<f64>>,
        show: impl Fn(f64) -> String,
        zoom: impl Fn(&T) -> Option<[f64; 2]>,
    ) {
        let Some(new) = new else {
            return;
        };
        let [zx, zy] = match new {
            OneOrMany::One(x) => [Some(*x), Some(*x)],
            OneOrMany::Many(a) => [a.first().copied(), a.get(1).copied()],
        };
        let linked = zx == zy && self.of.iter().all(|q| zoom(q).is_none_or(|[a, b]| a == b));
        let show_opt = |v: Option<f64>| match v {
            Some(n) => Shown::of(show(n)),
            None => Shown::usual_as(show(1.0)),
        };
        if linked {
            let olds = self
                .of
                .iter()
                .map(|q| show_opt(zoom(q).map(|[a, _]| a)))
                .collect();
            self.f.shown("Zoom", olds, show_opt(zx));
        } else {
            let olds_x = self
                .of
                .iter()
                .map(|q| show_opt(zoom(q).map(|[a, _]| a)))
                .collect();
            self.f.shown("Zoom X", olds_x, show_opt(zx));
            let olds_y = self
                .of
                .iter()
                .map(|q| show_opt(zoom(q).map(|[_, b]| b)))
                .collect();
            self.f.shown("Zoom Y", olds_y, show_opt(zy));
        }
    }

    fn told_str(
        &mut self,
        name: impl Into<String>,
        new: Option<&str>,
        show: impl Fn(&str) -> String,
    ) {
        let Some(s) = new else {
            return;
        };
        let shown = if s.is_empty() {
            Shown::usual()
        } else {
            Shown::of(show(s))
        };
        self.f.shown(name, Vec::new(), shown);
    }
}

fn serde_str<T: Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(Value::String(s)) => s,
        Ok(other) => other.to_string(),
        Err(_) => String::new(),
    }
}

fn effect_names(inserts: &[Insert]) -> String {
    if inserts.is_empty() {
        return "none".into();
    }
    inserts
        .iter()
        .map(|i| match i {
            Insert::NoiseReduction(_) => "Noise Reduction",
            Insert::Reverb(_) => "Reverb",
            Insert::Plugin(_) => "Effect",
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn trim(n: f64) -> String {
    let s = format!("{n:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn raw_str(s: &str) -> String {
    s.to_string()
}

fn on(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

fn on_str(b: bool) -> String {
    on(b).into()
}

fn on_off_str(b: bool) -> String {
    if b { "On".into() } else { "Off".into() }
}

fn number(n: f64) -> String {
    trim(n)
}

fn percent(n: f64) -> String {
    format!("{}%", trim(n * 100.0))
}

fn numbers_slice(a: &[f64]) -> String {
    a.iter().map(|n| number(*n)).collect::<Vec<_>>().join(", ")
}

fn percents_slice(a: &[f64]) -> String {
    a.iter().map(|n| percent(*n)).collect::<Vec<_>>().join(", ")
}

fn degrees(n: f64) -> String {
    format!("{}\u{b0}", trim(n))
}

fn decibels(n: f64) -> String {
    db(n)
}

fn ms(n: f64) -> String {
    format!("{} ms", trim(n))
}

fn level(n: f64) -> String {
    format!("{} dB", trim(n))
}

fn word(s: &str) -> String {
    title_case(s)
}

fn words_slice(a: &[String]) -> String {
    if a.is_empty() {
        return "none".into();
    }
    a.iter()
        .map(|s| title_case(s))
        .collect::<Vec<_>>()
        .join(", ")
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

fn quote_text(s: &str) -> String {
    let plain = vidcut_project::cue_text::plain(s).replace('\n', " ");
    let short: String = plain.chars().take(24).collect();
    if short.len() < plain.len() {
        format!("\u{201c}{}\u{2026}\u{201d}", short.trim_end())
    } else {
        format!("\u{201c}{short}\u{201d}")
    }
}

fn ease_str(e: Ease) -> String {
    match e {
        Ease::EaseInOut => "Ease In and Out".into(),
        _ => word(&serde_str(&e)),
    }
}

fn upscaler_str(s: &str) -> String {
    match s {
        "project" => "Project Settings".into(),
        "macos" => "AI".into(),
        "ai_fast" => "AI Fast".into(),
        "ai_slow" => "AI Slow".into(),
        other => word(other),
    }
}

fn color_space_str(c: ColorSpace) -> String {
    match c {
        ColorSpace::Bt709 => "BT.709".into(),
        ColorSpace::Bt601 => "BT.601".into(),
        ColorSpace::Pq => "BT.2100 PQ".into(),
        ColorSpace::Hlg => "BT.2100 HLG".into(),
        ColorSpace::Tagged => word("tagged"),
    }
}

fn rate(r: Rational) -> String {
    r.decimal()
}

fn raw_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => on(*b).into(),
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), trim),
        other => other.to_string(),
    }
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

#[derive(Clone)]
enum StyleLeaf {
    Str(String),
    Bool(bool),
    Num(f64),
    Pair([f64; 2]),
}

fn push_outline(out: &mut BTreeMap<&'static str, StyleLeaf>, outline: &SubtitleOutline) {
    if let Some(c) = &outline.color {
        out.insert("outline.color", StyleLeaf::Str(c.clone()));
    }
    if let Some(s) = outline.size {
        out.insert("outline.size", StyleLeaf::Num(s));
    }
    if let Some(o) = outline.outside {
        out.insert("outline.outside", StyleLeaf::Bool(o));
    }
}

fn push_background(
    out: &mut BTreeMap<&'static str, StyleLeaf>,
    bg: &vidcut_project::model::SubtitleBackground,
) {
    out.insert("background.color", StyleLeaf::Str(bg.color.clone()));
    if let Some(o) = bg.opacity {
        out.insert("background.opacity", StyleLeaf::Num(o));
    }
    if let Some(o) = bg.off {
        out.insert("background.off", StyleLeaf::Bool(o));
    }
}

fn push_shadow(out: &mut BTreeMap<&'static str, StyleLeaf>, shadow: &TitleShadow) {
    out.insert("shadow", StyleLeaf::Bool(true));
    if let Some(c) = &shadow.color {
        out.insert("shadow.color", StyleLeaf::Str(c.clone()));
    }
    if let Some(o) = shadow.opacity {
        out.insert("shadow.opacity", StyleLeaf::Num(o));
    }
    if let Some(o) = shadow.offset {
        out.insert("shadow.offset", StyleLeaf::Pair(o));
    }
    if let Some(b) = shadow.blur {
        out.insert("shadow.blur", StyleLeaf::Num(b));
    }
    if let Some(o) = shadow.off {
        out.insert("shadow.off", StyleLeaf::Bool(o));
    }
}

fn title_style_leaves(st: &TitleStyle) -> BTreeMap<&'static str, StyleLeaf> {
    let mut out = BTreeMap::new();
    if let Some(f) = &st.font {
        out.insert("font", StyleLeaf::Str(f.clone()));
    }
    if let Some(s) = st.size {
        out.insert("size", StyleLeaf::Num(s));
    }
    if st.size_in_points {
        out.insert("size_in_points", StyleLeaf::Bool(true));
    }
    if let Some(l) = st.line_spacing {
        out.insert("line_spacing", StyleLeaf::Num(l));
    }
    if let Some(t) = st.tracking {
        out.insert("tracking", StyleLeaf::Num(t));
    }
    if let Some(c) = st.case {
        out.insert("case", StyleLeaf::Str(serde_str(&c)));
    }
    if let Some(c) = &st.color {
        out.insert("color", StyleLeaf::Str(c.clone()));
    }
    if let Some(o) = &st.outline {
        push_outline(&mut out, o);
    }
    if let Some(b) = &st.background {
        push_background(&mut out, b);
    }
    if let Some(sh) = &st.shape {
        out.insert("shape.size", StyleLeaf::Pair(sh.size));
        if let Some(c) = sh.center {
            out.insert("shape.center", StyleLeaf::Pair(c));
        }
        if let Some(c) = sh.corner {
            out.insert("shape.corner", StyleLeaf::Num(c));
        }
        if let Some(c) = &sh.outline_color {
            out.insert("shape.outline_color", StyleLeaf::Str(c.clone()));
        }
        if let Some(w) = sh.outline_width {
            out.insert("shape.outline_width", StyleLeaf::Num(f64::from(w)));
        }
    }
    if let Some(sh) = &st.shadow {
        push_shadow(&mut out, sh);
    }
    out
}

fn subtitle_style_leaves(st: &SubtitleStyle) -> BTreeMap<&'static str, StyleLeaf> {
    let mut out = BTreeMap::new();
    if let Some(f) = &st.font {
        out.insert("font", StyleLeaf::Str(f.clone()));
    }
    if let Some(s) = st.size {
        out.insert("size", StyleLeaf::Num(s));
    }
    if let Some(c) = &st.color {
        out.insert("color", StyleLeaf::Str(c.clone()));
    }
    if let Some(o) = &st.outline {
        push_outline(&mut out, o);
    }
    if let Some(b) = &st.background {
        push_background(&mut out, b);
    }
    if let Some(m) = st.margin {
        out.insert("margin", StyleLeaf::Num(m));
    }
    if let Some(b) = st.bold {
        out.insert("bold", StyleLeaf::Bool(b));
    }
    if let Some(c) = st.case {
        out.insert("case", StyleLeaf::Str(serde_str(&c)));
    }
    if let Some(sh) = &st.shadow {
        push_shadow(&mut out, sh);
    }
    if let Some(w) = &st.words {
        out.insert("words", StyleLeaf::Bool(true));
        if let Some(s) = w.show {
            out.insert("words.show", StyleLeaf::Str(serde_str(&s)));
        }
        if let Some(c) = &w.color {
            out.insert("words.color", StyleLeaf::Str(c.clone()));
        }
        if let Some(p) = w.pop {
            out.insert("words.pop", StyleLeaf::Num(p));
        }
    }
    if let Some(s) = st.speaker_color {
        out.insert("speaker_color", StyleLeaf::Str(serde_str(&s)));
    }
    if let Some(a) = st.align {
        out.insert("align", StyleLeaf::Str(serde_str(&a)));
    }
    if let Some(p) = st.position {
        out.insert("position", StyleLeaf::Pair(p));
    }
    if let Some(a) = st.anchor {
        out.insert("anchor", StyleLeaf::Str(serde_str(&a)));
    }
    out
}

const PRESENT: [&str; 2] = ["shadow", "words"];

fn style_leaves(
    f: &mut Fields,
    old: Vec<BTreeMap<&'static str, StyleLeaf>>,
    new: BTreeMap<&'static str, StyleLeaf>,
    size: f64,
    frame: Option<[f64; 2]>,
) {
    let pixels = |a: [f64; 2], up: bool| match frame {
        Some(side) => a
            .into_iter()
            .zip(side)
            .zip([false, up])
            .map(|((n, s), flip)| {
                if flip {
                    trim((1.0 - n) * s)
                } else {
                    trim(n * s)
                }
            })
            .collect::<Vec<_>>()
            .join(", "),
        None => percents_slice(&a),
    };
    let show_leaf = |key: &str, leaf: &StyleLeaf| -> String {
        let raw_leaf = |l: &StyleLeaf| match l {
            StyleLeaf::Str(s) => s.clone(),
            StyleLeaf::Bool(b) => on(*b).into(),
            StyleLeaf::Num(n) => trim(*n),
            StyleLeaf::Pair(a) => format!("[{},{}]", a[0], a[1]),
        };
        match key {
            "shadow.offset" => match leaf {
                StyleLeaf::Pair(a) => pixels(*a, false),
                other => raw_leaf(other),
            },
            "position" => match leaf {
                StyleLeaf::Pair(a) => pixels(*a, true),
                other => raw_leaf(other),
            },
            "size" | "background.opacity" | "shadow.opacity" | "margin" | "words.pop" => match leaf
            {
                StyleLeaf::Num(n) => percent(*n),
                other => raw_leaf(other),
            },
            "shape.center" => match leaf {
                StyleLeaf::Pair(a) => percents_slice(a),
                other => raw_leaf(other),
            },
            "shape.size" => match leaf {
                StyleLeaf::Pair(a) => numbers_slice(a),
                other => raw_leaf(other),
            },
            "outline.size"
            | "shadow.blur"
            | "line_spacing"
            | "tracking"
            | "shape.outline_width"
            | "shape.corner" => match leaf {
                StyleLeaf::Num(n) => number(*n),
                other => raw_leaf(other),
            },
            "case" | "words.show" | "speaker_color" | "anchor" => match leaf {
                StyleLeaf::Str(s) => word(s),
                other => raw_leaf(other),
            },
            _ => raw_leaf(leaf),
        }
    };
    let rank = |k: &str| STYLE.iter().position(|(key, _)| *key == k);
    let mut keys: Vec<&'static str> = new
        .keys()
        .copied()
        .chain(old.iter().flat_map(|m| m.keys().copied()))
        .collect();
    keys.sort_by(|a, b| (rank(a).is_none(), rank(a), a).cmp(&(rank(b).is_none(), rank(b), b)));
    keys.dedup();
    for key in keys {
        let name = rank(key).map_or_else(|| title_case(key), |i| STYLE[i].1.to_string());
        let usual = (key == "size").then(|| percent(size));
        let absent = PRESENT.contains(&key).then_some(StyleLeaf::Bool(false));
        let is_cleared = |l: &StyleLeaf| matches!(l, StyleLeaf::Str(s) if s.is_empty());
        let to_shown = |leaf: Option<StyleLeaf>| match leaf {
            Some(l) if !is_cleared(&l) => Shown::of(show_leaf(key, &l)),
            _ => match &usual {
                Some(u) => Shown::usual_as(u.clone()),
                None => Shown::usual(),
            },
        };
        let olds = old
            .iter()
            .map(|m| to_shown(m.get(key).cloned().or_else(|| absent.clone())))
            .collect();
        let now = to_shown(new.get(key).cloned().or(absent));
        f.shown(name, olds, now);
    }
}

pub(super) fn title_set(
    w: &Words<'_>,
    sheet_id: &SheetId,
    clip: &ClipRef,
    p: &TitlesChange,
) -> String {
    let clips = w.clip_list(sheet_id, std::slice::from_ref(clip));
    let unnamed = clips
        .iter()
        .all(|c| c.name.as_deref().is_none_or(str::is_empty));
    let titles: Vec<&Title> = clips.iter().filter_map(|c| c.title()).collect();
    let fields = Fields::new(
        format!("Title {}", w.clips(sheet_id, std::slice::from_ref(clip))),
        "Title",
    );
    let mut s = Set::new(fields, titles);
    if s.put_str("Text", p.text.as_deref(), None, quote_text, |t| {
        Some(t.text.as_str())
    }) && unnamed
    {
        s.f.naming();
    }
    s.put_val(
        "Kind",
        p.kind,
        |k: TitleKind| word(&serde_str(&k)),
        |t| Some(t.kind),
    );
    let first = s.of.first().copied();
    let align = first.map(Title::align);
    s.put_usual(
        "Align",
        p.align,
        align,
        |a: TitleAlign| word(&serde_str(&a)),
        |t| t.align,
    );
    let anchor = first
        .map(|t| Title::usual_anchor(t.kind, t.align(), vidcut_project::model::TitlePart::Lower));
    s.put_usual(
        "Anchor",
        p.anchor,
        anchor,
        |a: TitleAnchor| word(&serde_str(&a)),
        |t| t.anchor,
    );
    if let Some(st) = &p.style {
        let kind = first.map_or(TitleKind::Text, |t| t.kind);
        let size = Title::usual_size(kind, w.project.map_or(1080, |pr| pr.height()));
        let olds = s.of.iter().map(|t| title_style_leaves(&t.style)).collect();
        style_leaves(&mut s.f, olds, title_style_leaves(st), size, None);
    }
    let place = first.map(|t| Title::usual_position(t.kind, t.align()));
    s.put_slice(
        "Position",
        p.position.as_deref(),
        place.as_ref().map(|a| a.as_slice()),
        percents_slice,
        |t| t.position.as_ref().map(|a| a.as_slice()),
    );
    s.zooms(p.zoom.as_ref(), percent, |t| t.zoom);
    s.put_bool("Zoom Link", p.zoom_link, Some(true), on_off_str, |t| {
        t.zoom_link
    });
    s.put_usual("Rotation", p.rotation, Some(0.0), degrees, |t| t.rotation);
    s.told_str("Look", p.look.as_deref(), quote_text);
    s.f.text()
}

pub(crate) struct CueSet<'a> {
    pub(crate) cue: &'a CueRef,
    pub(crate) text: Option<&'a str>,
    pub(crate) start: Option<&'a TimeSpec>,
    pub(crate) end: Option<&'a TimeSpec>,
    pub(crate) place: Option<Place>,
    pub(crate) words: Option<&'a [i64]>,
    pub(crate) speaker: Option<&'a str>,
    pub(crate) color: Option<&'a str>,
}

pub(crate) fn cue_set(w: &Words<'_>, sheet_id: &SheetId, p: CueSet<'_>) -> String {
    let cue = w.project.and_then(|pr| {
        let id = crate::editor::resolve_cue(pr, sheet_id, p.cue, w.playhead).ok()?;
        pr.cue(sheet_id, id)
    });
    let fields = Fields::new(
        format!("Subtitle {}", w.cues(sheet_id, std::slice::from_ref(p.cue))),
        "Subtitle",
    );
    let mut s = Set::new(fields, cue.into_iter().collect());
    if s.put_str("Text", p.text, None, quote_text, |c| Some(c.text.as_str())) {
        s.f.naming();
    }
    for (name, spec, old_fn) in [
        (
            "Start",
            p.start,
            (|c: &vidcut_project::model::Cue| Some(c.start))
                as fn(&vidcut_project::model::Cue) -> Option<i64>,
        ),
        ("End", p.end, |c| Some(c.end())),
    ] {
        if let Some(spec) = spec {
            let new_shown = match w.frame_time(sheet_id, Some(spec)) {
                Some(n) => Shown::of(w.tc(n)),
                None => Shown::of(w.raw_tc(spec)),
            };
            let olds =
                s.of.iter()
                    .map(|c| match old_fn(c) {
                        Some(n) => Shown::of(w.tc(n)),
                        None => Shown::usual(),
                    })
                    .collect();
            s.f.shown(name, olds, new_shown);
        }
    }
    s.put_val(
        "Place",
        p.place,
        |pl: Place| match pl {
            Place::Top => "Top".into(),
            Place::Middle => "Middle".into(),
            Place::Bottom => "Bottom".into(),
        },
        |c| Some(c.place),
    );
    if let Some(words) = p.words {
        let fmt_words = |a: &[i64]| {
            format!(
                "[{}]",
                a.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
            )
        };
        let to_shown = |a: &[i64]| {
            if a.is_empty() {
                Shown::usual()
            } else {
                Shown::of(fmt_words(a))
            }
        };
        let old_shown = |c: &vidcut_project::model::Cue| {
            if c.words.is_empty() {
                Shown::usual()
            } else {
                Shown::of(serde_json::to_string(&c.words).unwrap_or_default())
            }
        };
        let olds = s.of.iter().map(|c| old_shown(c)).collect();
        s.f.shown("Word Times", olds, to_shown(words));
        s.f.quiet();
    }
    s.put_str(
        "Speaker",
        p.speaker,
        None,
        |name| {
            w.project
                .map_or_else(|| name.to_string(), |pr| pr.speakers.name(name))
        },
        |c| c.speaker.as_deref(),
    );
    s.put_str("Color", p.color, None, raw_str, |c| c.color.as_deref());
    s.f.text()
}

pub(super) fn picture_set(
    w: &Words<'_>,
    sheet_id: &SheetId,
    clips: &[ClipRef],
    p: &PictureChange,
) -> String {
    let pictures: Vec<Picture> = w
        .clip_list(sheet_id, clips)
        .iter()
        .map(|c| c.picture.as_deref().cloned().unwrap_or_default())
        .collect();
    let (width, height) = w.project.map_or((1920.0, 1080.0), |pr| {
        (f64::from(pr.width()), f64::from(pr.height()))
    });
    let mut s = Set::new(
        Fields::new(w.clips(sheet_id, clips), "Clip"),
        pictures.iter().collect(),
    );
    if let Some(at) = &p.position {
        let x = |v: f64| (v - 0.5) * width;
        let y = |v: f64| (0.5 - v) * height;
        let to_shown = |v: Option<f64>| match v {
            Some(n) => Shown::of(number(n)),
            None => Shown::usual_as(number(0.0)),
        };
        let olds_x =
            s.of.iter()
                .map(|q| to_shown(q.position.map(|[a, _]| x(a))))
                .collect();
        s.f.shown("Position X", olds_x, to_shown(at.first().copied().map(x)));
        let olds_y =
            s.of.iter()
                .map(|q| to_shown(q.position.map(|[_, b]| y(b))))
                .collect();
        s.f.shown("Position Y", olds_y, to_shown(at.get(1).copied().map(y)));
    }
    s.zooms(p.zoom.as_ref(), number, |q| q.zoom);
    s.put_bool("Zoom Link", p.zoom_link, Some(true), on_off_str, |q| {
        q.zoom_link
    });
    s.put_usual("Rotation", p.rotation, Some(0.0), degrees, |q| q.rotation);
    s.put_slice(
        "Anchor",
        p.anchor.as_deref(),
        Some(&Picture::MIDDLE),
        percents_slice,
        |q| q.anchor.as_ref().map(|a| a.as_slice()),
    );
    s.put_usual("Pitch", p.pitch, Some(0.0), number, |q| q.pitch);
    s.put_usual("Yaw", p.yaw, Some(0.0), number, |q| q.yaw);
    s.put_bool("Flip Horizontal", p.flip_horizontal, None, on_str, |q| {
        Some(q.flip_horizontal)
    });
    s.put_bool("Flip Vertical", p.flip_vertical, None, on_str, |q| {
        Some(q.flip_vertical)
    });
    s.put_bool("Transform Off", p.transform_off, None, on_str, |q| {
        Some(q.transform_off)
    });
    s.put_bool("Crop Off", p.crop_off, None, on_str, |q| Some(q.crop_off));
    s.put_val("Crop Left", p.crop_left, percent, |q| Some(q.crop.left));
    s.put_val("Crop Right", p.crop_right, percent, |q| Some(q.crop.right));
    s.put_val("Crop Top", p.crop_top, percent, |q| Some(q.crop.top));
    s.put_val("Crop Bottom", p.crop_bottom, percent, |q| {
        Some(q.crop.bottom)
    });
    s.put_usual("Crop Softness", p.crop_softness, Some(0.0), number, |q| {
        q.crop_softness
    });
    s.put_usual("Distortion", p.distortion, Some(0.0), number, |q| {
        q.distortion
    });
    s.put_bool(
        "Lens Correction Off",
        p.lens_correction_off,
        None,
        on_str,
        |q| Some(q.lens_correction_off),
    );
    s.put_usual(
        "Composite Mode",
        p.composite_mode,
        Some(CompositeMode::Normal),
        |m: CompositeMode| word(&serde_str(&m)),
        |q| q.composite_mode,
    );
    s.put_usual("Opacity", p.opacity, Some(1.0), percent, |q| q.opacity);
    s.put_val(
        "Scaling",
        p.scaling,
        |x| x.title().into(),
        |q| Some(q.scaling),
    );
    s.put_val(
        "Resize Filter",
        p.resize_filter,
        |x| x.title().into(),
        |q| Some(q.resize_filter),
    );
    if let Some(zoom) = &p.dynamic_zoom {
        let olds =
            s.of.iter()
                .map(|q| Shown::of(on(q.dynamic_zoom.is_some())))
                .collect();
        s.f.shown("Dynamic Zoom", olds, Shown::of(on(zoom.is_some())));
        if let Some(z) = zoom
            && s.of.iter().all(|q| q.dynamic_zoom.is_some())
        {
            let was = |q: &Picture| q.dynamic_zoom.unwrap_or_default();
            let zv = serde_json::to_value(z).unwrap_or_default();
            for (side, label, side_of) in [
                (
                    "start",
                    "Start",
                    (|d: DynamicZoom| d.start) as fn(DynamicZoom) -> vidcut_project::model::ZoomBox,
                ),
                ("end", "End", |d| d.end),
            ] {
                if let Some(size) = zv[side]["size"].as_f64() {
                    let olds =
                        s.of.iter()
                            .map(|q| Shown::of(percent(1.0 / side_of(was(q)).size)))
                            .collect();
                    s.f.shown(
                        format!("{label} Zoom"),
                        olds,
                        Shown::of(percent(1.0 / size)),
                    );
                }
                if let Some(center) = zv[side]["center"].as_array() {
                    let c: Vec<f64> = center.iter().filter_map(Value::as_f64).collect();
                    let olds =
                        s.of.iter()
                            .map(|q| Shown::of(percents_slice(&side_of(was(q)).center)))
                            .collect();
                    s.f.shown(
                        format!("{label} Position"),
                        olds,
                        Shown::of(percents_slice(&c)),
                    );
                }
            }
            if let Some(e) = z.ease {
                let olds =
                    s.of.iter()
                        .map(|q| Shown::of(ease_str(was(q).ease)))
                        .collect();
                s.f.shown("Ease", olds, Shown::of(ease_str(e)));
            }
        }
    }
    if let Some(st) = &p.stabilization {
        let of = |q: &Picture| q.stabilization.clone().unwrap_or_default().values;
        s.put_bool("Stabilization", st.on, None, on_str, |q| {
            Some(q.stabilization.as_ref().is_none_or(|x| !x.off))
        });
        s.put_val(
            "Mode",
            st.mode,
            |m| word(&serde_str(&m)),
            |q| Some(of(q).mode),
        );
        s.put_bool("Camera Lock", st.camera_lock, None, on_str, |q| {
            Some(of(q).camera_lock)
        });
        s.put_bool("Stabilization Zoom", st.zoom, None, on_str, |q| {
            Some(of(q).zoom)
        });
        s.put_val("Cropping Ratio", st.cropping_ratio, number, |q| {
            Some(of(q).cropping_ratio())
        });
        s.put_val("Smooth", st.smooth, number, |q| Some(of(q).smooth()));
        s.put_val("Strength", st.strength, number, |q| Some(of(q).strength()));
    }
    s.f.text()
}

pub(super) struct TrackSet<'a> {
    pub(super) track: &'a AnyTrackRef,
    pub(super) locked: Option<bool>,
    pub(super) position_lock: Option<bool>,
    pub(super) sync_lock: Option<bool>,
    pub(super) auto_select: Option<bool>,
    pub(super) color: Option<&'a str>,
    pub(super) muted: Option<bool>,
    pub(super) solo: Option<bool>,
    pub(super) solo_safe: Option<bool>,
    pub(super) volume_db: Option<f64>,
    pub(super) voice_isolation: Option<f64>,
    pub(super) voice_isolation_on: Option<bool>,
    pub(super) video_enabled: Option<bool>,
    pub(super) dialogue_leveler: &'a Option<Option<vidcut_project::sound_sets::DialogueLevelerSet>>,
    pub(super) dynamics: &'a Option<Option<Box<TrackDynamicsSet>>>,
    pub(super) equalizer: &'a Option<Option<vidcut_project::sound_sets::TrackEqualizerSet>>,
    pub(super) pan: Option<f64>,
    pub(super) pan_on: Option<bool>,
    pub(super) format: Option<TrackFormat>,
    pub(super) outputs: Option<&'a [BusId]>,
    pub(super) effects_in: Option<bool>,
    pub(super) effects_order: Option<EffectsOrder>,
    pub(super) trim_db: Option<f64>,
    pub(super) polarity: Option<bool>,
    pub(super) inserts: Option<&'a [Insert]>,
    pub(super) automation_armed: Option<bool>,
    pub(super) monitor: Option<bool>,
    pub(super) adc: Option<bool>,
    pub(super) shown: Option<bool>,
    pub(super) destination: Option<bool>,
    pub(super) duck: &'a Option<Option<DuckSet>>,
    pub(super) name: Option<&'a str>,
    pub(super) language: Option<&'a str>,
    pub(super) style: Option<&'a SubtitleStyle>,
    pub(super) look: Option<&'a str>,
}

enum OldTrack<'a> {
    Av(&'a Project, &'a SheetId, TrackView<'a>),
    Sub(&'a vidcut_project::model::SubtitleTrack),
}

impl<'a> OldTrack<'a> {
    fn as_av(&self) -> Option<(&'a Project, &'a SheetId, TrackView<'a>)> {
        match self {
            Self::Av(p, s, t) => Some((p, s, *t)),
            Self::Sub(_) => None,
        }
    }

    fn as_sub(&self) -> Option<&'a vidcut_project::model::SubtitleTrack> {
        match self {
            Self::Av(..) => None,
            Self::Sub(t) => Some(t),
        }
    }
}

pub(super) fn track_set(w: &Words<'_>, sheet_id: &SheetId, p: TrackSet<'_>) -> String {
    let old = w.project.and_then(|pr| match p.track {
        AnyTrackRef::Id(vidcut_project::model::AnyTrackId::Track(id)) => pr
            .tracks(sheet_id)
            .by_id(*id)
            .map(|t| OldTrack::Av(pr, sheet_id, t)),
        AnyTrackRef::Id(vidcut_project::model::AnyTrackId::Subtitle(id)) => pr
            .subtitles(sheet_id)
            .iter()
            .find(|t| t.id == *id)
            .map(OldTrack::Sub),
        AnyTrackRef::Slot(vidcut_project::model::AnyTrackSlot::Subtitle(slot)) => {
            pr.subtitles(sheet_id).get(slot.index()).map(OldTrack::Sub)
        }
        AnyTrackRef::Slot(vidcut_project::model::AnyTrackSlot::Track(slot)) => pr
            .tracks(sheet_id)
            .by_slot(*slot)
            .map(|t| OldTrack::Av(pr, sheet_id, t)),
        AnyTrackRef::Name(_) => None,
    });
    let place = w.any_track_name(sheet_id, p.track);
    let mut s = Set::new(Fields::new(place, "Track"), old.iter().collect());
    s.put_bool("Lock", p.locked, None, on_str, |t| match t {
        OldTrack::Av(_, _, a) => Some(a.locked),
        OldTrack::Sub(st) => Some(st.locked),
    });
    s.put_bool("Position Lock", p.position_lock, None, on_str, |t| {
        Some(t.as_av()?.2.position_lock)
    });
    s.put_bool("Sync Lock", p.sync_lock, None, on_str, |t| {
        Some(t.as_av()?.2.sync_lock)
    });
    s.put_bool("Auto Select", p.auto_select, None, on_str, |t| {
        Some(t.as_av()?.2.auto_select)
    });
    let usual = old
        .as_ref()
        .and_then(OldTrack::as_av)
        .map(|(_, _, t)| lookup::usual_track_color(t.kind));
    s.put_str("Color", p.color, usual, raw_str, |t| {
        Some(lookup::track_color(t.as_av()?.2))
    });
    s.put_bool("Mute", p.muted, None, on_str, |t| Some(t.as_av()?.2.muted));
    s.put_bool("Solo", p.solo, None, on_str, |t| Some(t.as_av()?.2.solo));
    s.put_bool("Solo Safe", p.solo_safe, None, on_str, |t| {
        Some(t.as_av()?.2.solo_safe)
    });
    s.put_val("Volume", p.volume_db, decibels, |t| {
        Some(t.as_av()?.2.volume_db)
    });
    s.put_val("Voice Isolation Amount", p.voice_isolation, number, |t| {
        Some(t.as_av()?.2.voice_isolation?.amount)
    });
    s.put_bool("Voice Isolation", p.voice_isolation_on, None, on_str, |t| {
        Some(t.as_av()?.2.voice_isolation?.on)
    });
    s.put_bool("Video", p.video_enabled, None, on_str, |t| {
        Some(t.as_av()?.2.video_enabled)
    });
    s.put_serde(
        "Dialogue Leveler",
        p.dialogue_leveler.as_ref().and_then(Option::as_ref),
        raw_value,
        |t| {
            t.as_av()?
                .2
                .dialogue_leveler
                .as_ref()
                .and_then(|v| serde_json::to_value(v).ok())
        },
    );
    let dyn_set = p.dynamics.as_ref().and_then(Option::as_deref).map(|d| {
        let mut copy = d.clone();
        if let Some(Some(src)) = copy.sidechain.as_mut().and_then(|c| c.source.as_mut()) {
            *src = TrackOrBusRef::Name(w.track_or_bus_name(sheet_id, src));
        }
        copy
    });
    s.put_serde("Dynamics", dyn_set.as_ref(), raw_value, |t| {
        let (pr, sh, tr) = t.as_av()?;
        tr.dynamics
            .as_ref()
            .map(|d| pr.tracks(sh).write_dynamics(d))
            .and_then(|d| serde_json::to_value(d).ok())
    });
    s.put_serde(
        "Equalizer",
        p.equalizer.as_ref().and_then(Option::as_ref),
        raw_value,
        |t| {
            t.as_av()?
                .2
                .equalizer
                .as_ref()
                .and_then(|v| serde_json::to_value(v).ok())
        },
    );
    s.put_val("Pan", p.pan, number, |t| Some(t.as_av()?.2.pan));
    s.put_bool("Pan On", p.pan_on, None, on_str, |t| {
        Some(t.as_av()?.2.pan_on)
    });
    s.put_val(
        "Track Type",
        p.format,
        |f| serde_str(&f),
        |t| Some(t.as_av()?.2.format),
    );
    s.put_slice(
        "Bus Outputs",
        p.outputs,
        None,
        |o| serde_json::to_string(o).unwrap_or_default(),
        |t| Some(t.as_av()?.2.head.outputs.as_slice()),
    );
    s.put_bool("Effects In", p.effects_in, None, on_str, |t| {
        Some(t.as_av()?.2.effects_in)
    });
    s.put_val(
        "Effects Order",
        p.effects_order,
        |o| serde_str(&o),
        |t| Some(t.as_av()?.2.effects_order),
    );
    s.put_val("Trim", p.trim_db, decibels, |t| Some(t.as_av()?.2.trim_db));
    s.put_bool("Polarity", p.polarity, None, on_str, |t| {
        Some(t.as_av()?.2.polarity)
    });
    s.put_slice("Effects", p.inserts, None, effect_names, |t| {
        Some(t.as_av()?.2.head.inserts.as_slice())
    });
    s.put_bool("Automation Arm", p.automation_armed, None, on_str, |t| {
        Some(t.as_av()?.2.automation_armed)
    });
    s.put_bool("Monitor", p.monitor, None, on_str, |t| {
        Some(t.as_av()?.2.monitor)
    });
    s.put_bool("ADC", p.adc, None, on_str, |t| Some(t.as_av()?.2.adc));
    s.put_bool("Show", p.shown, None, on_str, |t| Some(t.as_sub()?.shown));
    s.put_bool("Destination", p.destination, None, on_str, |t| {
        Some(t.as_sub()?.destination)
    });
    if let Some(duck) = p.duck {
        let before: Vec<Option<vidcut_project::model::Duck<String>>> =
            s.of.iter()
                .map(|t| {
                    let (pr, sh, tr) = t.as_av()?;
                    tr.duck.as_ref().map(|d| pr.tracks(sh).write_duck(d))
                })
                .collect();
        ducking(w, sheet_id, &mut s.f, &before, duck.as_ref());
    }
    s.put_str("Name", p.name, None, quote_text, |t| match t {
        OldTrack::Av(_, _, a) => a.name.as_deref(),
        OldTrack::Sub(st) => st.name.as_deref(),
    });
    s.put_str("Language", p.language, None, raw_str, |t| {
        t.as_sub()?.language.as_deref()
    });
    if let Some(st) = p.style {
        let size = SubtitleStyle::default().text_fraction();
        let before: Vec<_> =
            s.of.iter()
                .map(|t| match t.as_sub() {
                    Some(sub) => subtitle_style_leaves(&sub.style),
                    None => BTreeMap::new(),
                })
                .collect();
        let frame = w.project.map_or([1920.0, 1080.0], |pr| {
            [f64::from(pr.width()), f64::from(pr.height())]
        });
        style_leaves(
            &mut s.f,
            before,
            subtitle_style_leaves(st),
            size,
            Some(frame),
        );
    }
    s.told_str("Look", p.look, quote_text);
    s.f.text()
}

pub(crate) struct BusSet<'a> {
    pub(crate) bus: BusId,
    pub(crate) name: Option<&'a str>,
    pub(crate) format: Option<TrackFormat>,
    pub(crate) volume_db: Option<f64>,
    pub(crate) muted: Option<bool>,
    pub(crate) outputs: Option<&'a [BusId]>,
    pub(crate) pan: Option<f64>,
    pub(crate) effects_in: Option<bool>,
    pub(crate) effects_order: Option<EffectsOrder>,
    pub(crate) inserts: Option<&'a [Insert]>,
    pub(crate) dynamics: &'a Option<Option<Box<TrackDynamicsSet>>>,
}

pub(crate) fn bus_set(w: &Words<'_>, sheet_id: &SheetId, p: BusSet<'_>) -> String {
    let old = w.project.and_then(|pr| pr.bus(p.bus));
    let mut s = Set::new(Fields::new(p.bus.to_string(), "Bus"), old.iter().collect());
    s.put_str("Name", p.name, None, quote_text, |b| Some(b.name.as_str()));
    s.put_val("Format", p.format, |f| serde_str(&f), |b| Some(b.format));
    s.put_val("Volume", p.volume_db, decibels, |b| Some(b.volume_db));
    s.put_bool("Mute", p.muted, None, on_str, |b| Some(b.muted));
    s.put_slice(
        "Bus Outputs",
        p.outputs,
        None,
        |o| serde_json::to_string(o).unwrap_or_default(),
        |b| Some(b.outputs.as_slice()),
    );
    s.put_val("Pan", p.pan, number, |b| Some(b.pan));
    s.put_bool("Effects In", p.effects_in, None, on_str, |b| {
        Some(b.effects_in)
    });
    s.put_val(
        "Effects Order",
        p.effects_order,
        |o| serde_str(&o),
        |b| Some(b.effects_order),
    );
    s.put_slice("Effects", p.inserts, None, effect_names, |b| {
        Some(b.inserts.as_slice())
    });
    let dyn_set = p.dynamics.as_ref().and_then(Option::as_deref).map(|d| {
        let mut copy = d.clone();
        if let Some(Some(src)) = copy.sidechain.as_mut().and_then(|c| c.source.as_mut()) {
            *src = TrackOrBusRef::Name(w.track_or_bus_name(sheet_id, src));
        }
        copy
    });
    s.put_serde("Dynamics", dyn_set.as_ref(), raw_value, |b| {
        let pr = w.project?;
        b.dynamics
            .as_ref()
            .map(|d| pr.tracks(sheet_id).write_dynamics(d))
            .and_then(|d| serde_json::to_value(d).ok())
    });
    s.f.text()
}

pub(crate) struct VcaSet {
    pub(crate) vca: VcaId,
    pub(crate) volume_db: Option<f64>,
    pub(crate) muted: Option<bool>,
    pub(crate) solo: Option<bool>,
    pub(crate) automation_armed: Option<bool>,
}

pub(crate) fn vca_set(w: &Words<'_>, p: VcaSet) -> String {
    let old = w.project.and_then(|pr| pr.vca(p.vca));
    let mut s = Set::new(
        Fields::new(p.vca.to_string(), "VCA"),
        old.into_iter().collect(),
    );
    s.put_val("Volume", p.volume_db, decibels, |v| Some(v.volume_db));
    s.put_bool("Mute", p.muted, None, on_str, |v| Some(v.muted));
    s.put_bool("Solo", p.solo, None, on_str, |v| Some(v.solo));
    s.put_bool("Arm", p.automation_armed, None, on_str, |v| {
        Some(v.automation_armed)
    });
    s.f.text()
}

pub(super) struct ClipSet<'a> {
    pub(super) clips: &'a [ClipRef],
    pub(super) enabled: Option<bool>,
    pub(super) muted: Option<bool>,
    pub(super) gain_db: Option<f64>,
    pub(super) gain_by: Option<f64>,
    pub(super) pan: Option<f64>,
    pub(super) pan_on: Option<bool>,
    pub(super) equalizer: &'a Option<Option<vidcut_project::sound_sets::EqualizerSet>>,
    pub(super) dialogue_leveler: &'a Option<Option<vidcut_project::sound_sets::DialogueLevelerSet>>,
    pub(super) compressor: &'a Option<Option<vidcut_project::sound_sets::CompressorSet>>,
    pub(super) noise_reduction: &'a Option<Option<vidcut_project::sound_sets::NoiseReductionSet>>,
    pub(super) reverb: &'a Option<Option<vidcut_project::sound_sets::ReverbSet>>,
    pub(super) fade_in: &'a Option<Option<vidcut_project::sound_sets::SoundFadeSet>>,
    pub(super) fade_out: &'a Option<Option<vidcut_project::sound_sets::SoundFadeSet>>,
    pub(super) at: Option<&'a TimeSpec>,
    pub(super) name: Option<&'a str>,
    pub(super) color: Option<&'a str>,
    pub(super) voice_isolation: Option<f64>,
    pub(super) voice_isolation_on: Option<bool>,
    pub(super) retime: Option<ClipRetime>,
    pub(super) render_cache: Option<ClipCache>,
    pub(super) channel: Option<u32>,
}

pub(super) fn clip_set(w: &Words<'_>, sheet_id: &SheetId, p: ClipSet<'_>) -> String {
    let clips = w.clip_list(sheet_id, p.clips);
    let named = matches!(clips.as_slice(), [c] if c.name.as_deref().is_some_and(|n| !n.is_empty()));
    let mut s = Set::new(
        Fields::new(w.clips(sheet_id, p.clips), "Clip"),
        clips.iter().collect(),
    );
    s.put_bool("Enabled", p.enabled, None, on_str, |c| Some(c.enabled));
    s.put_bool("Mute", p.muted, None, on_str, |c| {
        Some(c.audio.as_ref()?.muted)
    });
    let at = match p.at {
        Some(t) => w.frame_time(sheet_id, Some(t)),
        None => w.playhead,
    };
    s.put_val("Volume", p.gain_db, decibels, |c| match (&c.audio, at) {
        (Some(a), Some(t)) if a.is_keyed() => c.gain_at(t as f64),
        (Some(a), _) => Some(a.gain_db),
        (None, _) => None,
    });
    if let Some(by) = p.gain_by {
        s.f.shown("Volume Change", Vec::new(), Shown::of(decibels(by)));
    }
    s.put_val("Pan", p.pan, number, |c| match (&c.audio, at) {
        (Some(a), Some(t)) if a.is_pan_keyed() => c.pan_at(t as f64),
        (Some(a), _) => Some(a.pan),
        (None, _) => None,
    });
    s.put_bool("Pan On", p.pan_on, None, on_str, |c| {
        Some(c.audio.as_ref()?.pan_on)
    });
    s.put_serde(
        "Equalizer",
        p.equalizer.as_ref().and_then(Option::as_ref),
        raw_value,
        |c| {
            c.audio
                .as_ref()?
                .equalizer
                .as_ref()
                .and_then(|v| serde_json::to_value(v).ok())
        },
    );
    s.put_serde(
        "Dialogue Leveler",
        p.dialogue_leveler.as_ref().and_then(Option::as_ref),
        raw_value,
        |c| {
            c.audio
                .as_ref()?
                .dialogue_leveler
                .as_ref()
                .and_then(|v| serde_json::to_value(v).ok())
        },
    );
    s.put_serde(
        "Compressor",
        p.compressor.as_ref().and_then(Option::as_ref),
        raw_value,
        |c| {
            c.audio
                .as_ref()?
                .compressor
                .as_ref()
                .and_then(|v| serde_json::to_value(v).ok())
        },
    );
    s.put_serde(
        "Noise Reduction",
        p.noise_reduction.as_ref().and_then(Option::as_ref),
        raw_value,
        |c| {
            c.audio
                .as_ref()?
                .noise_reduction
                .as_ref()
                .and_then(|v| serde_json::to_value(v).ok())
        },
    );
    s.put_serde(
        "Reverb",
        p.reverb.as_ref().and_then(Option::as_ref),
        raw_value,
        |c| {
            c.audio
                .as_ref()?
                .reverb
                .as_ref()
                .and_then(|v| serde_json::to_value(v).ok())
        },
    );
    s.put_serde(
        "Fade In",
        p.fade_in.as_ref().and_then(Option::as_ref),
        raw_value,
        |c| {
            c.audio
                .as_ref()?
                .fade_in
                .as_ref()
                .and_then(|v| serde_json::to_value(v).ok())
        },
    );
    s.put_serde(
        "Fade Out",
        p.fade_out.as_ref().and_then(Option::as_ref),
        raw_value,
        |c| {
            c.audio
                .as_ref()?
                .fade_out
                .as_ref()
                .and_then(|v| serde_json::to_value(v).ok())
        },
    );
    if s.put_str("Name", p.name, None, quote_text, |c| c.name.as_deref()) && named {
        s.f.naming();
    }
    s.put_str("Color", p.color, None, raw_str, |c| c.color.as_deref());
    s.put_val("Voice Isolation Amount", p.voice_isolation, number, |c| {
        Some(c.audio.as_ref()?.voice_isolation?.amount)
    });
    s.put_bool("Voice Isolation", p.voice_isolation_on, None, on_str, |c| {
        Some(c.audio.as_ref()?.voice_isolation?.on)
    });
    s.put_val(
        "Retime Process",
        p.retime,
        |r: ClipRetime| r.title().into(),
        |c| Some(c.retime),
    );
    s.put_val(
        "Render Cache",
        p.render_cache,
        |r: ClipCache| word(&serde_str(&r)),
        |c| Some(c.render_cache),
    );
    let project = w.project;
    s.put_val("Audio Channel", p.channel.map(f64::from), number, |c| {
        let m = project.and_then(|pr| pr.clip_media(c))?;
        let a = c.audio.as_ref()?;
        match m.info.heard(a).as_slice() {
            [ch] => Some(f64::from(m.info.embedded(a.stream, *ch))),
            _ => None,
        }
    });
    s.f.text()
}

pub(super) struct MediaSet<'a> {
    pub(super) media: &'a [MediaId],
    pub(super) color: Option<&'a str>,
    pub(super) camera: Option<&'a str>,
    pub(super) reel: Option<&'a str>,
    pub(super) created: Option<&'a str>,
    pub(super) scene: Option<&'a str>,
    pub(super) shot: Option<&'a str>,
    pub(super) take: Option<&'a str>,
    pub(super) comment: Option<&'a str>,
    pub(super) color_space: Option<ColorSpace>,
    pub(super) input_lut: Option<&'a std::path::Path>,
    pub(super) alpha_mode: Option<AlphaMode>,
    pub(super) upscale: Option<bool>,
    pub(super) sharpness: Option<Sharpness>,
    pub(super) upscaler: Option<MediaUpscaler>,
}

pub(super) fn media_set(w: &Words<'_>, p: MediaSet<'_>) -> String {
    let media: Vec<&Media> = match w.project {
        Some(pr) => p.media.iter().filter_map(|id| pr.media(*id)).collect(),
        None => Vec::new(),
    };
    let mut s = Set::new(Fields::new(w.media(p.media), "Media"), media);
    s.put_str("Color", p.color, None, raw_str, |m| m.color.as_deref());
    s.put_str("Camera", p.camera, None, quote_text, |m| {
        m.camera.as_deref()
    });
    s.put_str("Reel Name", p.reel, None, quote_text, |m| m.reel.as_deref());
    s.put_str("Date Created", p.created, None, quote_text, |m| {
        m.created.as_deref()
    });
    s.put_str("Scene", p.scene, None, quote_text, |m| m.scene.as_deref());
    s.put_str("Shot", p.shot, None, quote_text, |m| m.shot.as_deref());
    s.put_str("Take", p.take, None, quote_text, |m| m.take.as_deref());
    s.put_str("Comment", p.comment, None, quote_text, |m| {
        m.comment.as_deref()
    });
    s.put_val("Color Space", p.color_space, color_space_str, |m| {
        Some(m.color_space)
    });
    s.put_path("Input LUT", p.input_lut, quote_text, |m| {
        m.input_lut.as_deref()
    });
    s.put_val(
        "Alpha Mode",
        p.alpha_mode,
        |a: AlphaMode| word(&serde_str(&a)),
        |m| Some(m.alpha_mode),
    );
    s.put_bool("Upscale", p.upscale, None, on_off_str, |m| {
        Some(m.upscale.on)
    });
    s.put_val(
        "Sharpness",
        p.sharpness,
        |sh: Sharpness| word(&serde_str(&sh)),
        |m| Some(m.upscale.sharpness),
    );
    s.put_val(
        "Upscaler",
        p.upscaler,
        |u: MediaUpscaler| upscaler_str(&serde_str(&u)),
        |m| Some(m.upscale.upscaler),
    );
    s.f.text()
}

pub(crate) fn speaker_set(
    w: &Words<'_>,
    person: &str,
    name: Option<&str>,
    color: Option<&str>,
) -> String {
    let speakers: Vec<_> = w.project.map(|pr| &pr.speakers).into_iter().collect();
    let thing = speakers
        .first()
        .map_or_else(|| person.to_string(), |s| s.name(person));
    let named = speakers.iter().any(|s| s.names.contains_key(person));
    let mut s = Set::new(Fields::new(thing, "Speaker"), speakers);
    if s.put_str("Name", name, None, quote_text, |x| {
        x.names.get(person).map(String::as_str)
    }) && named
    {
        s.f.naming();
    }
    s.put_str("Color", color, None, raw_str, |x| {
        x.colors.get(person).map(String::as_str)
    });
    s.f.text()
}

pub(super) struct MarkerSet<'a> {
    pub(super) marker: MarkerId,
    pub(super) name: Option<&'a str>,
    pub(super) color: Option<&'a str>,
    pub(super) note: Option<&'a str>,
    pub(super) keywords: Option<&'a [String]>,
    pub(super) duration: Option<&'a TimeSpec>,
}

pub(super) fn marker_set(w: &Words<'_>, sheet_id: &SheetId, p: MarkerSet<'_>) -> String {
    let found = w.project.and_then(|pr| {
        pr.markers(sheet_id)
            .iter()
            .chain(pr.media.iter().flat_map(|m| &m.markers))
            .chain((pr.tracks(sheet_id).every_clip()).flat_map(|c| &c.clip.markers))
            .find(|k| k.id == p.marker)
            .map(|m| (pr, m))
    });
    let id = found.map(|(_, m)| m.id);
    let media = w.marker_media(p.marker);
    let clip_at = w.project.and_then(|pr| {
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
        || format!("Marker {}", p.marker),
        |(pr, m)| format!("Marker at {}", at(pr, m.at)),
    );
    let markers = found.map(|(_, m)| m).into_iter().collect();
    let mut s = Set::new(Fields::new(thing, "Marker"), markers);
    s.put_str("Name", p.name, None, quote_text, |m| Some(m.name.as_str()));
    s.put_str("Color", p.color, None, raw_str, |m| Some(m.color.as_str()));
    s.put_str("Note", p.note, None, quote_text, |m| Some(m.note.as_str()));
    s.put_slice("Keywords", p.keywords, None, words_slice, |m| {
        Some(m.keywords.as_slice())
    });
    if let Some(duration) = p.duration {
        let length = |n: i64| match (w.project, media) {
            (Some(pr), Some(media)) => pr.clip_timecode(media, n),
            (Some(pr), None) => pr.length_timecode(n),
            (None, _) => n.to_string(),
        };
        let new_shown = match w.project {
            Some(pr) => {
                let resolved = match media {
                    Some(media) => crate::editor::media_context(pr, media, None)
                        .duration(duration)
                        .ok(),
                    None => pr.time_context(sheet_id, None).duration(duration).ok(),
                };
                match resolved {
                    Some(n) => Shown::of(length(n)),
                    None => Shown::of(w.raw_tc(duration)),
                }
            }
            None => Shown::of(w.raw_tc(duration)),
        };
        let olds = s.of.iter().map(|m| Shown::of(length(m.duration))).collect();
        s.f.shown("Duration", olds, new_shown);
    }
    s.f.text()
}

pub(super) fn project_set(w: &Words<'_>, p: &ProjectSet) -> String {
    let settings: Vec<_> = w.project.map(|pr| &pr.settings).into_iter().collect();
    let first = settings.first().copied();
    let mut s = Set::new(Fields::new("Project", "Project"), settings);
    s.put_val("Frame Rate", p.fps, rate, |x| Some(x.fps));
    if p.width.is_some() || p.height.is_some() {
        let new_w = p.width.or_else(|| first.map(|x| x.width));
        let new_h = p.height.or_else(|| first.map(|x| x.height));
        let fmt_pair = |a: Option<u32>, b: Option<u32>| match (a, b) {
            (Some(a), Some(b)) => format!("{a}\u{d7}{b}"),
            _ => "null".into(),
        };
        let olds =
            s.of.iter()
                .map(|x| Shown::of(format!("{}\u{d7}{}", x.width, x.height)))
                .collect();
        s.f.shown("Size", olds, Shown::of(fmt_pair(new_w, new_h)));
    }
    let hz = |v: u32| format!("{v} Hz");
    s.put_val("Sample Rate", p.sample_rate, hz, |x| Some(x.sample_rate));
    s.put_val(
        "Channels",
        p.channels,
        |c| c.to_string(),
        |x| Some(x.channels),
    );
    s.put_bool("Ripple", p.ripple_on, None, on_str, |x| Some(x.ripple_on));
    s.put_bool("Position Lock", p.position_lock, None, on_str, |x| {
        Some(x.position_lock)
    });
    s.put_bool(
        "Automation Follows Edit",
        p.automation_follows_edit,
        None,
        on_str,
        |x| Some(x.automation_follows_edit),
    );
    s.put_val(
        "Automation Mode",
        p.automation_mode,
        |m| word(&serde_str(&m)),
        |x| Some(x.automation_mode),
    );
    s.put_val(
        "Touch",
        p.automation_touch,
        |t| word(&serde_str(&t)),
        |x| Some(x.automation_touch),
    );
    s.put_val(
        "On Stop",
        p.automation_on_stop,
        |o| word(&serde_str(&o)),
        |x| Some(x.automation_on_stop),
    );
    s.put_slice(
        "Enables",
        p.automation_enables.as_deref(),
        None,
        |list| {
            if list.is_empty() {
                "none".into()
            } else {
                list.iter()
                    .map(|e| word(&serde_str(e)))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        },
        |x| Some(x.automation_enables.as_slice()),
    );
    s.put_bool("Drop Frame", p.drop_frame, None, on_str, |x| {
        Some(x.drop_frame)
    });
    s.put_bool("Proxies", p.use_proxies, None, on_str, |x| {
        Some(x.use_proxies)
    });
    let timeline_colors_str = |c: TimelineColors| {
        match c {
            TimelineColors::Auto => "Auto",
            TimelineColors::Sdr => "SDR",
            TimelineColors::P3D65 => "P3-D65",
            TimelineColors::P3D65Gamma24 => "P3-D65 Gamma 2.4",
            TimelineColors::P3Dci => "P3-DCI",
            TimelineColors::P3D60 => "P3-D60",
            TimelineColors::Rec2020 => "Rec.2020 SDR",
            TimelineColors::Pq => "HDR PQ",
            TimelineColors::Hlg => "HDR HLG",
            TimelineColors::DaVinciWideGamut => "DaVinci Wide Gamut",
        }
        .to_string()
    };
    let output_colors_str = |c: OutputColors| {
        match c {
            OutputColors::SameAsTimeline => "Same as Timeline",
            OutputColors::Sdr => "SDR",
            OutputColors::P3D65 => "P3-D65",
            OutputColors::P3D65Gamma24 => "P3-D65 Gamma 2.4",
            OutputColors::P3Dci => "P3-DCI",
            OutputColors::P3D60 => "P3-D60",
            OutputColors::Rec2020 => "Rec.2020 SDR",
            OutputColors::Pq => "HDR PQ",
            OutputColors::Hlg => "HDR HLG",
        }
        .to_string()
    };
    s.put_val(
        "Timeline Color Space",
        p.timeline_colors,
        timeline_colors_str,
        |x| Some(x.timeline_colors),
    );
    s.put_val(
        "Output Color Space",
        p.output_colors,
        output_colors_str,
        |x| Some(x.output_colors),
    );
    s.put_val(
        "Retime Process",
        p.retime,
        |r: ProjectRetime| r.title().into(),
        |x| Some(x.retime),
    );
    s.put_val(
        "Mismatched Resolution Files",
        p.scaling,
        |sc: Scaling| sc.title().into(),
        |x| Some(x.scaling),
    );
    s.put_val(
        "Resize Filter",
        p.resize_filter,
        |r: ResizeFilter| r.title().into(),
        |x| Some(x.resize_filter),
    );
    s.put_val(
        "Upscaler",
        p.upscaler,
        |u: ProjectUpscaler| upscaler_str(&serde_str(&u)),
        |x| Some(x.upscaler),
    );
    s.put_val(
        "Render Cache",
        p.render_cache,
        |r: RenderCache| word(&serde_str(&r)),
        |x| Some(x.render_cache),
    );
    s.put_path("Input LUT", p.input_lut.as_deref(), quote_text, |x| {
        x.input_lut.as_deref()
    });
    s.put_path("Output LUT", p.output_lut.as_deref(), quote_text, |x| {
        x.output_lut.as_deref()
    });
    s.put_path(
        "Video Monitor LUT",
        p.video_monitor_lut.as_deref(),
        quote_text,
        |x| x.video_monitor_lut.as_deref(),
    );
    let monitor = |lut: Option<&std::path::Path>, follows: bool| -> Option<MonitorLut> {
        if follows {
            return Some(MonitorLut::VideoMonitor);
        }
        let path = lut?;
        if path.as_os_str().is_empty() {
            Some(MonitorLut::None)
        } else {
            Some(MonitorLut::File(path.to_path_buf()))
        }
    };
    let show_monitor = |m: &MonitorLut| -> String {
        match m {
            MonitorLut::VideoMonitor => "Video Monitor LUT".to_string(),
            MonitorLut::None => "none".to_string(),
            MonitorLut::File(path) => quote_text(&path.to_string_lossy()),
        }
    };
    if let Some(viewer) = monitor(p.color_viewer_lut.as_deref(), p.color_viewer_follows) {
        let olds =
            s.of.iter()
                .map(|x| Shown::of(show_monitor(&x.color_viewer_lut)))
                .collect();
        s.f.shown("Color Viewer LUT", olds, Shown::of(show_monitor(&viewer)));
    }
    if let Some(scopes) = monitor(p.scopes_lut.as_deref(), p.scopes_follow) {
        let olds =
            s.of.iter()
                .map(|x| Shown::of(show_monitor(&x.scopes_lut)))
                .collect();
        s.f.shown("Scopes LUT", olds, Shown::of(show_monitor(&scopes)));
    }
    let show_words = |words: Option<&Vec<String>>| match words {
        Some(list) => Shown {
            text: if list.len() == 1 {
                "1 word".into()
            } else {
                format!("{} words", list.len())
            },
            value: serde_json::to_string(list).unwrap_or_default(),
        },
        None => Shown::usual(),
    };
    for (language, words) in p.fillers.iter().flatten() {
        let language = language.trim().to_lowercase();
        let olds =
            s.of.iter()
                .map(|x| show_words(x.fillers.get(&language)))
                .collect();
        s.f.shown(
            format!("Filler Words ({language})"),
            olds,
            show_words(words.as_ref()),
        );
    }
    if p.camera_raw.is_some() {
        s.f.shown("Camera Raw", Vec::new(), Shown::of("updated"));
    }
    s.put_bool(
        "Use Labels on Still Export",
        p.use_labels_on_still_export,
        None,
        on_str,
        |x| Some(x.use_labels_on_still_export),
    );
    s.f.text()
}

pub(super) struct MarksSet<'a> {
    pub(super) mark_in: Option<&'a TimeSpec>,
    pub(super) out: Option<&'a TimeSpec>,
    pub(super) duration: Option<&'a DurationSpec>,
}

pub(super) fn marks_set(
    w: &Words<'_>,
    sheet_id: &SheetId,
    thing: String,
    marks: Option<&Marks>,
    media: Option<&Media>,
    p: MarksSet<'_>,
) -> String {
    let mut f = Fields::new(thing, "Marks");
    for (spec, name, pick) in [
        (
            p.mark_in,
            "In",
            (|m: &Marks| m.mark_in) as fn(&Marks) -> Option<i64>,
        ),
        (p.out, "Out", |m| m.mark_out),
    ] {
        let Some(spec) = spec else {
            continue;
        };
        let old = marks
            .zip(w.project)
            .map(|(m, pr)| {
                pick(m).map_or_else(
                    || Shown::of("none"),
                    |n| match media {
                        Some(media) => Shown::of(pr.clip_timecode(media, n)),
                        None => Shown::of(pr.timecode(n)),
                    },
                )
            })
            .into_iter()
            .collect();
        f.shown(name, old, Shown::of(w.on_media(sheet_id, media, spec)));
    }
    if let Some(duration) = p.duration {
        f.shown(
            "Duration",
            Vec::new(),
            Shown::of(w.marked_duration(sheet_id, media, duration)),
        );
    }
    f.text()
}

fn ducking(
    w: &Words<'_>,
    sheet_id: &SheetId,
    f: &mut Fields,
    before: &[Option<vidcut_project::model::Duck<String>>],
    duck: Option<&DuckSet>,
) {
    let was_on = |d: &Option<vidcut_project::model::Duck<String>>| d.as_ref().is_some_and(|x| x.on);
    let old: Vec<Shown> = before.iter().map(|d| Shown::of(on(was_on(d)))).collect();
    let now = match duck {
        Some(d) => {
            d.on.unwrap_or_else(|| before.first().is_none_or(|d| d.is_none() || was_on(d)))
        }
        None => false,
    };
    f.shown("Ducking", old, Shown::of(on(now)));
    let Some(duck) = duck else {
        return;
    };
    let names = |a: &[String]| match a {
        [] => Shown::of("none"),
        a => Shown::of(a.join(", ")),
    };
    let new = match &duck.sources {
        Some(a) => {
            let resolved: Vec<String> = a.iter().map(|r| w.track_name(sheet_id, r)).collect();
            Some(names(&resolved))
        }
        None => duck.all_other_tracks.then(|| Shown::of("all other tracks")),
    };
    if let Some(new) = new {
        let old = before
            .iter()
            .map(|d| match d {
                Some(d) => names(&d.sources),
                None => Shown::usual(),
            })
            .collect();
        f.shown("Sources", old, new);
    }
    duck_num(
        f,
        before,
        "Duck Amount",
        duck.amount_db,
        level,
        AMOUNT_DB,
        |d| d.amount_db,
    );
    duck_num(
        f,
        before,
        "Lookahead",
        duck.lookahead_ms,
        ms,
        LOOKAHEAD_MS,
        |d| d.lookahead_ms,
    );
    duck_num(f, before, "Rise Time", duck.rise_ms, ms, RISE_MS, |d| {
        d.rise_ms
    });
    duck_num(f, before, "Hold", duck.hold_ms, ms, HOLD_MS, |d| d.hold_ms);
    duck_num(
        f,
        before,
        "Recovery Time",
        duck.recovery_ms,
        ms,
        RECOVERY_MS,
        |d| d.recovery_ms,
    );
    if let Some(detect) = duck.detect {
        let olds = before
            .iter()
            .map(|d| match d.as_ref().and_then(|d| d.detect) {
                Some(x) => Shown::of(word(&serde_str(&x))),
                None => Shown::usual_as(word("speech")),
            })
            .collect();
        f.shown("Detect", olds, Shown::of(word(&serde_str(&detect))));
    }
    duck_num(
        f,
        before,
        "Threshold",
        duck.threshold_db,
        level,
        THRESHOLD_DB,
        |d| d.threshold_db,
    );
}

fn duck_num(
    f: &mut Fields,
    before: &[Option<vidcut_project::model::Duck<String>>],
    name: &str,
    new: Option<f64>,
    show: fn(f64) -> String,
    usual: f64,
    pick: fn(&vidcut_project::model::Duck<String>) -> Option<f64>,
) {
    if let Some(v) = new {
        let olds = before
            .iter()
            .map(|d| match d.as_ref().and_then(pick) {
                Some(x) => Shown::of(show(x)),
                None => Shown::usual_as(show(usual)),
            })
            .collect();
        f.shown(name, olds, Shown::of(show(v)));
    }
}

fn db(n: f64) -> String {
    format!("{n:+.1} dB")
}
