use std::path::Path;

use serde_json::Value;
use vidcut_commands::{
    HistoryGetAnswer, KeysChangedAnswer, ModelLimitSource, ModelsCheckAnswer, ModelsListAnswer,
    PreferencesAnswer, ProjectAnswer, ProjectOpenAnswer, ProjectRateAnswer, ProjectSummaryAnswer,
    RegisterEntry, Response, ShortcutRow,
};
use vidcut_project::export::EncoderChoice;
use vidcut_project::transcript::Timing;

use super::{flatten, number, size};

pub(super) fn print(method: &str, r: &Response, answer: &ProjectAnswer) {
    for w in &r.warnings {
        eprintln!("vidcut: warning: {w}");
    }
    match answer {
        ProjectAnswer::Summary(s) => summary(r, s),
        ProjectAnswer::Set(rate) => {
            print_mutation_header(method, r);
            if let Some(rate) = rate {
                removed_at_new_rate(rate);
            }
        }
        ProjectAnswer::Create(c) => {
            let verb = if r.dry_run { "would create" } else { "created" };
            println!("{verb} {}", c.project.display());
            for w in &c.warnings {
                println!("  warning: {w}");
            }
        }
        ProjectAnswer::ProjectOpen(open) => match &**open {
            ProjectOpenAnswer::State(s) => println!("{}", super::window::state_line(s)),
            ProjectOpenAnswer::Created(c) => pretty(&serde_json::to_value(c).unwrap_or_default()),
        },
        ProjectAnswer::Apply(_)
        | ProjectAnswer::HistoryMark(_)
        | ProjectAnswer::HistoryUnmark(_)
        | ProjectAnswer::HistoryRestore(_) => {
            print_mutation_header(method, r);
        }
        ProjectAnswer::HistoryUndo(a) => {
            print_mutation_header(method, r);
            for l in &a.undone {
                println!("  {l}");
            }
        }
        ProjectAnswer::HistoryRedo(a) => {
            print_mutation_header(method, r);
            for l in &a.redone {
                println!("  {l}");
            }
        }
        ProjectAnswer::HistoryGo(a) => {
            print_mutation_header(method, r);
            match &**a {
                vidcut_commands::HistoryGoAnswer::Undone(u) => {
                    for l in &u.undone {
                        println!("  {l}");
                    }
                }
                vidcut_commands::HistoryGoAnswer::Redone(red) => {
                    for l in &red.redone {
                        println!("  {l}");
                    }
                }
                vidcut_commands::HistoryGoAnswer::At { .. } => {}
            }
        }
        ProjectAnswer::HistoryGet(HistoryGetAnswer::Full(a)) => {
            let total = a.undo_steps + a.redo_steps;
            println!("at step {} of {total}", a.at);
            let now = vidcut_system::time::now_ms();
            for s in &a.steps {
                let n = s.step_number;
                let by = match s.step.by.as_ref() {
                    Some(by) => match by.name.as_deref() {
                        Some(name) => name.to_string(),
                        None => serde_json::to_value(by.kind)
                            .ok()
                            .and_then(|v| v.as_str().map(str::to_uppercase))
                            .unwrap_or_else(|| "-".into()),
                    },
                    None => "-".into(),
                };
                let when = s
                    .step
                    .time
                    .map_or_else(|| "-".into(), |t| vidcut_project::when::ago(t, now));
                println!(
                    "{}{n:>5}  {by:<12}  {when:<16}  {}{}",
                    if n == a.at { '*' } else { ' ' },
                    s.step.label,
                    if s.done { "" } else { "  (undone)" }
                );
            }
        }
        ProjectAnswer::HistoryGet(HistoryGetAnswer::Labels(a)) => {
            pretty(&serde_json::to_value(a).unwrap_or_default());
        }
        ProjectAnswer::RegistersList(a) => {
            print_register_scope("project", a.project.as_deref());
            print_register_scope("global", a.global.as_deref());
        }
        ProjectAnswer::RegistersSave(a) => {
            let verb = if r.dry_run { "would save" } else { "saved" };
            println!(
                "{verb} {} register #{}: {}",
                scope_name(a.scope),
                a.slot,
                a.name
            );
        }
        ProjectAnswer::RegistersPaste(a) => {
            let verb = if r.dry_run { "would paste" } else { "pasted" };
            println!("{verb} {} register #{}", scope_name(a.scope), a.slot);
        }
        ProjectAnswer::RegistersClear(a) => {
            let verb = if r.dry_run { "would clear" } else { "cleared" };
            println!("{verb} {} register #{}", scope_name(a.scope), a.slot);
        }
        ProjectAnswer::PresetsList(list) => {
            for p in list {
                let container = serde_json::to_value(p.container)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                println!(
                    "{:<14} {:<4} {:<16} {}{}",
                    p.name,
                    container,
                    p.title,
                    p.description,
                    if p.quick_export {
                        "  [Quick Export]"
                    } else {
                        ""
                    }
                );
            }
        }
        ProjectAnswer::PresetsSave(a) => {
            println!("saved preset {} ({})", a.preset.name, a.path.display())
        }
        ProjectAnswer::PresetsDelete(a) => println!("deleted preset {}", a.deleted),
        ProjectAnswer::KeysList(a) => {
            let mut group = "";
            for s in &a.shortcuts {
                if s.group_title != group {
                    if !group.is_empty() {
                        println!();
                    }
                    println!("{}", s.group_title);
                    group = &s.group_title;
                }
                println!("  {}", key_line(s));
            }
            println!();
            println!("{}", set_line(&a.set, a.changed));
        }
        ProjectAnswer::KeysSet(a) | ProjectAnswer::KeysReset(a) | ProjectAnswer::KeysUse(a) => {
            print_keys_changed(a);
        }
        ProjectAnswer::KeysSets(a) => {
            for s in &a.sets {
                match s.path.as_deref() {
                    Some(path) => println!("{}  ({})", s.name, path.display()),
                    None => println!("{}  (built in)", s.name),
                }
            }
            for f in &a.refused {
                println!("{} is left out: {}", f.path.display(), f.why);
            }
            println!("{}", set_line(&a.set, a.changed));
        }
        ProjectAnswer::KeysSave(a) => {
            println!("saved key set {} ({})", a.saved, a.path.display());
        }
        ProjectAnswer::KeysDelete(a) => {
            println!("deleted key set {} ({})", a.deleted, a.path.display());
        }
        ProjectAnswer::KeysExport(a) => {
            println!("wrote key set {} to {}", a.exported, a.path.display());
        }
        ProjectAnswer::KeysImport(a) => {
            println!(
                "added key set {} and put it in force ({})",
                a.imported,
                a.path.display()
            );
            match a.unknown_commands.len() {
                0 => {}
                1 => println!("left out 1 command that vidcut does not have"),
                n => println!("left out {n} commands that vidcut does not have"),
            }
            for key in &a.unusable_keys {
                println!("left out a key that vidcut can't use: {key}");
            }
            for c in &a.conflicts {
                let actions: Vec<String> = c
                    .actions
                    .iter()
                    .filter_map(|a| {
                        serde_json::to_value(a)
                            .ok()
                            .and_then(|v| v.as_str().map(str::to_string))
                    })
                    .collect();
                println!("{} is on {}", c.key, actions.join(" and "));
            }
        }
        ProjectAnswer::PreferencesGet(a) => print_preferences(r, &a.inner, &a.ignored, None),
        ProjectAnswer::PreferencesSet(a) => print_preferences(r, a, &[], None),
        ProjectAnswer::PreferencesReset(a) => {
            print_preferences(r, &a.inner, &[], a.backup.as_deref())
        }
        ProjectAnswer::ModelsList(a) => models_list(a),
        ProjectAnswer::ModelsCheck(a) => models_check(a),
        ProjectAnswer::DecodersList(a) => {
            let rows: Vec<[String; 3]> = a
                .decoders
                .iter()
                .map(|d| {
                    let ok = if d.ok {
                        "ok".to_string()
                    } else {
                        format!("no ({})", d.error.as_deref().unwrap_or_default())
                    };
                    [d.decoder.clone(), d.codec.clone(), ok]
                })
                .collect();
            let width = |c: usize| rows.iter().map(|r| r[c].len()).max().unwrap_or(0);
            let (w0, w1) = (width(0), width(1));
            if rows.is_empty() {
                println!("no GPU decoder here");
            }
            for [decoder, codec, ok] in &rows {
                println!("{decoder:<w0$}  {codec:<w1$}  {ok}");
            }
        }
        ProjectAnswer::EncodersList(a) => {
            let rows: Vec<[String; 4]> = a
                .encoders
                .iter()
                .map(|e| {
                    let device = match e.device.as_deref() {
                        None => "-".to_string(),
                        Some(d) if e.kind == EncoderChoice::Nvenc => format!("CUDA device {d}"),
                        Some(d) if d.parse::<u32>().is_ok() => format!("adapter {d}"),
                        Some(d) => d.to_string(),
                    };
                    let ok = if e.ok {
                        "ok".to_string()
                    } else {
                        format!("no ({})", e.error.as_deref().unwrap_or_default())
                    };
                    [e.encoder.clone(), e.pixel.clone(), device, ok]
                })
                .collect();
            let width = |c: usize| rows.iter().map(|r| r[c].len()).max().unwrap_or(0);
            let (w0, w1, w2) = (width(0), width(1), width(2));
            for [encoder, pixel, device, ok] in &rows {
                println!("{encoder:<w0$}  {pixel:<w1$}  {device:<w2$}  {ok}");
            }
        }
        other => pretty(&vidcut_json::answer_to_public_json(
            &vidcut_commands::Answer::Project(other.clone()),
            &r.track_names,
        )),
    }
}

fn pretty(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

fn print_mutation_header(method: &str, r: &Response) {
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

fn removed_at_new_rate(rate: &ProjectRateAnswer) {
    for (n, one) in [
        (rate.dropped_clips, "clip"),
        (rate.dropped_transitions, "transition"),
    ] {
        if n > 0 {
            let s = if n == 1 { "" } else { "s" };
            println!("  removed {n} {one}{s} at the new frame rate");
        }
    }
}

fn summary(r: &Response, s: &ProjectSummaryAnswer) {
    let st = &s.settings;
    let fps = serde_json::to_value(st.fps).unwrap_or_default();
    println!(
        "rev {}  {}x{} at {} fps, {} Hz {} ch, ripple {}",
        s.rev,
        st.width,
        st.height,
        super::rate(&fps),
        st.sample_rate,
        st.channels,
        if st.ripple_on { "on" } else { "off" }
    );
    if st.auto_format {
        println!("format: taken from the first video added");
    }
    let tracks: Vec<String> = s
        .tracks
        .iter()
        .map(|&id| r.track_names.track_name(id))
        .collect();
    println!(
        "duration {} ({} frames); {} media, {} clips, {} markers; tracks {}",
        s.duration_tc,
        s.duration,
        s.media,
        s.clips,
        s.markers,
        tracks.join(" ")
    );
}

fn scope_name(scope: vidcut_commands::RegisterScope) -> &'static str {
    match scope {
        vidcut_commands::RegisterScope::Project => "project",
        vidcut_commands::RegisterScope::Global => "global",
    }
}

fn print_register_scope(scope: &str, entries: Option<&[RegisterEntry]>) {
    let Some(slots) = entries else {
        return;
    };
    for entry in slots {
        if entry.filled {
            let keyframes = serde_json::to_value(entry.keyframes)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_else(|| "maintain".into());
            println!(
                "  {scope:<7} #{}  {:<24} ({} attr, {keyframes})",
                entry.slot,
                entry.name,
                entry.attributes.len()
            );
        } else if let Some(why) = &entry.error {
            println!("  {scope:<7} #{}  <unreadable: {why}>", entry.slot);
        } else {
            println!("  {scope:<7} #{}  <empty>", entry.slot);
        }
    }
}

fn set_line(set: &str, changed: bool) -> String {
    match changed {
        true => format!("in force: {set}, with changes"),
        false => format!("in force: {set}"),
    }
}

fn key_line(s: &ShortcutRow) -> String {
    let keys = match s.keys.is_empty() {
        true => "(no key)".to_string(),
        false => s.keys.join(", "),
    };
    match s.action {
        Some(action) => {
            let name = serde_json::to_value(action)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default();
            format!("{keys:<18} {} ({name})", s.title)
        }
        None => format!("{keys:<18} {}", s.title),
    }
}

fn print_keys_changed(a: &KeysChangedAnswer) {
    if a.changed_keys.is_empty() {
        println!("no key changed");
    }
    for s in &a.changed_keys {
        println!("{}", key_line(s));
    }
    println!("{}", set_line(&a.set, a.changed));
}

fn print_preferences(
    r: &Response,
    a: &PreferencesAnswer,
    ignored: &[String],
    backup: Option<&Path>,
) {
    let mut lines = Vec::new();
    let prefs = serde_json::to_value(&a.preferences).unwrap_or_default();
    flatten("", &prefs, &mut lines);
    for line in lines {
        println!("{line}");
    }
    for key in ignored {
        println!(
            "{key} is left out: it isn't a preference any more, and goes from the file when \
             a preference changes"
        );
    }
    if let Some(b) = backup {
        let verb = if r.dry_run {
            "would be kept in"
        } else {
            "are in"
        };
        println!("the old preferences {verb} {}", b.display());
    }
    for t in &a.themes {
        let from = match (t.error.as_deref(), t.path.as_deref()) {
            (Some(e), _) => format!(", which doesn't load: {e}"),
            (None, Some(path)) => format!(" ({})", path.display()),
            (None, None) => String::new(),
        };
        println!("appearance.theme={} is {}{from}", t.name, t.title);
    }
    for c in &a.proxy_codecs {
        let codec = serde_json::to_value(c.codec)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let plays = match c.plays_on.as_deref() {
            Some(decoder) => format!("the GPU ({decoder})"),
            None => "the CPU".into(),
        };
        println!(
            "proxies.codec={codec} makes proxies with {}, played on {plays}",
            c.uses.as_deref().unwrap_or("nothing that works here")
        );
    }
    for c in &a.cache_codecs {
        let codec = serde_json::to_value(c.codec)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        println!(
            "render_cache.codec={codec} makes the render cache with {}",
            c.uses.as_deref().unwrap_or("nothing that works here")
        );
    }
    let chosen = a.preferences.gpu.device.as_str();
    let found = a.gpu_chosen.as_ref().map(|g| g.id.as_str());
    let in_use = found.or_else(|| a.gpu_automatic.as_ref().map(|g| g.id.as_str()));
    for g in &a.gpus {
        println!(
            "gpu.device={} is {}{}",
            g.id,
            g.name,
            if Some(g.id.as_str()) == in_use {
                " (in use)"
            } else {
                ""
            }
        );
    }
    if !chosen.is_empty() && found.is_none() {
        println!("gpu.device={chosen} isn't here: the automatic GPU is in use");
    }
    let c = &a.cache;
    let limit = match c.limit_mb {
        Some(mb) => format!(", up to {mb} MB"),
        None => ", no limit: the disk's size can't be read".into(),
    };
    println!(
        "cache: {} MB in {} files{limit} ({})",
        c.mb,
        c.files,
        c.path.display()
    );
    println!("({})", a.path.display());
}

fn models_list(a: &ModelsListAnswer) {
    for m in &a.models {
        let bytes: u64 = m.files.iter().map(|f| f.bytes).sum();
        let state = match (m.files.is_empty(), m.files.iter().all(|f| f.present)) {
            (true, _) => "on its company's servers".to_string(),
            (false, true) => format!("{}, here", size(bytes)),
            (false, false) => format!("{}, not downloaded", size(bytes)),
        };
        println!("{:<17} {}: {state}", m.id, m.title);
        if !m.languages.is_empty() {
            println!("{:17}   {} languages", "", m.languages.len());
        }
        for l in &m.limits {
            let source = match &l.source {
                ModelLimitSource::Doc { doc } => doc.as_str(),
                ModelLimitSource::Text(s) => s.as_str(),
            };
            let checked = l
                .checked
                .as_deref()
                .map_or(String::new(), |c| format!(", checked {c}"));
            println!(
                "{:17}   {} {} ({}; {source}{checked})",
                "",
                l.measure,
                number(l.value),
                l.kind
            );
        }
        if let Some(p) = &m.price {
            println!(
                "{:17}   ${:.2}/hour (checked {})",
                "", p.dollars_per_hour, p.checked
            );
        }
    }
    if let Some(rt) = &a.runtime {
        let here = if rt.present { "here" } else { "not downloaded" };
        println!("{} {}: {}, {here}", rt.title, rt.version, size(rt.bytes));
    }
    println!("({})", a.folder.display());
}

fn models_check(a: &ModelsCheckAnswer) {
    let rep = &a.reported;
    let mut said = vec!["SHA-256 matches".to_string()];
    match a.loaded.as_deref() {
        Some(by) => said.push(format!("loaded with {by}")),
        None => said.push("not loaded: vidcut has no load check for it".into()),
    }
    if !rep.languages.is_empty() {
        said.push(format!("{} languages", rep.languages.len()));
    }
    match rep.times {
        Some(Timing::Words) => said.push("word times".into()),
        Some(Timing::Phrases) => said.push("phrase times".into()),
        Some(Timing::Pauses) => said.push("no times".into()),
        None => {}
    }
    if let Some(s) = rep.audio_secs {
        said.push(format!("longest audio {} s", number(s)));
    }
    if let Some(s) = rep.speakers {
        said.push(format!("{} speakers at most", number(s)));
    }
    println!("{}: {}", a.model, said.join("; "));
}
