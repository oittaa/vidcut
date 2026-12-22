use serde_json::Value;
use vidcut_commands::{
    ClipOnTrackAnswer, EffectShownValues, MotionAddAnswer, MotionFindAnswer, MotionTrackAnswer,
    PictureAnswer, PictureGetAnswer, PluginsListAnswer, PluginsParamsAnswer, Response,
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
            print_json(&vidcut_json::answer_to_public_json(
                &vidcut_commands::Answer::Picture(other.clone()),
                &r.track_names,
            ));
        }
    }
}

fn titles_add_json(a: &ClipOnTrackAnswer, r: &Response) -> Value {
    vidcut_json::answer_to_public_json(
        &vidcut_commands::Answer::Picture(PictureAnswer::TitlesAdd(*a)),
        &r.track_names,
    )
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
        let values = match &e.values {
            EffectShownValues::GaussianBlur(b) => format!("  {}", gaussian_values(b)),
            EffectShownValues::MosaicBlur(m) => format!("  {}", mosaic_values(m)),
            EffectShownValues::Glow(g) => format!("  {}", glow_values(g)),
            EffectShownValues::FilmGrain(g) => format!("  {}", grain_values(g)),
            EffectShownValues::Vignette(v) => format!("  {}", vignette_values(v)),
            EffectShownValues::Sharpen(s) => format!("  {}", sharpen_values(s)),
            EffectShownValues::ColorSpaceTransform(_) => String::new(),
        };
        println!(
            "  effect {i} {}{}{values}  blend {}{}{}",
            effect_kind_name(e.kind),
            if e.on { "" } else { " (off)" },
            e.blend,
            if e.use_alpha { "" } else { "  alpha not used" },
            if e.render_cache { "  render cache" } else { "" },
        );
    }
}

macro_rules! enum_str {
    ($v:expr) => {
        value_name(serde_json::to_value($v).unwrap_or_default())
    };
}

fn f64_list(a: &[f64]) -> String {
    a.iter().map(f64::to_string).collect::<Vec<_>>().join(", ")
}

fn gaussian_values(b: &vidcut_commands::GaussianBlurShown) -> String {
    let strength = match b.split {
        true => format!(
            "strength {} across, {} down",
            b.strength, b.vertical_strength
        ),
        false => format!("strength {}", b.strength),
    };
    format!(
        "{strength}  channels across {}  down {}  border {}",
        f64_list(&b.horizontal_channels),
        f64_list(&b.vertical_channels),
        enum_str!(b.border),
    )
}

fn glow_values(g: &vidcut_commands::GlowShown) -> String {
    let second = match g.secondary {
        true => format!(
            "  secondary gain {} spread {} color {}",
            g.secondary_gain,
            g.secondary_spread,
            f64_list(&g.secondary_color),
        ),
        false => String::new(),
    };
    let atmosphere = match g.atmosphere {
        true => format!(
            "  atmosphere strength {} detail {} scale {} ratio {} evolution {} seethe {}",
            g.atmosphere_strength,
            g.atmosphere_detail,
            g.atmosphere_scale,
            g.atmosphere_ratio,
            g.atmosphere_evolution,
            g.atmosphere_seethe,
        ),
        false => String::new(),
    };
    format!(
        "{}  alpha {}  threshold {} alpha threshold {}  spread {} ratio {} relative {}  gain {} gamma {} saturation {} filter {}{second}{atmosphere}  {} {} opacity {} recovery {}{}",
        enum_str!(g.output),
        enum_str!(g.input_alpha),
        g.threshold,
        g.alpha_threshold,
        g.spread,
        g.hv_ratio,
        f64_list(&g.relative_spread),
        g.gain,
        g.gamma,
        g.saturation,
        f64_list(&g.color_filter),
        enum_str!(g.framing),
        enum_str!(g.composite_type),
        g.opacity,
        g.recovery,
        if g.invert { "  inverted" } else { "" },
    )
}

fn grain_values(g: &vidcut_commands::FilmGrainShown) -> String {
    let on = |b: bool, text: &'static str| if b { text } else { "" };
    format!(
        "{}  {} opacity {}  texture {} size {} aspect {} strength {} offset {} symmetry {} softness {} saturation {} detail loss {}  gains {}  tones {}, {}, {}{}{}{}",
        enum_str!(g.preset),
        enum_str!(g.grain_composite),
        g.opacity,
        g.texture,
        g.grain_size,
        g.grain_aspect,
        g.grain_strength,
        g.offset,
        g.symmetry,
        g.softness,
        g.saturation,
        g.detail_loss,
        f64_list(&g.channel_gains),
        g.shadows,
        g.midtones,
        g.highlights,
        on(g.grain_only, "  grain only"),
        on(g.freeze, "  frozen"),
        on(g.animate, "  animate"),
    )
}

fn mosaic_values(m: &vidcut_commands::MosaicBlurShown) -> String {
    format!(
        "pixel frequency {}  smooth strength {}  {} cells  aliasing {}  offset {}, {}  aspect {}  position {}, {}  border {}{}{}{}",
        m.pixel_frequency,
        m.smooth_strength,
        enum_str!(m.cell_shape),
        m.aliasing,
        m.x_offset,
        m.y_offset,
        m.aspect,
        m.position[0],
        m.position[1],
        enum_str!(m.border),
        if m.antialias { "  antialias" } else { "" },
        if m.blur_alpha {
            ""
        } else {
            "  alpha not blurred"
        },
        if m.whole_cells {
            "  whole cells only"
        } else {
            ""
        },
    )
}

fn vignette_values(v: &vidcut_commands::VignetteShown) -> String {
    format!(
        "{}  {}  size {}  rotation {}  anamorphism {}  center {}, {}  softness {}  transparency {}  color {}, {}, {}  {}",
        enum_str!(v.operating_mode),
        enum_str!(v.border_shape),
        v.size,
        v.rotation,
        v.anamorphism,
        v.center[0],
        v.center[1],
        v.softness,
        v.transparency,
        v.color[0],
        v.color[1],
        v.color[2],
        enum_str!(v.composite_type),
    )
}

fn sharpen_values(s: &vidcut_commands::SharpenShown) -> String {
    format!(
        "amount {}  fine detail size {}  details {}, {}, {}  chroma {}",
        s.sharpen_amount,
        s.fine_detail_size,
        s.fine_details,
        s.medium_details,
        s.large_details,
        s.sharpen_chroma,
    )
}
