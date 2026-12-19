use serde_json::{Map, Value};
use vidcut_commands::{
    ClipOnTrackAnswer, MotionAddAnswer, MotionFindAnswer, MotionTrackAnswer, PictureAnswer,
    PictureGetAnswer, PluginsListAnswer, PluginsParamsAnswer, Response,
};
use vidcut_project::model::{CompositeMode, Ease, EffectType, PluginFormat};
use vidcut_project::plugins::PluginStatus;

use super::number;

pub(super) fn print(method: &str, r: &Response, answer: &PictureAnswer) {
    for w in &r.warnings {
        eprintln!("vidcut: warning: {w}");
    }
    match answer {
        PictureAnswer::PluginsList(a) | PictureAnswer::PluginsRescan(a) => plugins_list(a),
        PictureAnswer::PluginsParams(a) => plugins_params(a),
        PictureAnswer::PictureGet(a) => picture_get(a),
        PictureAnswer::GeneratorsAdd(a) => {
            mutation_header(method, r);
            println!("  on       {}", r.track_names.track_name(a.track));
        }
        PictureAnswer::GeneratorsSet
        | PictureAnswer::PictureSet
        | PictureAnswer::PictureClear
        | PictureAnswer::PictureStabilize(_)
        | PictureAnswer::PictureReframe(_)
        | PictureAnswer::PictureAnalyzeLens(_)
        | PictureAnswer::EffectsAdd(_)
        | PictureAnswer::EffectsSet
        | PictureAnswer::EffectsKey(_)
        | PictureAnswer::EffectsReset
        | PictureAnswer::EffectsRemove
        | PictureAnswer::EffectsMove
        | PictureAnswer::EffectsFavorites(_)
        | PictureAnswer::MotionSet
        | PictureAnswer::MotionRemove => {
            mutation_header(method, r);
        }
        PictureAnswer::MotionAdd(a) => {
            mutation_header(method, r);
            motion_add(a);
        }
        PictureAnswer::MotionFind(a) => {
            mutation_header(method, r);
            found_paths(a);
        }
        PictureAnswer::MotionTrack(a) => {
            mutation_header(method, r);
            motion_track(a);
        }
        PictureAnswer::TitlesAdd(a) => print_json(&titles_add_json(a, r)),
        other => {
            print_json(&other.to_public_json(&r.track_names));
        }
    }
}

fn titles_add_json(a: &ClipOnTrackAnswer, r: &Response) -> Value {
    PictureAnswer::TitlesAdd(*a).to_public_json(&r.track_names)
}

fn print_json(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

fn mutation_header(method: &str, r: &Response) {
    if r.dry_run {
        println!(
            "dry run: {method} would make these changes (project stays at rev {})",
            r.rev
        );
    } else {
        println!("ok {method} (rev {})", r.rev);
    }
    for (label, ids) in [
        ("created", &r.changes.created),
        ("modified", &r.changes.modified),
        ("deleted", &r.changes.deleted),
    ] {
        if !ids.is_empty() {
            let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
            println!("  {label:<9}{}", ids.join(" "));
        }
    }
}

fn motion_add(a: &MotionAddAnswer) {
    println!("  pattern  {} of {}", a.pattern, a.node);
}

fn found_paths(a: &MotionFindAnswer) {
    println!("  {} {}  {} new patterns", a.clip, a.node, a.patterns.len());
    for p in &a.patterns {
        let first = p
            .first
            .map_or_else(|| "null".to_string(), |v| v.to_string());
        let last = p.last.map_or_else(|| "null".to_string(), |v| v.to_string());
        println!(
            "    {:<5}{:<10} source {}..{}  seen on {} frames, score {}, {} samples, {} gaps",
            p.pattern,
            p.name,
            first,
            last,
            p.seen,
            p.score,
            p.count,
            p.gaps.len()
        );
    }
}

fn motion_track(a: &MotionTrackAnswer) {
    let first = a
        .first
        .map_or_else(|| "null".to_string(), |v| v.to_string());
    let last = a.last.map_or_else(|| "null".to_string(), |v| v.to_string());
    println!("  pattern  {} ({})", a.pattern, a.name);
    println!("  frames   {first} to {last}");
    println!("  score    {}", a.score);
    println!("  backward {}", a.backward);
    println!("  forward  {}", a.forward);
}

fn format_lower(f: PluginFormat) -> &'static str {
    match f {
        PluginFormat::Vst3 => "vst3",
        PluginFormat::Au => "au",
        PluginFormat::Clap => "clap",
    }
}

fn status_lower(s: PluginStatus) -> &'static str {
    match s {
        PluginStatus::Enabled => "enabled",
        PluginStatus::Disabled => "disabled",
        PluginStatus::Failed => "failed",
    }
}

fn plugins_list(a: &PluginsListAnswer) {
    let rows: Vec<[String; 5]> = a
        .plugins
        .iter()
        .map(|p| {
            [
                p.name.clone(),
                format_lower(p.format).to_ascii_uppercase(),
                p.category.clone(),
                status_lower(p.status).to_string(),
                p.id.clone(),
            ]
        })
        .collect();
    let width = |c: usize| rows.iter().map(|r| r[c].len()).max().unwrap_or(0);
    let (w0, w1, w2, w3) = (width(0), width(1), width(2), width(3));
    for [name, format, category, status, id] in &rows {
        println!("{name:<w0$}  {format:<w1$}  {category:<w2$}  {status:<w3$}  {id}");
    }
    if rows.is_empty() {
        println!("no audio plugins found");
    }
    if !a.failed.is_empty() {
        println!("failed ({}):", a.failed.len());
        for f in &a.failed {
            println!("  {} ({}): {}", f.name, format_lower(f.format), f.error);
        }
    }
}

fn plugins_params(a: &PluginsParamsAnswer) {
    let fmt = format_lower(a.format).to_ascii_uppercase();
    println!("{} ({fmt})", a.name);
    let rows: Vec<[String; 5]> = a
        .params
        .iter()
        .map(|p| {
            let range = format!("{}..{}", number(p.min), number(p.max));
            [
                p.id.to_string(),
                p.name.clone(),
                range,
                number(p.default),
                p.units.clone(),
            ]
        })
        .collect();
    let width = |c: usize| rows.iter().map(|r| r[c].len()).max().unwrap_or(0);
    let (w0, w1, w2, w3) = (width(0), width(1), width(2), width(3));
    for [id, pname, range, def, units] in &rows {
        println!("  {id:>w0$}  {pname:<w1$}  {range:<w2$}  default {def:<w3$}  {units}");
    }
}

fn value_name(v: Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn composite_name(m: CompositeMode) -> String {
    value_name(serde_json::to_value(m).unwrap_or_default())
}

fn ease_name(e: Ease) -> String {
    value_name(serde_json::to_value(e).unwrap_or_default())
}

fn effect_kind_name(k: EffectType) -> String {
    value_name(serde_json::to_value(k).unwrap_or_default())
}

fn picture_get(a: &PictureGetAnswer) {
    let pair = |[x, y]: [f64; 2]| format!("{x}, {y}");
    println!(
        "{}  position {}  zoom {}  rotation {}°  anchor {}  pitch {}  yaw {}",
        a.clip,
        pair(a.position),
        pair(a.zoom),
        a.rotation,
        pair(a.anchor),
        a.pitch,
        a.yaw,
    );
    let flips: Vec<&str> = [
        (a.flip_horizontal, "horizontal"),
        (a.flip_vertical, "vertical"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, name)| name)
    .collect();
    if !flips.is_empty() {
        println!("  flipped {}", flips.join(" and "));
    }
    println!(
        "  crop left {}  right {}  top {}  bottom {}  softness {}",
        a.crop.left, a.crop.right, a.crop.top, a.crop.bottom, a.crop.softness
    );
    println!(
        "  composite {}  opacity {}",
        composite_name(a.composite_mode),
        a.opacity
    );
    if a.distortion != 0.0 || a.lens_correction_off {
        let state = if a.lens_correction_off { " (off)" } else { "" };
        println!("  lens distortion {}{state}", a.distortion);
    }
    if let Some(z) = &a.dynamic_zoom {
        let end = |b: &vidcut_project::model::ZoomBox| {
            format!("{} at {}, {}", b.size, b.center[0], b.center[1])
        };
        println!(
            "  dynamic zoom from {} to {}  {}",
            end(&z.start),
            end(&z.end),
            ease_name(z.ease)
        );
    }
    for (i, e) in a.effects.iter().enumerate() {
        let values = match e.kind {
            EffectType::MosaicBlur => mosaic_values(&e.values),
            EffectType::Glow => glow_values(&e.values),
            EffectType::FilmGrain => grain_values(&e.values),
            EffectType::Vignette => vignette_values(&e.values),
            EffectType::Sharpen => sharpen_values(&e.values),
            _ => gaussian_values(&e.values),
        };
        println!(
            "  effect {i} {}{}  {values}  blend {}{}{}",
            effect_kind_name(e.kind),
            if e.on { "" } else { " (off)" },
            e.blend,
            if e.use_alpha { "" } else { "  alpha not used" },
            if e.render_cache { "  render cache" } else { "" },
        );
    }
}

fn effect_number(e: &Map<String, Value>, key: &str) -> f64 {
    e.get(key).and_then(Value::as_f64).unwrap_or_default()
}

fn effect_str(e: &Map<String, Value>, key: &str) -> String {
    e.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn effect_bool(e: &Map<String, Value>, key: &str) -> bool {
    e.get(key).and_then(Value::as_bool) == Some(true)
}

fn number_list(e: &Map<String, Value>, key: &str) -> String {
    let all: Vec<String> = e
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|x| x.as_f64().unwrap_or_default().to_string())
        .collect();
    all.join(", ")
}

fn gaussian_values(e: &Map<String, Value>) -> String {
    let n = |k: &str| effect_number(e, k);
    let list = |k: &str| number_list(e, k);
    let strength = match effect_bool(e, "split") {
        true => format!(
            "strength {} across, {} down",
            n("strength"),
            n("vertical_strength")
        ),
        false => format!("strength {}", n("strength")),
    };
    format!(
        "{strength}  channels across {}  down {}  border {}",
        list("horizontal_channels"),
        list("vertical_channels"),
        effect_str(e, "border"),
    )
}

fn glow_values(e: &Map<String, Value>) -> String {
    let n = |k: &str| effect_number(e, k);
    let s = |k: &str| effect_str(e, k);
    let second = match effect_bool(e, "secondary") {
        true => format!(
            "  secondary gain {} spread {} color {}",
            n("secondary_gain"),
            n("secondary_spread"),
            number_list(e, "secondary_color"),
        ),
        false => String::new(),
    };
    let atmosphere = match effect_bool(e, "atmosphere") {
        true => format!(
            "  atmosphere strength {} detail {} scale {} ratio {} evolution {} seethe {}",
            n("atmosphere_strength"),
            n("atmosphere_detail"),
            n("atmosphere_scale"),
            n("atmosphere_ratio"),
            n("atmosphere_evolution"),
            n("atmosphere_seethe"),
        ),
        false => String::new(),
    };
    format!(
        "{}  alpha {}  threshold {} alpha threshold {}  spread {} ratio {} relative {}  gain {} gamma {} saturation {} filter {}{second}{atmosphere}  {} {} opacity {} recovery {}{}",
        s("output"),
        s("input_alpha"),
        n("threshold"),
        n("alpha_threshold"),
        n("spread"),
        n("hv_ratio"),
        number_list(e, "relative_spread"),
        n("gain"),
        n("gamma"),
        n("saturation"),
        number_list(e, "color_filter"),
        s("framing"),
        s("composite_type"),
        n("opacity"),
        n("recovery"),
        if effect_bool(e, "invert") {
            "  inverted"
        } else {
            ""
        },
    )
}

fn grain_values(e: &Map<String, Value>) -> String {
    let n = |k: &str| effect_number(e, k);
    let s = |k: &str| effect_str(e, k);
    let on = |k: &str, text: &'static str| if effect_bool(e, k) { text } else { "" };
    format!(
        "{}  {} opacity {}  texture {} size {} aspect {} strength {} offset {} symmetry {} softness {} saturation {} detail loss {}  gains {}  tones {}, {}, {}{}{}{}",
        s("preset"),
        s("grain_composite"),
        n("opacity"),
        n("texture"),
        n("grain_size"),
        n("grain_aspect"),
        n("grain_strength"),
        n("offset"),
        n("symmetry"),
        n("softness"),
        n("saturation"),
        n("detail_loss"),
        number_list(e, "channel_gains"),
        n("shadows"),
        n("midtones"),
        n("highlights"),
        on("grain_only", "  grain only"),
        on("freeze", "  frozen"),
        on("animate", "  animate"),
    )
}

fn mosaic_values(e: &Map<String, Value>) -> String {
    let n = |k: &str| effect_number(e, k);
    let at = |i: usize| {
        e.get("position")
            .and_then(|v| v.get(i))
            .and_then(Value::as_f64)
            .unwrap_or_default()
    };
    format!(
        "pixel frequency {}  smooth strength {}  {} cells  aliasing {}  offset {}, {}  aspect {}  position {}, {}  border {}{}{}{}",
        n("pixel_frequency"),
        n("smooth_strength"),
        effect_str(e, "cell_shape"),
        n("aliasing"),
        n("x_offset"),
        n("y_offset"),
        n("aspect"),
        at(0),
        at(1),
        effect_str(e, "border"),
        if effect_bool(e, "antialias") {
            "  antialias"
        } else {
            ""
        },
        if effect_bool(e, "blur_alpha") {
            ""
        } else {
            "  alpha not blurred"
        },
        if effect_bool(e, "whole_cells") {
            "  whole cells only"
        } else {
            ""
        },
    )
}

fn vignette_values(e: &Map<String, Value>) -> String {
    let n = |k: &str| effect_number(e, k);
    let at = |k: &str, i: usize| {
        e.get(k)
            .and_then(|v| v.get(i))
            .and_then(Value::as_f64)
            .unwrap_or_default()
    };
    format!(
        "{}  {}  size {}  rotation {}  anamorphism {}  center {}, {}  softness {}  transparency {}  color {}, {}, {}  {}",
        effect_str(e, "operating_mode"),
        effect_str(e, "border_shape"),
        n("size"),
        n("rotation"),
        n("anamorphism"),
        at("center", 0),
        at("center", 1),
        n("softness"),
        n("transparency"),
        at("color", 0),
        at("color", 1),
        at("color", 2),
        effect_str(e, "composite_type"),
    )
}

fn sharpen_values(e: &Map<String, Value>) -> String {
    let n = |k: &str| effect_number(e, k);
    format!(
        "amount {}  fine detail size {}  details {}, {}, {}  chroma {}",
        n("sharpen_amount"),
        n("fine_detail_size"),
        n("fine_details"),
        n("medium_details"),
        n("large_details"),
        n("sharpen_chroma"),
    )
}
