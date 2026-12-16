use serde_json::Value;

use vidcut_commands::Response;

pub fn print(method: &str, r: &Response, json: bool) {
    if json {
        println!("{}", serde_json::to_string_pretty(r).unwrap_or_default());
        return;
    }
    for w in &r.warnings {
        eprintln!("vidcut: warning: {w}");
    }
    let notes = r.result["notes"].as_array().into_iter().flatten();
    for n in notes.filter_map(Value::as_str) {
        eprintln!("vidcut: {n}");
    }
    if let Some(()) = live(method, r) {
        return;
    }
    let mutation = matches!(
        method.split('.').next(),
        Some(
            "edit"
                | "clip"
                | "marks"
                | "markers"
                | "history"
                | "apply"
                | "media"
                | "multicam"
                | "project"
                | "track"
                | "bins"
                | "picture"
                | "grade"
                | "color_group"
                | "effects"
                | "speed"
                | "generators"
                | "adjustment"
                | "motion"
        )
    ) && !matches!(
        method,
        "generators.list"
            | "media.list"
            | "media.get"
            | "media.details"
            | "media.transcribe"
            | "multicam.layout"
            | "multicam.list"
            | "multicam.rows"
            | "project.get"
            | "project.summary"
            | "project.create"
            | "history.get"
            | "track.list"
            | "bins.list"
            | "marks.get"
            | "markers.list"
            | "markers.export"
            | "index.layouts.list"
            | "index.layouts.save"
            | "index.layouts.use"
            | "index.layouts.delete"
            | "picture.get"
            | "grade.get"
            | "color_group.get"
            | "grade.copy"
            | "grade.window.copy"
            | "motion.list"
    );
    if mutation {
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
        if let Some(media) = r.result.get("media").and_then(Value::as_array) {
            let ids: Vec<&str> = media.iter().filter_map(Value::as_str).collect();
            println!("  media    {}", ids.join(" "));
        }
        if let Some(bin) = r.result.get("bin").and_then(Value::as_str) {
            println!("  bin      {bin}");
        }
        if let Some(media) = r.result.get("unmatched").and_then(Value::as_array) {
            let ids: Vec<&str> = media.iter().filter_map(Value::as_str).collect();
            println!("  no match {}", ids.join(" "));
        }
        for x in r.result["skipped"].as_array().into_iter().flatten() {
            let field = |k: &str| x[k].as_str().unwrap_or_default();
            println!("  skipped  {}: {}", field("path"), field("why"));
        }
        if let Some(tracks) = r.result.get("tracks").and_then(Value::as_array) {
            let ids: Vec<&str> = tracks.iter().filter_map(Value::as_str).collect();
            println!("  tracks   {}", ids.join(" "));
        }
        if let Some(track) = r.result.get("track").and_then(Value::as_str) {
            println!("  on       {track}");
        }
        if method == "project.set" {
            removed_at_new_rate(&r.result);
        }
        if method == "motion.add" {
            println!(
                "  pattern  {} of {}",
                r.result["pattern"],
                r.result["node"].as_str().unwrap_or_default()
            );
        }
        if method == "motion.find" {
            found_paths(&r.result);
        }
        if method == "grade.add" {
            println!("  node     {}", r.result["node"]);
        }
        if method == "motion.track" {
            let v = &r.result;
            let text = |key: &str| v[key].as_str().unwrap_or("-").to_string();
            println!("  pattern  {} ({})", v["pattern"], text("name"));
            println!("  frames   {} to {}", v["first"], v["last"]);
            println!("  score    {}", v["score"]);
            println!("  backward {}", text("backward"));
            println!("  forward  {}", text("forward"));
        }
        if let Some(removed) = r.result.get("removed").and_then(Value::as_array) {
            if let Some(frames) = r.result.get("frames") {
                println!("  removed  {frames} frames in {} parts", removed.len());
                for part in removed {
                    let at = |tc: &str, frame: &str| {
                        part[tc]
                            .as_str()
                            .map_or_else(|| format!("{}f", part[frame]), String::from)
                    };
                    println!(
                        "    {} -> {}  {}",
                        at("start_tc", "start"),
                        at("end_tc", "end"),
                        part["clip"].as_str().unwrap_or_default()
                    );
                }
            } else {
                let ids: Vec<&str> = removed.iter().filter_map(Value::as_str).collect();
                println!("  removed  {}", ids.join(" "));
            }
        }
        if let Some(cuts) = r.result.get("cuts").and_then(Value::as_array) {
            let tcs: Vec<&str> = cuts.iter().filter_map(|c| c["tc"].as_str()).collect();
            println!(
                "  cuts     {}",
                if tcs.is_empty() {
                    "none".into()
                } else {
                    tcs.join(" ")
                }
            );
        }
        if let Some(relinked) = r.result.get("relinked").and_then(Value::as_array) {
            let field = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
            for x in relinked {
                let (id, path) = (field(x, "media"), field(x, "path"));
                match x["why"].as_str() {
                    Some(why) => println!("  relinked {id}  {path}  (not the same file: {why})"),
                    None => println!("  relinked {id}  {path}"),
                }
            }
            for x in r.result["different"].as_array().into_iter().flatten() {
                let (id, path, why) = (field(x, "media"), field(x, "path"), field(x, "why"));
                println!("  differs  {id}  {path}: {why}");
            }
            for x in r.result["not_found"].as_array().into_iter().flatten() {
                println!("  missing  {}  {}", field(x, "media"), field(x, "name"));
            }
        }
        if let Some(undone) = r
            .result
            .get("undone")
            .or_else(|| r.result.get("redone"))
            .and_then(Value::as_array)
        {
            for l in undone {
                println!("  {}", l.as_str().unwrap_or_default());
            }
        }
        return;
    }
    match method {
        "project.create" => {
            let verb = if r.dry_run { "would create" } else { "created" };
            println!(
                "{verb} {}",
                r.result["project"].as_str().unwrap_or_default()
            );
            warnings(&r.result);
        }
        "track.list" => {
            for t in r.result.as_array().into_iter().flatten() {
                let mut flags = Vec::new();
                if let Some(f) = t["format"].as_str().filter(|f| *f != "stereo") {
                    flags.push(f.to_string());
                }
                for key in ["locked", "muted", "solo"] {
                    if t[key] == true {
                        flags.push(key.to_string());
                    }
                }
                if t["solo_safe"] == true {
                    flags.push("solo safe".into());
                }
                if t["video_enabled"] == false {
                    flags.push("video off".into());
                }
                if t["render_cache"] == false {
                    flags.push("excluded from caching".into());
                }
                if let Some(v) = t["volume_db"].as_f64().filter(|v| *v != 0.0) {
                    flags.push(format!("{v:+} dB"));
                }
                println!(
                    "{:<4} {:>4} clip(s)  {}{}",
                    t["id"].as_str().unwrap_or_default(),
                    t["clips"],
                    t["name"]
                        .as_str()
                        .map(|n| format!("{n:?}  "))
                        .unwrap_or_default(),
                    flags.join(", ")
                );
            }
        }
        "bins.list" => {
            for b in r.result.as_array().into_iter().flatten() {
                println!("{}", b.as_str().unwrap_or_default());
            }
        }
        "markers.list" => {
            for k in r.result.as_array().into_iter().flatten() {
                let tc = k["at_tc"]
                    .as_str()
                    .or_else(|| k["start_tc"].as_str())
                    .unwrap_or_default();
                let track = k["track"]
                    .as_str()
                    .map(|t| format!(" [{t}]"))
                    .unwrap_or_default();
                println!(
                    "{} at {tc}{track} {} {}",
                    k["id"].as_str().unwrap_or_default(),
                    k["color"].as_str().unwrap_or_default(),
                    k["name"].as_str().unwrap_or_default()
                );
            }
        }
        "markers.export" => println!(
            "wrote {} marker(s) to {}",
            r.result["markers"].as_u64().unwrap_or(0),
            r.result["out"].as_str().unwrap_or_default()
        ),
        "index.layouts.list" => {
            let active = r.result["active"].as_str();
            if let Some(map) = r.result["layouts"].as_object() {
                for name in map.keys() {
                    let mark = if active == Some(name.as_str()) {
                        "* "
                    } else {
                        "  "
                    };
                    println!("{mark}{name}");
                }
            }
        }
        "index.layouts.save" => println!(
            "saved column layout {}",
            r.result["name"].as_str().unwrap_or_default()
        ),
        "index.layouts.use" => match r.result["active"].as_str() {
            Some(name) => println!("using column layout {name}"),
            None => println!("using default column layout"),
        },
        "index.layouts.delete" => println!(
            "deleted column layout {}",
            r.result["deleted"].as_str().unwrap_or_default()
        ),
        "marks.get" => {
            let tc = |v: &Value| v["tc"].as_str().unwrap_or("-").to_string();
            let res = &r.result;
            println!("in {}  out {}", tc(&res["in"]), tc(&res["out"]));
            if let Some(s) = res.get("source") {
                println!("source in {}  out {}", tc(&s["in"]), tc(&s["out"]));
            }
            if let Some(m) = res["preview"]["mark"].as_str() {
                println!("preview {m} {}", tc(&res["preview"]));
            }
        }
        "timeline.new" | "timeline.duplicate" => {
            let id = r.result["id"].as_str().unwrap_or_default();
            println!("ok {method}: {id}, open (rev {})", r.rev);
        }
        "timeline.open" | "timeline.rename" | "timeline.set" => {
            println!("ok {method} (rev {})", r.rev);
            removed_at_new_rate(&r.result);
        }
        "compound.open" | "compound.close" => {
            let names: Vec<&str> = r.result["path"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v["name"].as_str())
                .collect();
            let trail = if names.is_empty() {
                r.result["name"].as_str().unwrap_or("none").to_string()
            } else {
                names.join(" > ")
            };
            println!("ok {method}: {trail} (rev {})", r.rev);
        }
        "compound.set" => {
            println!(
                "ok {method}: {} {} (rev {})",
                r.result["name"].as_str().unwrap_or_default(),
                r.result["start_tc"].as_str().unwrap_or_default(),
                r.rev
            );
        }
        "timeline.delete" => {
            let deleted: Vec<&str> = (r.result["deleted"].as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                .collect();
            let open = r.result["open"].as_str().unwrap_or("none");
            println!(
                "deleted {}; open: {open} (rev {})",
                deleted.join(", "),
                r.rev
            );
        }
        "render.add" | "render.update" if r.dry_run => {
            let files: Vec<&str> = (r.result["existing"].as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                .collect();
            match files.is_empty() {
                true => println!("dry run: {method}: no output file exists"),
                false => println!("dry run: {method}: {} exists", files.join(", ")),
            }
        }
        "render.add" => {
            let id = r.result["id"].as_str().unwrap_or_default();
            println!("ok {method}: {id} (rev {})", r.rev);
        }
        "render.remove" | "render.clear" => {
            let removed: Vec<&str> = (r.result["removed"].as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                .collect();
            let removed = if removed.is_empty() {
                "none".to_string()
            } else {
                removed.join(", ")
            };
            println!("ok {method}: removed {removed} (rev {})", r.rev);
        }
        "render.update"
        | "render.move"
        | "render.rename"
        | "render.clear_status"
        | "render.ended" => {
            println!("ok {method} (rev {})", r.rev);
        }
        "timeline.list" => {
            let open = r.result["open"].as_str();
            for t in r.result["timelines"].as_array().into_iter().flatten() {
                let id = t["id"].as_str().unwrap_or_default();
                let bin = t["bin"].as_str().filter(|b| !b.is_empty());
                println!(
                    "{} {id} {:?}  {} fps  {}x{}  start {}  {} frame(s){}",
                    if Some(id) == open { "*" } else { " " },
                    t["name"].as_str().unwrap_or_default(),
                    rate(&t["fps"]),
                    t["width"],
                    t["height"],
                    t["start"].as_str().unwrap_or_default(),
                    t["frames"],
                    bin.map(|b| format!("  in {b}")).unwrap_or_default()
                );
            }
        }
        "timeline.import" => {
            let n = |k: &str| r.result[k].as_array().map_or(0, Vec::len);
            let verb = if r.dry_run {
                "would import"
            } else {
                "imported"
            };
            println!(
                "{verb} {} clip(s), {} media, {} marker(s) from {:?} at {} fps (rev {})",
                n("clips"),
                n("media"),
                n("markers"),
                r.result["name"].as_str().unwrap_or_default(),
                rate(&r.result["fps"]),
                r.rev
            );
            let b = &r.result["bundle"];
            if let Some(folder) = b["folder"].as_str() {
                let verb = if b["unpacked"] == true {
                    "media in"
                } else {
                    "would unpack the media into"
                };
                println!(
                    "  {verb} {folder} ({} file(s), {})",
                    b["files"],
                    size(b["bytes"].as_u64().unwrap_or(0))
                );
            }
            warnings(&r.result);
        }
        "export.start" if r.result.get("id").is_some() => {
            println!("{}", job_line(&r.result));
        }
        "export.start" => {
            for o in r.result["outputs"].as_array().into_iter().flatten() {
                if o["format"] == "otio" {
                    println!(
                        "wrote {} ({} clips, {} frames)",
                        o["path"].as_str().unwrap_or_default(),
                        o["clips"],
                        o["frames"]
                    );
                    continue;
                }
                if o["format"] == "otioz" || o["format"] == "otiod" {
                    println!(
                        "wrote {} ({} clips, {} frames, {} media file(s), {})",
                        o["path"].as_str().unwrap_or_default(),
                        o["clips"],
                        o["frames"],
                        o["files"],
                        size(o["bytes"].as_u64().unwrap_or(0))
                    );
                    continue;
                }
                let enc: Vec<&str> = [&o["video_encoder"], &o["audio_encoder"]]
                    .iter()
                    .filter_map(|v| v.as_str())
                    .collect();
                println!(
                    "exported {} ({} frames) with {} in {:.1} s",
                    o["output"].as_str().unwrap_or_default(),
                    o["frames"],
                    enc.join(" + "),
                    o["seconds"].as_f64().unwrap_or(0.0)
                );
                if let Some(n) = o["gpu_frames"].as_i64().filter(|n| *n > 0) {
                    println!("  {n} of the frames decoded and scaled on the GPU");
                }
                if let Some(why) = o["through_memory"].as_str() {
                    println!("  the frames went to the encoder through memory: {why}");
                }
                print_rounded(o);
                for w in o["widened"].as_array().into_iter().flatten() {
                    println!("  {}", w.as_str().unwrap_or_default());
                }
                print_copies(&o["copies"]);
                print_color(&o["color"]);
                print_metadata(&o["metadata"]);
            }
            for u in r.result["upscaled"].as_array().into_iter().flatten() {
                let path = std::path::Path::new(u["path"].as_str().unwrap_or_default());
                let name = path.file_name().unwrap_or(path.as_os_str());
                println!(
                    "  Upscale: {}: {}",
                    name.to_string_lossy(),
                    u["how"].as_str().unwrap_or_default()
                );
            }
            print_notes(&r.result["notes"]);
        }
        "export.plan"
            if matches!(
                r.result["format"].as_str(),
                Some("otio" | "otioz" | "otiod")
            ) =>
        {
            for o in r.result["outputs"].as_array().into_iter().flatten() {
                let media = match o["bytes"].as_u64() {
                    Some(bytes) => format!(", {} media file(s), {}", o["files"], size(bytes)),
                    None => String::new(),
                };
                println!(
                    "{}  {}  frames {}..{} ({} clips{media})",
                    o["format"].as_str().unwrap_or_default(),
                    o["path"].as_str().unwrap_or_default(),
                    o["range"][0],
                    o["range"][1],
                    o["clips"]
                );
            }
            print_notes(&r.result["notes"]);
        }
        "export.plan" => {
            let s = &r.result["settings"];
            println!(
                "preset {}  container {}  video {}  audio {}",
                r.result["preset"].as_str().unwrap_or("custom"),
                s["container"].as_str().unwrap_or_default(),
                match &r.result["video_encoder"] {
                    Value::Null => "none".to_string(),
                    v if v.get("error").is_some() =>
                        format!("unavailable: {}", v["error"].as_str().unwrap_or_default()),
                    v => format!(
                        "{} ({})",
                        v["name"].as_str().unwrap_or_default(),
                        v["pixel"].as_str().unwrap_or_default()
                    ),
                },
                s["audio"]["codec"].as_str().unwrap_or("none")
            );
            for o in r.result["outputs"].as_array().into_iter().flatten() {
                println!(
                    "  {}  frames {}..{} ({} frames, {} video pieces, {} audio lanes)",
                    o["path"].as_str().unwrap_or_default(),
                    o["range"][0],
                    o["range"][1],
                    o["frames"],
                    o["video_pieces"],
                    o["audio_lanes"]
                );
                print_rounded(o);
                print_color(&o["color"]);
                print_metadata(&o["metadata"]);
                for m in o["more"].as_array().into_iter().flatten() {
                    let encoder = &m["video_encoder"];
                    println!(
                        "  and {}  video {}  audio {}",
                        m["path"].as_str().unwrap_or_default(),
                        match encoder["error"].as_str() {
                            Some(e) => format!("unavailable: {e}"),
                            None => format!(
                                "{} ({})",
                                encoder["name"].as_str().unwrap_or_default(),
                                encoder["pixel"].as_str().unwrap_or_default()
                            ),
                        },
                        m["settings"]["audio"]["codec"].as_str().unwrap_or("none")
                    );
                    print_rounded(m);
                    print_color(&m["color"]);
                    print_metadata(&m["metadata"]);
                }
            }
            print_notes(&r.result["notes"]);
        }
        "analyze.silence" | "analyze.black" | "analyze.scenes" => {
            for target in r.result.as_array().into_iter().flatten() {
                let what = match target["clip"].as_str() {
                    Some(c) => format!("{c} ({})", target["track"].as_str().unwrap_or("?")),
                    None => target["media"].as_str().unwrap_or_default().to_string(),
                };
                println!("{what}");
                let items = target
                    .get("ranges")
                    .or_else(|| target.get("cuts"))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if items.is_empty() {
                    println!("  none");
                }
                for i in items {
                    match i.get("score") {
                        Some(score) => println!(
                            "  {}  score {:.1}",
                            i["tc"].as_str().unwrap_or_default(),
                            score.as_f64().unwrap_or(0.0)
                        ),
                        None => println!(
                            "  {} -> {}  ({})",
                            i["start_tc"].as_str().unwrap_or_default(),
                            i["end_tc"].as_str().unwrap_or_default(),
                            i["duration_tc"].as_str().unwrap_or_default()
                        ),
                    }
                }
            }
        }
        "analyze.loudness" => {
            let v = &r.result;
            let db = |k: &str, unit: &str| match v[k].as_f64() {
                Some(x) => format!("{x:.1} {unit}"),
                None => "silent".into(),
            };
            println!(
                "{} integrated, range {:.1} LU, momentary max {}, short max {}, true peak {}, sample peak {} ({} -> {})",
                db("integrated", "LUFS"),
                v["range"].as_f64().unwrap_or(0.0),
                db("momentary_max", "LUFS"),
                db("short_max", "LUFS"),
                db("true_peak", "dBTP"),
                db("sample_peak", "dBFS"),
                v["from_tc"].as_str().unwrap_or_default(),
                v["to_tc"].as_str().unwrap_or_default()
            );
        }
        "analyze.ducking" => {
            let v = &r.result;
            let numbers = |k: &str| -> Vec<f64> {
                v[k].as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_f64)
                    .collect()
            };
            let (sound, dips) = (numbers("source_db"), numbers("duck_db"));
            let every = v["per_second"].as_f64().unwrap_or(1.0);
            let loudest = sound.iter().copied().reduce(f64::max);
            let deepest = dips.iter().copied().fold(0.0, f64::min);
            println!(
                "{}: source peak {}, deepest dip {deepest:.2} dB, ducked {:.2} s ({} -> {})",
                v["track"].as_str().unwrap_or_default(),
                loudest.map_or("none".into(), |x| format!("{x:.1} dBFS")),
                dips.iter().filter(|d| **d < 0.0).count() as f64 / every,
                v["from_tc"].as_str().unwrap_or_default(),
                v["to_tc"].as_str().unwrap_or_default()
            );
        }
        "timeline.boring" => {
            for (title, key) in [("boring", "boring"), ("jump cuts", "jump")] {
                let clips = r.result[key].as_array().cloned().unwrap_or_default();
                println!(
                    "{title}: {}",
                    if clips.is_empty() {
                        "none".into()
                    } else {
                        clips.len().to_string()
                    }
                );
                for c in clips {
                    println!(
                        "  {:<5} {}  {}",
                        c["clip"].as_str().unwrap_or_default(),
                        c["start_tc"].as_str().unwrap_or_default(),
                        c["duration_tc"].as_str().unwrap_or_default()
                    );
                }
            }
        }
        "storyboard.render" => println!(
            "wrote {} ({} pictures, {}x{})",
            r.result["path"].as_str().unwrap_or_default(),
            r.result["cells"].as_array().map_or(0, Vec::len),
            r.result["width"],
            r.result["height"]
        ),
        "frame.render" => println!(
            "wrote {} (frame {}, {}x{})",
            r.result["path"].as_str().unwrap_or_default(),
            r.result["frame"],
            r.result["width"],
            r.result["height"]
        ),
        "frame.scope" => println!(
            "wrote {} ({} of frame {}, {}, {}x{})",
            r.result["path"].as_str().unwrap_or_default(),
            r.result["scope"].as_str().unwrap_or_default(),
            r.result["frame"],
            r.result["colors"].as_str().unwrap_or_default(),
            r.result["width"],
            r.result["height"]
        ),
        "presets.list" => {
            for p in r.result.as_array().into_iter().flatten() {
                println!(
                    "{:<14} {:<4} {:<16} {}{}",
                    p["name"].as_str().unwrap_or_default(),
                    p["container"].as_str().unwrap_or_default(),
                    p["title"].as_str().unwrap_or_default(),
                    p["description"].as_str().unwrap_or_default(),
                    if p["quick_export"] == true {
                        "  [Quick Export]"
                    } else {
                        ""
                    }
                );
            }
        }
        "presets.save" => println!(
            "saved preset {} ({})",
            r.result["preset"]["name"].as_str().unwrap_or_default(),
            r.result["path"].as_str().unwrap_or_default()
        ),
        "presets.delete" => println!(
            "deleted preset {}",
            r.result["deleted"].as_str().unwrap_or_default()
        ),
        "keys.list" => {
            let mut group = "";
            for s in r.result["shortcuts"].as_array().into_iter().flatten() {
                let title = s["group_title"].as_str().unwrap_or_default();
                if title != group {
                    if !group.is_empty() {
                        println!();
                    }
                    println!("{title}");
                    group = title;
                }
                println!("  {}", key_line(s));
            }
            println!();
            println!("{}", set_line(&r.result));
        }
        "keys.set" | "keys.reset" | "keys.use" => {
            let changed = r.result["changed_keys"]
                .as_array()
                .map_or(&[][..], Vec::as_slice);
            if changed.is_empty() {
                println!("no key changed");
            }
            for s in changed {
                println!("{}", key_line(s));
            }
            println!("{}", set_line(&r.result));
        }
        "keys.sets" => {
            for s in r.result["sets"].as_array().into_iter().flatten() {
                let name = s["name"].as_str().unwrap_or_default();
                match s["path"].as_str() {
                    Some(path) => println!("{name}  ({path})"),
                    None => println!("{name}  (built in)"),
                }
            }
            for f in r.result["refused"].as_array().into_iter().flatten() {
                println!(
                    "{} is left out: {}",
                    f["path"].as_str().unwrap_or_default(),
                    f["why"].as_str().unwrap_or_default()
                );
            }
            println!("{}", set_line(&r.result));
        }
        "keys.save" => println!(
            "saved key set {} ({})",
            r.result["saved"].as_str().unwrap_or_default(),
            r.result["path"].as_str().unwrap_or_default()
        ),
        "keys.delete" => println!(
            "deleted key set {} ({})",
            r.result["deleted"].as_str().unwrap_or_default(),
            r.result["path"].as_str().unwrap_or_default()
        ),
        "keys.export" => println!(
            "wrote key set {} to {}",
            r.result["exported"].as_str().unwrap_or_default(),
            r.result["path"].as_str().unwrap_or_default()
        ),
        "keys.import" => {
            println!(
                "added key set {} and put it in force ({})",
                r.result["imported"].as_str().unwrap_or_default(),
                r.result["path"].as_str().unwrap_or_default()
            );
            let listed = |key: &str| {
                r.result[key]
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>())
                    .unwrap_or_default()
            };
            match listed("unknown_commands").len() {
                0 => {}
                1 => println!("left out 1 command that vidcut does not have"),
                n => println!("left out {n} commands that vidcut does not have"),
            }
            for key in listed("unusable_keys") {
                println!("left out a key that vidcut can't use: {key}");
            }
            for c in r.result["conflicts"].as_array().into_iter().flatten() {
                let actions: Vec<&str> = c["actions"]
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                println!(
                    "{} is on {}",
                    c["key"].as_str().unwrap_or_default(),
                    actions.join(" and ")
                );
            }
        }
        "preferences.get" | "preferences.set" | "preferences.reset" => {
            let mut lines = Vec::new();
            flatten("", &r.result["preferences"], &mut lines);
            for line in lines {
                println!("{line}");
            }
            for key in r.result["ignored"].as_array().into_iter().flatten() {
                println!(
                    "{} is left out: it isn't a preference any more, and goes from the file when \
                     a preference changes",
                    key.as_str().unwrap_or_default()
                );
            }
            if let Some(b) = r.result["backup"].as_str() {
                let verb = if r.dry_run {
                    "would be kept in"
                } else {
                    "are in"
                };
                println!("the old preferences {verb} {b}");
            }
            for t in r.result["themes"].as_array().into_iter().flatten() {
                let from = match (t["error"].as_str(), t["path"].as_str()) {
                    (Some(e), _) => format!(", which doesn't load: {e}"),
                    (None, Some(path)) => format!(" ({path})"),
                    (None, None) => String::new(),
                };
                println!(
                    "appearance.theme={} is {}{from}",
                    t["name"].as_str().unwrap_or_default(),
                    t["title"].as_str().unwrap_or_default()
                );
            }
            for c in r.result["proxy_codecs"].as_array().into_iter().flatten() {
                let plays = match c["plays_on"].as_str() {
                    Some(decoder) => format!("the GPU ({decoder})"),
                    None => "the CPU".into(),
                };
                println!(
                    "proxies.codec={} makes proxies with {}, played on {plays}",
                    c["codec"].as_str().unwrap_or_default(),
                    c["uses"].as_str().unwrap_or("nothing that works here")
                );
            }
            for c in r.result["cache_codecs"].as_array().into_iter().flatten() {
                println!(
                    "render_cache.codec={} makes the render cache with {}",
                    c["codec"].as_str().unwrap_or_default(),
                    c["uses"].as_str().unwrap_or("nothing that works here")
                );
            }
            let chosen = r.result["preferences"]["gpu"]["device"]
                .as_str()
                .unwrap_or_default();
            let found = r.result["gpu_chosen"]["id"].as_str();
            let in_use = found.or(r.result["gpu_automatic"]["id"].as_str());
            for g in r.result["gpus"].as_array().into_iter().flatten() {
                let id = g["id"].as_str().unwrap_or_default();
                println!(
                    "gpu.device={id} is {}{}",
                    g["name"].as_str().unwrap_or_default(),
                    if Some(id) == in_use { " (in use)" } else { "" }
                );
            }
            if !chosen.is_empty() && found.is_none() {
                println!("gpu.device={chosen} isn't here: the automatic GPU is in use");
            }
            let c = &r.result["cache"];
            let limit = match c["limit_mb"].as_u64() {
                Some(mb) => format!(", up to {mb} MB"),
                None => ", no limit: the disk's size can't be read".into(),
            };
            println!(
                "cache: {} MB in {} files{limit} ({})",
                c["mb"],
                c["files"],
                c["path"].as_str().unwrap_or_default()
            );
            println!("({})", r.result["path"].as_str().unwrap_or_default());
        }
        "models.list" => {
            for m in r.result["models"].as_array().into_iter().flatten() {
                let files = m["files"].as_array().map_or(&[][..], Vec::as_slice);
                let bytes: u64 = files.iter().filter_map(|f| f["bytes"].as_u64()).sum();
                let state = match (files.is_empty(), files.iter().all(|f| f["present"] == true)) {
                    (true, _) => "on its company's servers".to_string(),
                    (false, true) => format!("{}, here", size(bytes)),
                    (false, false) => format!("{}, not downloaded", size(bytes)),
                };
                println!(
                    "{:<17} {}: {state}",
                    m["id"].as_str().unwrap_or_default(),
                    m["title"].as_str().unwrap_or_default()
                );
                let languages = m["languages"].as_array().map_or(0, Vec::len);
                if languages > 0 {
                    println!("{:17}   {languages} languages", "");
                }
                for l in m["limits"].as_array().into_iter().flatten() {
                    let source = match &l["source"] {
                        Value::Object(o) => o["doc"].as_str().unwrap_or_default().to_string(),
                        s => s.as_str().unwrap_or_default().to_string(),
                    };
                    let checked = l["checked"]
                        .as_str()
                        .map_or(String::new(), |c| format!(", checked {c}"));
                    println!(
                        "{:17}   {} {} ({}; {source}{checked})",
                        "",
                        l["measure"].as_str().unwrap_or_default(),
                        number(l["value"].as_f64().unwrap_or(0.0)),
                        l["kind"].as_str().unwrap_or_default()
                    );
                }
                if let Some(p) = m["price"].as_object() {
                    println!(
                        "{:17}   ${:.2}/hour (checked {})",
                        "",
                        p["dollars_per_hour"].as_f64().unwrap_or(0.0),
                        p["checked"].as_str().unwrap_or_default()
                    );
                }
            }
            let rt = &r.result["runtime"];
            if rt.is_object() {
                let here = if rt["present"] == true {
                    "here"
                } else {
                    "not downloaded"
                };
                println!(
                    "{} {}: {}, {here}",
                    rt["title"].as_str().unwrap_or_default(),
                    rt["version"].as_str().unwrap_or_default(),
                    size(rt["bytes"].as_u64().unwrap_or(0))
                );
            }
            println!("({})", r.result["folder"].as_str().unwrap_or_default());
        }
        "models.check" => {
            let rep = &r.result["reported"];
            let mut said = vec!["SHA-256 matches".to_string()];
            match r.result["loaded"].as_str() {
                Some(by) => said.push(format!("loaded with {by}")),
                None => said.push("not loaded: vidcut has no load check for it".into()),
            }
            if let Some(n) = rep["languages"].as_array().map(Vec::len).filter(|n| *n > 0) {
                said.push(format!("{n} languages"));
            }
            match rep["times"].as_str() {
                Some("words") => said.push("word times".into()),
                Some("phrases") => said.push("phrase times".into()),
                Some(_) => said.push("no times".into()),
                None => {}
            }
            if let Some(s) = rep["audio_secs"].as_f64() {
                said.push(format!("longest audio {} s", number(s)));
            }
            if let Some(s) = rep["speakers"].as_f64() {
                said.push(format!("{} speakers at most", number(s)));
            }
            println!(
                "{}: {}",
                r.result["model"].as_str().unwrap_or_default(),
                said.join("; ")
            );
        }
        "decoders.list" => {
            let rows: Vec<[String; 3]> = r.result["decoders"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|d| {
                    let text = |k: &str| d[k].as_str().unwrap_or_default().to_string();
                    let ok = if d["ok"] == true {
                        "ok".to_string()
                    } else {
                        format!("no ({})", text("error"))
                    };
                    [text("decoder"), text("codec"), ok]
                })
                .collect();
            let width = |c: usize| rows.iter().map(|r| r[c].len()).max().unwrap_or(0);
            let (w0, w1) = (width(0), width(1));
            for [decoder, codec, ok] in &rows {
                println!("{decoder:<w0$}  {codec:<w1$}  {ok}");
            }
            if rows.is_empty() {
                println!("no GPU decoder here");
            }
        }
        "plugins.list" | "plugins.rescan" => {
            let rows: Vec<[String; 5]> = r.result["plugins"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| {
                    let text = |k: &str| p[k].as_str().unwrap_or_default().to_string();
                    [
                        text("name"),
                        text("format").to_ascii_uppercase(),
                        text("category"),
                        text("status"),
                        text("id"),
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
            if let Some(failed) = r.result["failed"].as_array()
                && !failed.is_empty()
            {
                println!("failed ({}):", failed.len());
                for f in failed {
                    println!(
                        "  {} ({}): {}",
                        f["name"].as_str().unwrap_or_default(),
                        f["format"].as_str().unwrap_or_default(),
                        f["error"].as_str().unwrap_or_default()
                    );
                }
            }
        }
        "plugins.params" => {
            let name = r.result["name"].as_str().unwrap_or_default();
            let fmt = r.result["format"]
                .as_str()
                .unwrap_or_default()
                .to_ascii_uppercase();
            println!("{name} ({fmt})");
            let rows: Vec<[String; 5]> = r.result["params"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| {
                    let id = p["id"].as_u64().map_or_else(String::new, |v| v.to_string());
                    let pname = p["name"].as_str().unwrap_or_default().to_string();
                    let units = p["units"].as_str().unwrap_or_default().to_string();
                    let def = p["default"].as_f64().map_or_else(String::new, number);
                    let range = format!(
                        "{}..{}",
                        p["min"].as_f64().map_or_else(String::new, number),
                        p["max"].as_f64().map_or_else(String::new, number)
                    );
                    [id, pname, range, def, units]
                })
                .collect();
            let width = |c: usize| rows.iter().map(|r| r[c].len()).max().unwrap_or(0);
            let (w0, w1, w2, w3) = (width(0), width(1), width(2), width(3));
            for [id, pname, range, def, units] in &rows {
                println!("  {id:>w0$}  {pname:<w1$}  {range:<w2$}  default {def:<w3$}  {units}");
            }
        }
        "encoders.list" => {
            let rows: Vec<[String; 4]> = r.result["encoders"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|e| {
                    let text = |k: &str| e[k].as_str().unwrap_or_default().to_string();
                    let device = match e["device"].as_str() {
                        None => "-".to_string(),
                        Some(d) if e["kind"] == "nvenc" => format!("CUDA device {d}"),
                        Some(d) if d.parse::<u32>().is_ok() => format!("adapter {d}"),
                        Some(d) => d.to_string(),
                    };
                    let ok = if e["ok"] == true {
                        "ok".to_string()
                    } else {
                        format!("no ({})", text("error"))
                    };
                    [text("encoder"), text("pixel"), device, ok]
                })
                .collect();
            let width = |c: usize| rows.iter().map(|r| r[c].len()).max().unwrap_or(0);
            let (w0, w1, w2) = (width(0), width(1), width(2));
            for [encoder, pixel, device, ok] in &rows {
                println!("{encoder:<w0$}  {pixel:<w1$}  {device:<w2$}  {ok}");
            }
        }
        "proxy.generate" => {
            let proxies = r.result["proxies"].as_array().cloned().unwrap_or_default();
            let verb = if r.dry_run { "would write" } else { "proxy" };
            if proxies.is_empty() {
                println!("no video to proxy (rev {})", r.rev);
            }
            for p in proxies {
                println!(
                    "{verb} {}  {}  {}x{} (rev {})",
                    p["media"].as_str().unwrap_or_default(),
                    p["path"].as_str().unwrap_or_default(),
                    p["width"],
                    p["height"],
                    r.rev
                );
                if let Some(how) = p["made_with"].as_str() {
                    println!("  {how}");
                }
                print_copies(&p["copies"]);
            }
        }
        "analyze.words" => {
            let v = &r.result;
            for w in v["warnings"].as_array().into_iter().flatten() {
                eprintln!("vidcut: warning: {}", w.as_str().unwrap_or_default());
            }
            let print_words = |words: &Value| {
                for w in words.as_array().into_iter().flatten() {
                    println!(
                        "  {}f–{}f  {}",
                        w["start"],
                        w["end"],
                        w["text"].as_str().unwrap_or_default()
                    );
                }
            };
            match v.as_array() {
                Some(each) => {
                    for e in each {
                        let of = match e["clip"].as_str() {
                            Some(clip) => {
                                format!("{clip} on {}", e["track"].as_str().unwrap_or(""))
                            }
                            None => e["media"].as_str().unwrap_or_default().to_string(),
                        };
                        println!(
                            "{of}: {} word(s), {}, language {}",
                            e["words"].as_array().map_or(0, Vec::len),
                            e["model"].as_str().unwrap_or_default(),
                            e["language"].as_str().unwrap_or("not told")
                        );
                        print_words(&e["words"]);
                    }
                }
                None => {
                    println!(
                        "{} word(s), {} on {}, language {}",
                        v["words"].as_array().map_or(0, Vec::len),
                        v["model"].as_str().unwrap_or_default(),
                        v["device"].as_str().unwrap_or_default(),
                        v["language"].as_str().unwrap_or("not told")
                    );
                    print_words(&v["words"]);
                }
            }
        }
        "media.transcribe" => {
            for m in r.result["media"].as_array().into_iter().flatten() {
                for w in m["warnings"].as_array().into_iter().flatten() {
                    eprintln!("vidcut: warning: {}", w.as_str().unwrap_or_default());
                }
                println!(
                    "{}: {} word(s), {} on {}, language {}{}",
                    m["media"].as_str().unwrap_or_default(),
                    m["words"],
                    m["model"].as_str().unwrap_or_default(),
                    m["device"].as_str().unwrap_or_default(),
                    m["language"].as_str().unwrap_or("not told"),
                    speakers_by(m)
                );
            }
            let known = r.result["matched_known"].as_array().map_or(0, Vec::len);
            let clips = r.result["matched_clips"].as_array().map_or(0, Vec::len);
            if known + clips > 0 {
                println!("  matched {known} known voice(s), {clips} cross-clip speaker(s)");
            }
        }
        "speakers.match" => {
            let v = &r.result;
            let known = v["known"].as_array().map_or(0, Vec::len);
            let matched = v["matched"].as_array().map_or(0, Vec::len);
            let cues = v["cues"].as_u64().unwrap_or(0);
            let verb = if r.dry_run { "would match" } else { "matched" };
            println!(
                "{verb} {known} known voice(s) and {matched} cross-clip speaker(s) ({cues} cue(s) updated, rev {})",
                r.rev
            );
            for m in v["known"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(v["matched"].as_array().into_iter().flatten())
            {
                println!(
                    "  {}/{}/{} -> {} ({:.2})",
                    m["media"].as_str().unwrap_or_default(),
                    m["stream"],
                    m["speaker"],
                    m["name"].as_str().unwrap_or_default(),
                    m["score"].as_f64().unwrap_or_default()
                );
            }
        }
        "speakers.reset" => {
            let verb = if r.dry_run { "would reset" } else { "reset" };
            println!("{verb} speaker data (rev {})", r.rev);
        }
        "voices.list" => {
            let voices = r.result["voices"].as_array();
            if voices.is_none_or(Vec::is_empty) {
                println!("no known voices");
            } else {
                for v in voices.into_iter().flatten() {
                    println!(
                        "  {:<5} {:<20} {} sample(s), {:.1} s{}",
                        v["id"].as_str().unwrap_or_default(),
                        v["name"].as_str().unwrap_or_default(),
                        v["samples"],
                        v["secs"].as_f64().unwrap_or_default(),
                        v["color"]
                            .as_str()
                            .map(|c| format!("  {c}"))
                            .unwrap_or_default()
                    );
                }
            }
        }
        "voices.save" => {
            let v = &r.result["voice"];
            let verb = match (r.dry_run, r.result["created"].as_bool().unwrap_or(false)) {
                (true, true) => "would save new known voice",
                (true, false) => "would update known voice",
                (false, true) => "saved known voice",
                (false, false) => "updated known voice",
            };
            println!(
                "{verb} {} ({}): {} sample(s), {:.1} s",
                v["name"].as_str().unwrap_or_default(),
                v["id"].as_str().unwrap_or_default(),
                v["samples"],
                v["secs"].as_f64().unwrap_or_default()
            );
        }
        "voices.rename" => {
            let v = &r.result["voice"];
            let verb = if r.dry_run { "would update" } else { "updated" };
            println!(
                "{verb} known voice {} ({})",
                v["name"].as_str().unwrap_or_default(),
                v["id"].as_str().unwrap_or_default()
            );
        }
        "voices.remove" => {
            let v = &r.result["removed"];
            let verb = if r.dry_run { "would remove" } else { "removed" };
            println!(
                "{verb} known voice {} ({})",
                v["name"].as_str().unwrap_or_default(),
                v["id"].as_str().unwrap_or_default()
            );
        }
        "edit.ripple_delete_words" => {
            let verb = if r.dry_run { "would cut" } else { "cut" };
            println!(
                "{verb} {} frame(s) in {} span(s) (rev {})",
                r.result["frames"],
                r.result["removed"].as_array().map_or(0, Vec::len),
                r.rev
            );
            for part in r.result["removed"].as_array().into_iter().flatten() {
                println!("  {}f–{}f", part["start"], part["end"]);
            }
        }
        "subtitles.transcribe" => {
            let v = &r.result;
            for w in v["warnings"].as_array().into_iter().flatten() {
                eprintln!("vidcut: warning: {}", w.as_str().unwrap_or_default());
            }
            let cues = v["cues"].as_array().map_or(0, Vec::len);
            let verb = if r.dry_run { "would add" } else { "added" };
            match v["track"].as_str() {
                Some(track) => println!("{verb} {cues} cue(s) on {track} (rev {})", r.rev),
                None => println!("no speech found (rev {})", r.rev),
            }
            let timing = match v["timing"].as_str() {
                Some("words") => "its words",
                Some("phrases") => "its phrases",
                _ => "the pauses",
            };
            println!(
                "  {} on {}, language {}{}, timed by {timing}, {} piece(s) of up to {:.0} s",
                v["model"].as_str().unwrap_or_default(),
                v["device"].as_str().unwrap_or_default(),
                v["language"].as_str().unwrap_or("not told"),
                speakers_by(v),
                v["pieces"],
                v["longest_piece"].as_f64().unwrap_or_default()
            );
        }
        "subtitles.time_words" => {
            let v = &r.result;
            for w in v["warnings"].as_array().into_iter().flatten() {
                eprintln!("vidcut: warning: {}", w.as_str().unwrap_or_default());
            }
            println!(
                "timed {} cue(s) on {}: {} of {} word(s) matched the speech (rev {})",
                v["cues"],
                v["track"].as_str().unwrap_or_default(),
                v["matched"],
                v["words"],
                r.rev
            );
            if let Some(u) = v["unmatched"].as_array().filter(|u| !u.is_empty()) {
                let ids: Vec<&str> = u.iter().filter_map(Value::as_str).collect();
                println!("  no word heard, spread: {}", ids.join(", "));
            }
        }
        "subtitles.retime" => {
            let v = &r.result;
            for w in v["warnings"].as_array().into_iter().flatten() {
                eprintln!("vidcut: warning: {}", w.as_str().unwrap_or_default());
            }
            let verb = if r.dry_run { "would move" } else { "moved" };
            println!(
                "{verb} {} of {} cue(s) on {}: {} (rev {})",
                v["moved"],
                v["cues"],
                v["track"].as_str().unwrap_or_default(),
                retime_correction(&v["correction"]),
                r.rev
            );
            let s = &v["speech"];
            if s.is_object() {
                println!(
                    "  speech: {}, scoring {} against {} at {}: {} times as high, {} needed",
                    retime_secs(&s["offset"]),
                    s["peak"],
                    s["rival"],
                    retime_secs(&s["rival_offset"]),
                    s["clarity"]
                        .as_f64()
                        .map_or("far".into(), |c| format!("{c:.2}")),
                    s["needed"]
                );
            }
            let w = &v["words"];
            if w.is_object() {
                let matched = w["matched"].as_u64().unwrap_or(0);
                println!(
                    "  words: {matched} of {} cue(s) matched, heard by {} on {}, language {}",
                    v["cues"],
                    w["model"].as_str().unwrap_or_default(),
                    w["device"].as_str().unwrap_or_default(),
                    w["language"].as_str().unwrap_or("not told")
                );
                if w["speech_errors"].is_object() {
                    println!(
                        "  after the speech's offset: {}",
                        retime_errors(&w["speech_errors"])
                    );
                }
                if v["correction"]["errors"].is_object() {
                    println!(
                        "  after the correction: {}",
                        retime_errors(&v["correction"]["errors"])
                    );
                }
            }
        }
        "proxy.remove" => {
            let cleared = r.result["cleared"].as_array().cloned().unwrap_or_default();
            let ids: Vec<&str> = cleared.iter().filter_map(|v| v.as_str()).collect();
            let verb = if r.dry_run { "would remove" } else { "removed" };
            println!(
                "{verb} {} proxy file(s){} (rev {})",
                ids.len(),
                if ids.is_empty() {
                    String::new()
                } else {
                    format!(": {}", ids.join(" "))
                },
                r.rev
            );
        }
        "timeline.get" => timeline(&r.result),
        "media.list" => media_list(&r.result),
        "media.details" => media_details(&r.result),
        "project.summary" => summary(&r.result),
        "timeline.at" => {
            println!(
                "{} ({})",
                r.result["at_tc"].as_str().unwrap_or_default(),
                r.result["at"]
            );
            for c in r.result["clips"].as_array().into_iter().flatten() {
                println!(
                    "  {} {}  source frame {}",
                    c["track"].as_str().unwrap_or_default(),
                    clip_line(c),
                    c["source_frame"]
                );
            }
        }
        "picture.get" => {
            let v = &r.result;
            let pair = |k: &str| {
                let n = |i: usize| v[k][i].as_f64().unwrap_or_default();
                format!("{}, {}", n(0), n(1))
            };
            let crop = &v["crop"];
            let side = |k: &str| crop[k].as_f64().unwrap_or_default();
            println!(
                "{}  position {}  zoom {}  rotation {}°  anchor {}  pitch {}  yaw {}",
                v["clip"].as_str().unwrap_or_default(),
                pair("position"),
                pair("zoom"),
                v["rotation"].as_f64().unwrap_or_default(),
                pair("anchor"),
                v["pitch"].as_f64().unwrap_or_default(),
                v["yaw"].as_f64().unwrap_or_default(),
            );
            let flips: Vec<&str> = [
                ("flip_horizontal", "horizontal"),
                ("flip_vertical", "vertical"),
            ]
            .into_iter()
            .filter(|(k, _)| v[*k] == true)
            .map(|(_, name)| name)
            .collect();
            if !flips.is_empty() {
                println!("  flipped {}", flips.join(" and "));
            }
            println!(
                "  crop left {}  right {}  top {}  bottom {}  softness {}",
                side("left"),
                side("right"),
                side("top"),
                side("bottom"),
                side("softness")
            );
            println!(
                "  composite {}  opacity {}",
                v["composite_mode"].as_str().unwrap_or("normal"),
                v["opacity"].as_f64().unwrap_or_default()
            );
            let distortion = v["distortion"].as_f64().unwrap_or_default();
            let lens_off = v["lens_correction_off"] == true;
            if distortion != 0.0 || lens_off {
                let state = if lens_off { " (off)" } else { "" };
                println!("  lens distortion {distortion}{state}");
            }
            let z = &v["dynamic_zoom"];
            if z.is_object() {
                let end = |k: &str| {
                    let b = &z[k];
                    let n = |i: usize| b["center"][i].as_f64().unwrap_or_default();
                    format!(
                        "{} at {}, {}",
                        b["size"].as_f64().unwrap_or_default(),
                        n(0),
                        n(1)
                    )
                };
                println!(
                    "  dynamic zoom from {} to {}  {}",
                    end("start"),
                    end("end"),
                    z["ease"].as_str().unwrap_or_default()
                );
            }
            for (i, e) in v["effects"].as_array().into_iter().flatten().enumerate() {
                let values = match e["kind"].as_str() {
                    Some("mosaic_blur") => mosaic_values(e),
                    Some("glow") => glow_values(e),
                    Some("film_grain") => grain_values(e),
                    Some("vignette") => vignette_values(e),
                    Some("sharpen") => sharpen_values(e),
                    _ => gaussian_values(e),
                };
                println!(
                    "  effect {i} {}{}  {values}  blend {}{}{}",
                    e["kind"].as_str().unwrap_or_default(),
                    if e["on"] == true { "" } else { " (off)" },
                    effect_number(e, "blend"),
                    if e["use_alpha"] == true {
                        ""
                    } else {
                        "  alpha not used"
                    },
                    if e["render_cache"] == true {
                        "  render cache"
                    } else {
                        ""
                    },
                );
            }
        }
        "timeline.edit_points" => {
            for p in r.result.as_array().into_iter().flatten() {
                println!("{}  {}", p["tc"].as_str().unwrap_or_default(), p["frame"]);
            }
        }
        "history.get" => {
            let v = &r.result;
            let at = v["at"].as_u64().unwrap_or(0);
            let total =
                v["undo_steps"].as_u64().unwrap_or(0) + v["redo_steps"].as_u64().unwrap_or(0);
            println!("at step {at} of {total}");
            let now = vidcut_project::when::now_ms();
            for s in v["steps"].as_array().into_iter().flatten() {
                let n = s["step"].as_u64().unwrap_or(0);
                let by = match (s["by"]["name"].as_str(), s["by"]["kind"].as_str()) {
                    (Some(name), _) => name.to_string(),
                    (None, Some(kind)) => kind.to_uppercase(),
                    _ => "-".into(),
                };
                let when = s["time"]
                    .as_u64()
                    .map_or_else(|| "-".into(), |t| vidcut_project::when::ago(t, now));
                println!(
                    "{}{n:>5}  {by:<12}  {when:<16}  {}{}",
                    if n == at { '*' } else { ' ' },
                    s["label"].as_str().unwrap_or_default(),
                    if s["done"] == true { "" } else { "  (undone)" }
                );
            }
        }
        _ => println!(
            "{}",
            serde_json::to_string_pretty(&r.result).unwrap_or_default()
        ),
    }
}

fn removed_at_new_rate(result: &Value) {
    for (key, one) in [
        ("dropped_clips", "clip"),
        ("dropped_transitions", "transition"),
    ] {
        if let Some(n) = result[key].as_u64().filter(|&n| n > 0) {
            let s = if n == 1 { "" } else { "s" };
            println!("  removed {n} {one}{s} at the new frame rate");
        }
    }
}

fn effect_number(e: &Value, key: &str) -> f64 {
    e[key].as_f64().unwrap_or_default()
}

fn gaussian_values(e: &Value) -> String {
    let n = |k: &str| effect_number(e, k);
    let list = |k: &str| number_list(e, k);
    let strength = match e["split"] == true {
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
        e["border"].as_str().unwrap_or_default(),
    )
}

fn number_list(e: &Value, key: &str) -> String {
    let all: Vec<String> = e[key]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| x.as_f64().unwrap_or_default().to_string())
        .collect();
    all.join(", ")
}

fn glow_values(e: &Value) -> String {
    let n = |k: &str| effect_number(e, k);
    let s = |k: &str| e[k].as_str().unwrap_or_default().to_string();
    let second = match e["secondary"] == true {
        true => format!(
            "  secondary gain {} spread {} color {}",
            n("secondary_gain"),
            n("secondary_spread"),
            number_list(e, "secondary_color"),
        ),
        false => String::new(),
    };
    let atmosphere = match e["atmosphere"] == true {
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
        if e["invert"] == true {
            "  inverted"
        } else {
            ""
        },
    )
}

fn grain_values(e: &Value) -> String {
    let n = |k: &str| effect_number(e, k);
    let s = |k: &str| e[k].as_str().unwrap_or_default().to_string();
    let on = |k: &str, text: &'static str| if e[k] == true { text } else { "" };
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

fn mosaic_values(e: &Value) -> String {
    let n = |k: &str| effect_number(e, k);
    let at = |i: usize| e["position"][i].as_f64().unwrap_or_default();
    format!(
        "pixel frequency {}  smooth strength {}  {} cells  aliasing {}  offset {}, {}  aspect {}  position {}, {}  border {}{}{}{}",
        n("pixel_frequency"),
        n("smooth_strength"),
        e["cell_shape"].as_str().unwrap_or_default(),
        n("aliasing"),
        n("x_offset"),
        n("y_offset"),
        n("aspect"),
        at(0),
        at(1),
        e["border"].as_str().unwrap_or_default(),
        if e["antialias"] == true {
            "  antialias"
        } else {
            ""
        },
        if e["blur_alpha"] == true {
            ""
        } else {
            "  alpha not blurred"
        },
        if e["whole_cells"] == true {
            "  whole cells only"
        } else {
            ""
        },
    )
}

fn vignette_values(e: &Value) -> String {
    let n = |k: &str| effect_number(e, k);
    let at = |k: &str, i: usize| e[k][i].as_f64().unwrap_or_default();
    format!(
        "{}  {}  size {}  rotation {}  anamorphism {}  center {}, {}  softness {}  transparency {}  color {}, {}, {}  {}",
        e["operating_mode"].as_str().unwrap_or_default(),
        e["border_shape"].as_str().unwrap_or_default(),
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
        e["composite_type"].as_str().unwrap_or_default(),
    )
}

fn sharpen_values(e: &Value) -> String {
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

fn loudness_line(v: &Value) -> String {
    let absolute = v["absolute"] == true;
    let target = v["target"]
        .as_f64()
        .unwrap_or(vidcut_project::loudness::TARGET);
    let unit = if absolute { "LUFS" } else { "LU" };
    let shown = |k: &str| match v[k].as_f64() {
        Some(x) if absolute => format!("{x:.1}"),
        Some(x) => format!("{:+.1}", x - target),
        None => "--".into(),
    };
    let peak = match v["true_peak"].as_f64() {
        Some(x) => format!("{x:.1} dBTP"),
        None => "--".into(),
    };
    format!(
        "{} ({unit}, 0 LU = {target:.1} LUFS): M {} (max {}), short {} (max {}), range {:.1} LU, integrated {}, true peak {peak}",
        if v["running"] == true {
            "running"
        } else {
            "paused"
        },
        shown("momentary"),
        shown("momentary_max"),
        shown("short"),
        shown("short_max"),
        v["range"].as_f64().unwrap_or(0.0),
        shown("integrated"),
    )
}

fn live(method: &str, r: &Response) -> Option<()> {
    let v = &r.result;
    match method {
        "player.state"
        | "player.play"
        | "player.pause"
        | "player.toggle"
        | "player.seek"
        | "player.step"
        | "player.mute"
        | "player.audio_scrubbing"
        | "player.post_roll"
        | "player.loop"
        | "player.bounds"
        | "viewer.set"
        | "viewer.load"
        | "viewer.match_frame"
        | "viewer.swap"
        | "viewer.guides"
        | "viewer.scopes"
        | "project.open" => {
            if method == "viewer.guides" {
                println!(
                    "guides: {}",
                    serde_json::to_string(&v["guides"]).unwrap_or_default()
                );
            } else if method == "viewer.scopes" {
                println!(
                    "scopes: {}",
                    serde_json::to_string(&v["scopes"]).unwrap_or_default()
                );
            } else {
                println!("{}", state_line(v));
            }
        }
        "loudness.get" | "loudness.set" | "loudness.reset" => println!("{}", loudness_line(v)),
        "player.stats" => {
            println!("{}", state_line(v));
            let stats = serde_json::from_value::<vidcut_bridge::PlayerStats>(v["stats"].clone());
            for (heading, rows) in stats.iter().flat_map(|s| s.groups()) {
                println!("  {heading}");
                for (label, fact) in rows {
                    println!("    {label:<12}  {fact}");
                }
            }
        }
        "gui.screenshot" => println!(
            "wrote {} ({}x{})",
            v["path"].as_str().unwrap_or_default(),
            v["width"],
            v["height"]
        ),
        "gui.log" => {
            for e in v.as_array().into_iter().flatten() {
                let status = match e["error"].as_str() {
                    Some(err) => format!("  ERROR {err}"),
                    None => String::new(),
                };
                println!(
                    "#{:<5} {:<7} {}{}",
                    e["seq"],
                    e["origin"].as_str().unwrap_or_default(),
                    e["summary"].as_str().unwrap_or_default(),
                    status
                );
            }
        }
        "selection.get" | "selection.set" => {
            let ids = |k: &str| {
                v[k].as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "-".into())
            };
            println!(
                "clips {}  cues {}  media {}  thumbnails {}  ranges {}  edit {}",
                ids("clips"),
                ids("cues"),
                ids("media"),
                ids("thumbnails"),
                v["ranges"].as_array().map_or(0, Vec::len),
                edit_point(&v["edit"])
            );
            println!("edits {}", edit_points(&v["edits"]));
        }
        "edit.copy" | "edit.copy_ranges" => println!(
            "copied {} clip(s); paste with `vidcut edit paste` (GUI) or --clips",
            v["clips"].as_array().map_or(0, Vec::len)
        ),
        "gui.quit" | "gui.window" | "gui.trim_editor" | "gui.dynamic_trim" => {
            println!("ok {method}")
        }
        "gui.layout.lock" => {
            println!(
                "layout {}",
                if v["locked"] == true {
                    "locked"
                } else {
                    "unlocked"
                }
            );
        }
        "gui.layout.list" => {
            let layouts: Vec<&str> = v["layouts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let active = v["active"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("-");
            println!(
                "active {active}, locked {}: {}",
                if v["locked"] == true { "yes" } else { "no" },
                if layouts.is_empty() {
                    "-".to_string()
                } else {
                    layouts.join(", ")
                }
            );
        }
        "gui.layout.save" | "gui.layout.load" | "gui.layout.delete" | "gui.layout.reset" => {
            let name = v["name"]
                .as_str()
                .or_else(|| v["deleted"].as_str())
                .unwrap_or("default");
            println!("ok {method} {name}");
        }
        "gui.inspector.pin" => {
            let clip = v["clip"].as_str().unwrap_or("selection");
            match (r.dry_run, v["pinned"] == true) {
                (true, true) => println!("would pin inspector to {clip}"),
                (true, false) => println!("would unpin inspector"),
                (false, true) => println!("inspector pinned to {clip}"),
                (false, false) => println!("inspector unpinned"),
            }
        }
        "registers.list" => {
            for (scope, key) in [("project", "project"), ("global", "global")] {
                let Some(slots) = v[key].as_array() else {
                    continue;
                };
                for entry in slots {
                    let slot = entry["slot"].as_u64().unwrap_or_default();
                    if entry["filled"] == true {
                        let attrs = entry["attributes"].as_array().map_or(0, Vec::len);
                        println!(
                            "  {scope:<7} #{slot}  {:<24} ({attrs} attr, {})",
                            entry["name"].as_str().unwrap_or_default(),
                            entry["keyframes"].as_str().unwrap_or("maintain")
                        );
                    } else if let Some(why) = entry["error"].as_str() {
                        println!("  {scope:<7} #{slot}  <unreadable: {why}>");
                    } else {
                        println!("  {scope:<7} #{slot}  <empty>");
                    }
                }
            }
        }
        "registers.save" => {
            let verb = if r.dry_run { "would save" } else { "saved" };
            println!(
                "{verb} {} register #{}: {}",
                v["scope"].as_str().unwrap_or("project"),
                v["slot"].as_u64().unwrap_or_default(),
                v["name"].as_str().unwrap_or_default()
            );
        }
        "registers.paste" => {
            let verb = if r.dry_run { "would paste" } else { "pasted" };
            println!(
                "{verb} {} register #{}",
                v["scope"].as_str().unwrap_or("project"),
                v["slot"].as_u64().unwrap_or_default()
            );
        }
        "registers.clear" => {
            let verb = if r.dry_run { "would clear" } else { "cleared" };
            println!(
                "{verb} {} register #{}",
                v["scope"].as_str().unwrap_or("project"),
                v["slot"].as_u64().unwrap_or_default()
            );
        }
        "gui.state"
        | "gui.show"
        | "gui.close"
        | "gui.viewer_overlay"
        | "gui.target"
        | "gui.timeline"
        | "gui.stacked_timelines"
        | "gui.audio_zoom"
        | "gui.offline_ref"
        | "gui.workspace"
        | "gui.page"
        | "gui.nodes"
        | "gui.grade_nodes"
        | "gui.node_view"
        | "gui.gallery"
        | "gui.viewers"
        | "gui.page_time"
        | "gui.keyframes" => {
            let t = &v["timeline"];
            let nodes: Vec<&str> = v["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let grade_nodes: Vec<String> = v["grade_nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(Value::to_string)
                .collect();
            println!("page {}", v["page"].as_str().unwrap_or("-"));
            println!(
                "effects clip {}, nodes {}, active {}",
                v["clip"].as_str().unwrap_or("-"),
                if nodes.is_empty() {
                    "-".to_string()
                } else {
                    nodes.join(" ")
                },
                v["node"].as_str().unwrap_or("-")
            );
            let viewers = &v["viewers"];
            println!(
                "effects viewers left {}, right {}, shown {}",
                viewers["left"].as_str().unwrap_or("-"),
                viewers["right"].as_str().unwrap_or("-"),
                viewers["shown"].as_str().unwrap_or("-")
            );
            println!(
                "color grade {}, palette {} ({}), window {}, nodes {}, current {}",
                v["grade"].as_str().unwrap_or("-"),
                v["palette"].as_str().unwrap_or("-"),
                v["primaries"].as_str().unwrap_or("-"),
                v["window"],
                if grade_nodes.is_empty() {
                    "-".to_string()
                } else {
                    grade_nodes.join(" ")
                },
                v["grade_node"]
                    .as_u64()
                    .map_or("-".into(), |n| n.to_string())
            );
            let on = |k: &str| if t[k] == true { "on" } else { "off" };
            let windows: Vec<&str> = v["windows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let time = &v["time"];
            if time.is_object() {
                println!(
                    "effects playhead {} (source {}..{}, In {}, Out {}), speed {}, loop {}",
                    time["at"],
                    time["first"],
                    time["last"],
                    time["in"],
                    time["out"],
                    time["speed"],
                    match (time["loop"] == true, time["ping_pong"] == true) {
                        (false, _) => "off",
                        (true, false) => "on",
                        (true, true) => "ping pong",
                    }
                );
            }
            println!("edit {}", edit_point(&v["edit"]));
            println!("edits {}", edit_points(&v["edits"]));
            println!("target {}", v["target"].as_str().unwrap_or("-"));
            println!(
                "timeline zoom {} px/frame, fixed playhead {}, snap {}, trim to audio {}, linked selection {}, safe edit {}",
                t["zoom"],
                on("fixed_playhead"),
                on("snap"),
                on("trim_to_audio"),
                on("linked_selection"),
                on("safe_edit")
            );
            println!(
                "clips show names {}, durations {}, status {}, pictures as {}, waveforms {}",
                on("names"),
                on("durations"),
                on("status"),
                t["clip_view"].as_str().unwrap_or("-"),
                on("waveforms")
            );
            println!(
                "edit page tracks: video {} pt, audio {} pt, subtitles {}, fixed playhead at {}",
                t["video_height"],
                t["audio_height"],
                on("subtitle_tracks"),
                t["fixed_at"]
            );
            println!(
                "waveforms: style {}, non-rectified {}, full {}, borders {}, zoom {}",
                t["waveform_style"].as_str().unwrap_or("-"),
                on("non_rectified"),
                on("full_waveforms"),
                on("waveform_borders"),
                t["waveform_zoom"]
            );
            println!(
                "boring detector {} (longer than {} s, shorter than {} frames)",
                on("boring"),
                t["boring_secs"],
                t["jump_frames"]
            );
            println!("subtitle tracks minimized {}", on("minimize_subtitles"));
            if let Some(st) = v["stacked_timelines"].as_object() {
                let active = st.get("active_pane").and_then(Value::as_u64).unwrap_or(0);
                let panes: Vec<String> = st
                    .get("panes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .map(|(i, p)| {
                        let cur = p["active_tab"].as_u64().unwrap_or(0) as usize;
                        let tabs: Vec<String> = p["tabs"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .enumerate()
                            .map(|(ti, tab)| {
                                let name = tab.as_str().unwrap_or("-");
                                if ti == cur {
                                    format!("*{name}")
                                } else {
                                    name.to_string()
                                }
                            })
                            .collect();
                        let mark = if i as u64 == active { "*" } else { "" };
                        format!("{mark}p{i}[{}]", tabs.join(","))
                    })
                    .collect();
                let src = if st.get("source_open").and_then(Value::as_bool) == Some(true) {
                    st.get("source_timeline")
                        .and_then(Value::as_str)
                        .unwrap_or("-")
                } else {
                    "off"
                };
                println!(
                    "stacked timelines {} ({}, source {})",
                    on("stacked_timelines"),
                    panes.join(" "),
                    src
                );
            }
            println!(
                "viewer background {}, scrollbar {}, offline compare {} ({:.0}%{})",
                t["viewer_background"].as_str().unwrap_or("-"),
                t["scrollbar_mode"].as_str().unwrap_or("-"),
                v["offline_ref"]["compare"].as_str().unwrap_or("off"),
                v["offline_ref"]["position"].as_f64().unwrap_or(0.5) * 100.0,
                if v["offline_ref"]["invert"] == true {
                    ", inverted"
                } else {
                    ""
                }
            );
            println!(
                "windows {}",
                if windows.is_empty() {
                    "-".to_string()
                } else {
                    windows.join(" ")
                }
            );
            println!("audio track zoom {} s", v["audio_zoom"]);
            let yes = |k: &str| if v[k] == true { "on" } else { "off" };
            println!(
                "dual screen {}, full screen timeline {}, primary display {}",
                yes("dual_screen"),
                yes("full_screen_timeline"),
                v["primary_display"].as_str().unwrap_or("-")
            );
            let hidden = v["hidden_overlay"].as_str();
            println!("hidden overlay {}", hidden.unwrap_or("-"));
            println!(
                "layout locked {}, active {}, modified {}",
                yes("layout_locked"),
                v["active_layout"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("-"),
                yes("layout_modified"),
            );
        }
        "pool.set" => println!(
            "pool: bin {:?}, sorted by {}{}, {} view{}",
            v["bin"].as_str().unwrap_or_default(),
            v["sort"].as_str().unwrap_or_default(),
            if v["descending"] == true {
                " (descending)"
            } else {
                ""
            },
            v["view"].as_str().unwrap_or_default(),
            match v["search"].as_str() {
                Some(s) if !s.is_empty() => format!(", search {s:?}"),
                _ => String::new(),
            },
        ),
        "jobs.list" => {
            let jobs = v.as_array().cloned().unwrap_or_default();
            if jobs.is_empty() {
                println!("no jobs");
            }
            for j in jobs {
                println!("{}", job_line(&j));
            }
        }
        "jobs.get" | "jobs.wait" | "jobs.cancel" | "jobs.pause" | "jobs.resume" | "jobs.rewind" => {
            println!("{}", job_line(v))
        }
        _ => return None,
    }
    Some(())
}

fn warnings(result: &Value) {
    for w in result["warnings"].as_array().into_iter().flatten() {
        println!("  warning: {}", w.as_str().unwrap_or_default());
    }
}

fn found_paths(result: &Value) {
    let patterns = result["patterns"].as_array().map_or(&[][..], Vec::as_slice);
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
    let (clip, node) = (text(result, "clip"), text(result, "node"));
    println!("  {clip} {node}  {} new patterns", patterns.len());
    for p in patterns {
        println!(
            "    {:<5}{:<10} source {}..{}  seen on {} frames, score {}, {} samples, {} gaps",
            p["pattern"].as_u64().unwrap_or(0),
            text(p, "name"),
            p["first"],
            p["last"],
            p["seen"],
            p["score"],
            p["count"],
            p["gaps"].as_array().map_or(0, Vec::len)
        );
    }
}

fn edit_point(e: &Value) -> String {
    if e.is_null() {
        return "-".into();
    }
    format!(
        "{} {} {}",
        e["at"],
        e["track"].as_str().unwrap_or_default(),
        e["side"].as_str().unwrap_or_default()
    )
}

fn edit_points(v: &Value) -> String {
    let all: Vec<String> = v.as_array().into_iter().flatten().map(edit_point).collect();
    match all.is_empty() {
        true => "-".into(),
        false => all.join(", "),
    }
}

fn speakers_by(v: &Value) -> String {
    v["speakers_by"]
        .as_str()
        .map(|by| format!(", speakers by {by}"))
        .unwrap_or_default()
}

fn clock(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn retime_secs(v: &Value) -> String {
    format!("{:+.2} s", v.as_f64().unwrap_or_default())
}

fn retime_errors(e: &Value) -> String {
    format!(
        "median {:.2} s, 90% within {:.2} s, {:.1}% within 0.5 s",
        e["median"].as_f64().unwrap_or_default(),
        e["p90"].as_f64().unwrap_or_default(),
        e["within"].as_f64().unwrap_or_default() * 100.0
    )
}

fn retime_correction(c: &Value) -> String {
    let speed = match (c["speed"].as_f64(), c["ratio"].as_str()) {
        (Some(s), Some(r)) if s != 1.0 => format!(" at {r} the speed (×{s:.5})"),
        (Some(s), None) if s != 1.0 => format!(" at ×{s:.5} the speed"),
        _ => String::new(),
    };
    let sections = c["sections"].as_array().cloned().unwrap_or_default();
    let base = match sections.as_slice() {
        [one] => format!("{}{speed}", retime_secs(&one["offset"])),
        many => format!(
            "{} sections{speed}: {}",
            many.len(),
            many.iter()
                .map(|s| format!(
                    "{} from {}",
                    retime_secs(&s["offset"]),
                    clock(s["from"].as_f64().unwrap_or_default())
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    match c["snapped"].as_u64().unwrap_or(0) {
        0 => base,
        n => format!("{n} cue(s) to their words, the others {base}"),
    }
}

fn job_line(j: &Value) -> String {
    let state = j["state"].as_str().unwrap_or_default();
    let time = match (state, j["eta"].as_f64()) {
        ("running", Some(eta)) => format!("ETA {}", clock(eta)),
        ("running", None) => "starting".into(),
        ("queued", _) => "waiting".into(),
        ("paused", _) => format!("paused at {}", clock(j["elapsed"].as_f64().unwrap_or(0.0))),
        _ => format!("took {}", clock(j["elapsed"].as_f64().unwrap_or(0.0))),
    };
    let error = j["error"]["message"]
        .as_str()
        .map(|e| format!("  ({e})"))
        .unwrap_or_default();
    let speech = &j["details"]["speech"];
    let uses = match speech["model"].as_str() {
        Some(model) => format!(
            "  ({model}{}, language {}{})",
            speech["device"]
                .as_str()
                .map(|d| format!(" on {d}"))
                .unwrap_or_default(),
            speech["language"].as_str().unwrap_or("auto"),
            speakers_by(speech)
        ),
        None => String::new(),
    };
    format!(
        "{:<4} {:<9} {:>3}%  {:<10} {}{uses}{error}",
        j["id"].as_str().unwrap_or_default(),
        state,
        (j["progress"].as_f64().unwrap_or(0.0) * 100.0).floor(),
        time,
        j["title"].as_str().unwrap_or_default()
    )
}

fn state_line(v: &Value) -> String {
    let player = |p: &Value| {
        let what = if p["playing"].as_bool() == Some(true) {
            match p["speed"].as_f64() {
                Some(s) if s != 1.0 => format!("playing {s:+}x"),
                _ => "playing".to_string(),
            }
        } else {
            "stopped".to_string()
        };
        let mut s = format!(
            "{} ({}/{}) {what}",
            p["position_tc"].as_str().unwrap_or("-"),
            p["position"],
            p["frames"]
        );
        if let Some(e) = p["error"].as_str() {
            s.push_str(&format!(" ERROR {e}"));
        }
        s
    };
    let source = &v["source"];
    let source_text = match source["media"].as_str() {
        Some(m) => format!(
            "{} {m} @{}",
            source["content"].as_str().unwrap_or("source"),
            source["source_frame"]
        ),
        None => "source -".to_string(),
    };
    let count = match v["timecode_display"].as_str() {
        Some(d) if d != "auto" => format!(", {d}"),
        _ => String::new(),
    };
    format!(
        "viewer {}{}{} | timeline {} | {} {}",
        v["viewer"].as_str().unwrap_or("-"),
        count,
        if v["loop"].as_bool() == Some(true) {
            ", looping"
        } else {
            ""
        },
        player(&v["timeline"]),
        source_text,
        if source["loaded"].as_bool() == Some(true) {
            player(source)
        } else {
            String::new()
        }
    )
    .trim_end()
    .to_string()
}

fn clip_line(c: &Value) -> String {
    let s = |k: &str| c[k].as_str().unwrap_or_default().to_string();
    let audio = match (&c["audio"], c["link"].as_u64()) {
        (Value::Null, None) => "no audio".to_string(),
        (Value::Null, Some(l)) => format!("link {l}"),
        (_, None) => "audio".to_string(),
        (_, Some(l)) => format!("audio, link {l}"),
    };
    let audio = match c["sync"].as_i64() {
        Some(d) => format!("{audio}, sync {d:+}f"),
        None => audio,
    };
    let speed = match c["speed"].as_f64() {
        Some(0.0) => ", freeze".to_string(),
        Some(x) => format!(", {}%", vidcut_project::model::Speed::percent(x)),
        None => String::new(),
    };
    format!(
        "{:<5} {} -> {} {:>6}f  {}  [{} src {}..{}, {}{}{}]",
        s("id"),
        s("start_tc"),
        s("end_tc"),
        c["duration"],
        s("name"),
        s("media"),
        c["source_in"],
        c["source_out"],
        audio,
        speed,
        if c["enabled"] == false {
            ", disabled"
        } else {
            ""
        }
    )
}

fn rate(v: &Value) -> String {
    let text = v.as_str().unwrap_or_default();
    text.parse::<vidcut_project::time::Rational>()
        .map_or_else(|_| text.to_string(), |r| r.decimal())
}

fn timeline(t: &Value) {
    println!(
        "duration {} ({} frames at {} fps)",
        t["duration_tc"].as_str().unwrap_or_default(),
        t["duration"],
        rate(&t["fps"])
    );
    for track in t["tracks"].as_array().into_iter().flatten() {
        println!("{}", track["id"].as_str().unwrap_or_default());
        let items = track["items"].as_array().cloned().unwrap_or_default();
        if items.is_empty() {
            println!("  (empty)");
        }
        for item in items {
            if item["type"] == "gap" {
                println!(
                    "  {:<5} {} -> {} {:>6}f  gap",
                    "--",
                    item["start_tc"].as_str().unwrap_or_default(),
                    item["end_tc"].as_str().unwrap_or_default(),
                    item["duration"]
                );
            } else {
                println!("  {}", clip_line(&item));
            }
        }
        for (n, layer) in (track["layers"].as_array().into_iter().flatten()).enumerate() {
            println!("  layer {}", n + 1);
            for item in layer.as_array().into_iter().flatten() {
                println!("  {}", clip_line(item));
            }
        }
    }
    let marks = &t["marks"];
    if marks.get("in").is_some() || marks.get("out").is_some() {
        println!(
            "marks in {} out {}",
            marks.get("in").unwrap_or(&Value::Null),
            marks.get("out").unwrap_or(&Value::Null)
        );
    }
    for k in t["markers"].as_array().into_iter().flatten() {
        println!(
            "marker {} at {} {}",
            k["id"].as_str().unwrap_or_default(),
            k["at"],
            k["name"].as_str().unwrap_or_default()
        );
    }
}

fn media_list(m: &Value) {
    let items = m.as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        println!("(no media)");
    }
    for i in items {
        let video = match &i["video"] {
            Value::Null => "audio only".to_string(),
            v => format!(
                "{}x{}{} {}",
                v["width"],
                v["height"],
                match &v["fps"] {
                    Value::Null => String::new(),
                    fps => format!(" {} fps", rate(fps)),
                },
                v["codec"].as_str().unwrap_or_default()
            ),
        };
        let bin = match i["bin"].as_str() {
            Some(b) if !b.is_empty() => format!("  [{b}]"),
            _ => String::new(),
        };
        let proxy = match i["proxy"]["stale"].as_bool() {
            Some(false) => "  proxy",
            Some(true) => "  proxy (stale)",
            None => "",
        };
        let missing = if i["missing"] == true {
            "  MISSING"
        } else {
            ""
        };
        println!(
            "{:<5} {:<30} {} ({} frames)  {}, {} audio{bin}{proxy}{missing}",
            i["id"].as_str().unwrap_or_default(),
            i["name"].as_str().unwrap_or_default(),
            i["duration_tc"].as_str().unwrap_or_default(),
            i["frames"],
            video,
            i["audio_streams"]
        );
    }
}

fn summary(s: &Value) {
    let st = &s["settings"];
    println!(
        "rev {}  {}x{} at {} fps, {} Hz {} ch, ripple {}",
        s["rev"],
        st["width"],
        st["height"],
        rate(&st["fps"]),
        st["sample_rate"],
        st["channels"],
        if st["ripple_on"] == true { "on" } else { "off" }
    );
    if st["auto_format"] == true {
        println!("format: taken from the first video added");
    }
    println!(
        "duration {} ({} frames); {} media, {} clips, {} markers; tracks {}",
        s["duration_tc"].as_str().unwrap_or_default(),
        s["duration"],
        s["media"],
        s["clips"],
        s["markers"],
        s["tracks"]
            .as_array()
            .map(|t| t
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "))
            .unwrap_or_default()
    );
}

fn set_line(r: &Value) -> String {
    let set = r["set"].as_str().unwrap_or_default();
    match r["changed"].as_bool() {
        Some(true) => format!("in force: {set}, with changes"),
        _ => format!("in force: {set}"),
    }
}

fn key_line(s: &Value) -> String {
    let keys: Vec<&str> = s["keys"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let keys = match keys.is_empty() {
        true => "(no key)".to_string(),
        false => keys.join(", "),
    };
    let title = s["title"].as_str().unwrap_or_default();
    match s["action"].as_str() {
        Some(action) => format!("{keys:<18} {title} ({action})"),
        None => format!("{keys:<18} {title}"),
    }
}

fn flatten(prefix: &str, v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten(&key, v, out);
            }
        }
        v => out.push(format!("{prefix} = {v}")),
    }
}

fn number(v: f64) -> String {
    match v.fract() == 0.0 && v.abs() < 1e15 {
        true => format!("{}", v as i64),
        false => v.to_string(),
    }
}

fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "kB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut unit = 0;
    while v >= 1000.0 && unit < UNITS.len() - 1 {
        v /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} bytes")
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

fn print_color(c: &Value) {
    let why: Vec<&str> = c["why"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !why.is_empty() {
        println!("    {}", why.join("; "));
    }
}

fn print_metadata(m: &Value) {
    if !vidcut_project::export::metadata::shown(m) {
        return;
    }
    println!(
        "    HDR metadata: {}",
        vidcut_project::export::metadata::words(m)
    );
    for line in vidcut_project::export::metadata::graded_drops(m) {
        println!("    {line}");
    }
}

fn print_copies(c: &Value) {
    let n = |key: &str| c[key].as_u64().unwrap_or(0);
    let mb = |key: &str| n(key) as f64 / f64::from(1 << 20);
    let down = format!("{} ({:.0} MB)", n("down"), mb("down_bytes"));
    let up = format!("{} ({:.0} MB)", n("up"), mb("up_bytes"));
    match (n("down") > 0, n("up") > 0) {
        (true, true) => println!("  frames copied down from the GPU: {down}, up to it: {up}"),
        (true, false) => println!("  frames copied down from the GPU: {down}"),
        (false, true) => println!("  frames copied up to the GPU: {up}"),
        (false, false) => {}
    }
}

fn print_rounded(output: &Value) {
    if let Some(message) = output["rounded"]["message"].as_str() {
        println!("  {message}");
    }
}

fn print_notes(notes: &Value) {
    for n in notes.as_array().into_iter().flatten() {
        let set: Vec<String> = n["set"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str().map(|s| format!("--set {s}")))
            .collect();
        let hint = if set.is_empty() {
            String::new()
        } else {
            format!("; to keep it HDR: {}", set.join(" "))
        };
        println!("note: {}{hint}", n["message"].as_str().unwrap_or_default());
    }
}

fn media_details(v: &Value) {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let rate = |v: &Value| {
        v.as_u64()
            .map_or(String::new(), |b| format!(", {:.1} Mb/s", b as f64 / 1e6))
    };
    println!("{} ({} bytes)", text(&v["path"]), v["size"]);
    println!("  {}{}", text(&v["format"]), rate(&v["bit_rate"]));
    for (k, t) in v["tags"].as_object().into_iter().flatten() {
        println!("  {k}: {}", text(t));
    }
    for s in v["streams"].as_array().into_iter().flatten() {
        let mut parts = vec![text(&s["codec"])];
        for key in [
            "profile",
            "pix_fmt",
            "chroma",
            "layout",
            "sample_format",
            "language",
        ] {
            if let Some(x) = s[key].as_str() {
                parts.push(x.to_string());
            }
        }
        if let Some(b) = s["bits"].as_u64() {
            parts.push(format!("{b} bits"));
        }
        if let Some(r) = s["sample_rate"].as_u64() {
            parts.push(format!("{r} Hz"));
        }
        let color: Vec<String> = ["primaries", "transfer", "matrix", "range"]
            .iter()
            .filter_map(|k| s[*k].as_str().map(String::from))
            .collect();
        if !color.is_empty() {
            parts.push(format!("color {}", color.join("/")));
        }
        println!(
            "  #{} {}: {}{}",
            s["index"],
            text(&s["kind"]),
            parts.join(", "),
            rate(&s["bit_rate"])
        );
        for (k, t) in s["tags"].as_object().into_iter().flatten() {
            println!("    {k}: {}", text(t));
        }
    }
}
