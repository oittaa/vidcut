use vidcut_commands::{
    AddedTracksAnswer, ClipSpeed, IndexLayoutsDeleteAnswer, IndexLayoutsListAnswer,
    IndexLayoutsSaveAnswer, IndexLayoutsUseAnswer, ListedTrack, MarkersExportAnswer,
    MarkersListAnswer, MarksGetAnswer, MulticamClipAnswer, PlacedClip, RateChangeAnswer, Response,
    SelectedEdit, SelectionAnswer, TimelineAnswer, TimelineAtAnswer, TimelineBoringAnswer,
    TimelineDeleteAnswer, TimelineGetAnswer, TimelineImportAnswer, TimelineListAnswer,
    TimelineTrackItem, TrackNames,
};
use vidcut_project::model::{AnyTrackId, Speed, TrackFormat};

use super::{rate, size};

pub(super) fn print(method: &str, r: &Response, answer: &TimelineAnswer) {
    for w in &r.warnings {
        eprintln!("vidcut: warning: {w}");
    }
    match answer {
        TimelineAnswer::TrackList(tracks) => track_list(tracks, &r.track_names),
        TimelineAnswer::TrackAdd(a) => track_add(method, r, a),
        TimelineAnswer::TrackRemove | TimelineAnswer::TrackMove | TimelineAnswer::TrackSet => {
            mutation_ok(method, r);
        }
        TimelineAnswer::MarkersList(a) => markers_list(a, &r.track_names),
        TimelineAnswer::MarkersExport(a) => markers_export(a),
        TimelineAnswer::MarkersAdd(_)
        | TimelineAnswer::MarkersMove
        | TimelineAnswer::MarkersSet
        | TimelineAnswer::MarkersRemove => {
            mutation_ok(method, r);
        }
        TimelineAnswer::IndexLayoutsList(a) => index_layouts_list(a),
        TimelineAnswer::IndexLayoutsSave(a) => index_layouts_save(a),
        TimelineAnswer::IndexLayoutsUse(a) => index_layouts_use(a),
        TimelineAnswer::IndexLayoutsDelete(a) => index_layouts_delete(a),
        TimelineAnswer::MarksGet(a) => marks_get(a),
        TimelineAnswer::MarksSet(_) | TimelineAnswer::MarksClear | TimelineAnswer::MarksClip(_) => {
            mutation_ok(method, r);
        }
        TimelineAnswer::New(a) | TimelineAnswer::Duplicate(a) => {
            println!("ok {method}: {}, open (rev {})", a.id, r.rev);
        }
        TimelineAnswer::Open(_) | TimelineAnswer::Rename => {
            println!("ok {method} (rev {})", r.rev);
        }
        TimelineAnswer::Set(retimed) => {
            println!("ok {method} (rev {})", r.rev);
            if let Some(a) = retimed {
                removed_at_new_rate(a);
            }
        }
        TimelineAnswer::Delete(a) => timeline_delete(a, r.rev),
        TimelineAnswer::List(a) => timeline_list(a),
        TimelineAnswer::Import(a) => timeline_import(r, a),
        TimelineAnswer::Get(a) => timeline_get(a, &r.track_names),
        TimelineAnswer::At(a) => timeline_at(a, &r.track_names),
        TimelineAnswer::EditPoints(points) => {
            for p in points {
                println!("{}  {}", p.tc, p.frame);
            }
        }
        TimelineAnswer::Boring(a) => timeline_boring(a),
        TimelineAnswer::MulticamCreate(a) => {
            mutation_ok(method, r);
            if !a.bin.is_empty() {
                println!("  bin      {}", a.bin);
            }
            if !a.unmatched.is_empty() {
                let ids: Vec<String> = a.unmatched.iter().map(ToString::to_string).collect();
                println!("  no match {}", ids.join(" "));
            }
        }
        TimelineAnswer::MulticamClip(a) => multicam_clip(method, r, a),
        TimelineAnswer::MulticamSet(a) | TimelineAnswer::MulticamPlace(a) => {
            mutation_ok(method, r);
            if !a.bin.is_empty() {
                println!("  bin      {}", a.bin);
            }
        }
        TimelineAnswer::MulticamCut(_)
        | TimelineAnswer::MulticamSwitch(_)
        | TimelineAnswer::MulticamSmartSwitch(_)
        | TimelineAnswer::MulticamRemove
        | TimelineAnswer::MulticamRename
        | TimelineAnswer::MulticamMove
        | TimelineAnswer::MulticamPick(_) => {
            mutation_ok(method, r);
        }
        TimelineAnswer::SelectionGet(a) | TimelineAnswer::SelectionSet(a) => {
            selection(a, &r.track_names);
        }
        TimelineAnswer::MulticamLayout(_)
        | TimelineAnswer::MulticamList(_)
        | TimelineAnswer::MulticamRows(_)
        | TimelineAnswer::TapeMarksSet(_)
        | TimelineAnswer::TapeMarksClear
        | TimelineAnswer::Index(_) => println!(
            "{}",
            serde_json::to_string_pretty(&vidcut_json::answer_to_public_json(
                &vidcut_commands::Answer::Timeline(answer.clone()),
                &r.track_names
            ))
            .unwrap_or_default()
        ),
    }
}

fn mutation_ok(method: &str, r: &Response) {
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

fn multicam_clip(method: &str, r: &Response, a: &MulticamClipAnswer) {
    mutation_ok(method, r);
    if !a.unmatched.is_empty() {
        let ids: Vec<String> = a.unmatched.iter().map(ToString::to_string).collect();
        println!("  no match {}", ids.join(" "));
    }
}

fn track_add(method: &str, r: &Response, a: &AddedTracksAnswer) {
    mutation_ok(method, r);
    let ids: Vec<String> = a
        .tracks
        .iter()
        .map(|&id| match id {
            AnyTrackId::Track(id) => r.track_names.track_name(id),
            AnyTrackId::Subtitle(id) => r.track_names.subtitle_name(id),
        })
        .collect();
    println!("  tracks   {}", ids.join(" "));
}

fn track_list(tracks: &[ListedTrack], names: &TrackNames) {
    for t in tracks {
        match t {
            ListedTrack::Av(av) => {
                let mut flags = Vec::new();
                if let Some(f) = av.format.filter(|f| *f != TrackFormat::Stereo) {
                    flags.push(format_name(f));
                }
                if av.locked {
                    flags.push("locked".to_string());
                }
                if av.muted {
                    flags.push("muted".to_string());
                }
                if av.solo {
                    flags.push("solo".to_string());
                }
                if av.solo_safe == Some(true) {
                    flags.push("solo safe".to_string());
                }
                if av.video_enabled == Some(false) {
                    flags.push("video off".to_string());
                }
                if av.render_cache == Some(false) {
                    flags.push("excluded from caching".to_string());
                }
                if av.volume_db != 0.0 {
                    flags.push(format!("{:+} dB", av.volume_db));
                }
                println!(
                    "{:<4} {} clip(s)  {}{}",
                    names.track_name(av.id),
                    av.clips,
                    av.name
                        .as_deref()
                        .map(|n| format!("{n:?}  "))
                        .unwrap_or_default(),
                    flags.join(", ")
                );
            }
            ListedTrack::Subtitle(sub) => {
                let mut flags = Vec::new();
                if sub.locked {
                    flags.push("locked".to_string());
                }
                println!(
                    "{:<4} null clip(s)  {:?}  {}",
                    names.subtitle_name(sub.id),
                    sub.name,
                    flags.join(", ")
                );
            }
        }
    }
}

fn format_name(f: TrackFormat) -> String {
    serde_json::to_value(f)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn markers_list(a: &MarkersListAnswer, names: &TrackNames) {
    match a {
        MarkersListAnswer::All(rows) => {
            for r in rows {
                let track = r
                    .track
                    .map(|id| format!(" [{}]", names.track_name(id)))
                    .unwrap_or_default();
                println!("{} at {}{track} {} {}", r.id, r.start_tc, r.color, r.name);
            }
        }
        MarkersListAnswer::Clip(rows) => {
            for r in rows {
                println!(
                    "{} at {} {} {}",
                    r.marker.id, r.at_tc, r.marker.color, r.marker.name
                );
            }
        }
        MarkersListAnswer::Plain(rows) => {
            for r in rows {
                println!(
                    "{} at {} {} {}",
                    r.marker.id, r.at_tc, r.marker.color, r.marker.name
                );
            }
        }
    }
}

fn markers_export(a: &MarkersExportAnswer) {
    println!("wrote {} marker(s) to {}", a.markers, a.out.display());
}

fn index_layouts_list(a: &IndexLayoutsListAnswer) {
    for name in a.layouts.keys() {
        let mark = if a.active.as_deref() == Some(name.as_str()) {
            "* "
        } else {
            "  "
        };
        println!("{mark}{name}");
    }
}

fn index_layouts_save(a: &IndexLayoutsSaveAnswer) {
    println!("saved column layout {}", a.name);
}

fn index_layouts_use(a: &IndexLayoutsUseAnswer) {
    match a.active.as_deref() {
        Some(name) => println!("using column layout {name}"),
        None => println!("using default column layout"),
    }
}

fn index_layouts_delete(a: &IndexLayoutsDeleteAnswer) {
    println!("deleted column layout {}", a.deleted);
}

fn mark_tc(m: &Option<vidcut_commands::FrameTc>) -> &str {
    m.as_ref().map_or("-", |x| x.tc.as_str())
}

fn marks_get(a: &MarksGetAnswer) {
    println!("in {}  out {}", mark_tc(&a.mark_in), mark_tc(&a.out));
    if let Some(s) = &a.source {
        println!("source in {}  out {}", mark_tc(&s.mark_in), mark_tc(&s.out));
    }
    if let Some(Some(p)) = &a.preview {
        let mark = match p.mark {
            vidcut_commands::PreviewMarkKind::TimelineIn => "timeline_in",
            vidcut_commands::PreviewMarkKind::TimelineOut => "timeline_out",
            vidcut_commands::PreviewMarkKind::SourceIn => "source_in",
            vidcut_commands::PreviewMarkKind::SourceOut => "source_out",
        };
        println!("preview {mark} {}", p.tc);
    }
}

fn removed_at_new_rate(a: &RateChangeAnswer) {
    for (n, one) in [
        (a.dropped_clips, "clip"),
        (a.dropped_transitions, "transition"),
    ] {
        if n > 0 {
            let s = if n == 1 { "" } else { "s" };
            println!("  removed {n} {one}{s} at the new frame rate");
        }
    }
}

fn timeline_delete(a: &TimelineDeleteAnswer, rev: u64) {
    let deleted: Vec<String> = a.deleted.iter().map(ToString::to_string).collect();
    let open = a
        .open
        .map_or_else(|| "none".to_string(), |id| id.to_string());
    println!("deleted {}; open: {open} (rev {rev})", deleted.join(", "));
}

fn timeline_list(a: &TimelineListAnswer) {
    for t in &a.timelines {
        let bin = if t.bin.is_empty() {
            String::new()
        } else {
            format!("  in {}", t.bin)
        };
        println!(
            "{} {} {:?}  {} fps  {}x{}  start {}  {} frame(s){bin}",
            if Some(t.id) == a.open { "*" } else { " " },
            t.id,
            t.name,
            t.fps.decimal(),
            t.width,
            t.height,
            t.start,
            t.frames,
        );
    }
}

fn timeline_import(r: &Response, a: &TimelineImportAnswer) {
    let verb = if r.dry_run {
        "would import"
    } else {
        "imported"
    };
    println!(
        "{verb} {} clip(s), {} media, {} marker(s) from {:?} at {} fps (rev {})",
        a.clips.len(),
        a.media.len(),
        a.markers.len(),
        a.name,
        a.fps.decimal(),
        r.rev
    );
    if let Some(b) = &a.bundle {
        let verb = if b.unpacked {
            "media in"
        } else {
            "would unpack the media into"
        };
        println!(
            "  {verb} {} ({} file(s), {})",
            b.folder.display(),
            b.files,
            size(b.bytes)
        );
    }
    for w in &a.warnings {
        println!("  warning: {w}");
    }
}

fn timeline_get(a: &TimelineGetAnswer, names: &TrackNames) {
    println!(
        "duration {} ({} frames at {} fps)",
        a.duration_tc,
        a.duration,
        rate(&serde_json::Value::String(a.fps.clone()))
    );
    for track in &a.tracks {
        println!("{}", names.track_name(track.id));
        if track.items.is_empty() {
            println!("  (empty)");
        }
        for item in &track.items {
            match item {
                TimelineTrackItem::Gap(g) => println!(
                    "  {:<5} {} -> {} {}f  gap",
                    "--", g.start_tc, g.end_tc, g.duration
                ),
                TimelineTrackItem::Clip(c) => println!("  {}", clip_line(c)),
            }
        }
        for (n, layer) in track.layers.iter().enumerate() {
            println!("  layer {}", n + 1);
            for c in layer {
                println!("  {}", clip_line(c));
            }
        }
    }
    if a.marks.mark_in.is_some() || a.marks.mark_out.is_some() {
        let show = |v: Option<i64>| v.map_or_else(|| "null".to_string(), |n| n.to_string());
        println!(
            "marks in {} out {}",
            show(a.marks.mark_in),
            show(a.marks.mark_out)
        );
    }
    for k in &a.markers {
        println!("marker {} at {} {}", k.id, k.at, k.name);
    }
}

fn timeline_at(a: &TimelineAtAnswer, names: &TrackNames) {
    println!("{} ({})", a.at_tc, a.at);
    for c in &a.clips {
        println!(
            "  {} {}  source frame {}",
            names.track_name(c.clip.track),
            clip_line(&c.clip),
            c.source_frame
        );
    }
}

fn timeline_boring(a: &TimelineBoringAnswer) {
    for (title, clips) in [("boring", &a.boring), ("jump cuts", &a.jump)] {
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
                c.clip.to_string(),
                c.start_tc,
                c.duration_tc
            );
        }
    }
}

fn clip_line(c: &PlacedClip) -> String {
    let audio = match (&c.audio, c.link) {
        (None, None) => "no audio".to_string(),
        (None, Some(l)) => format!("link {l}"),
        (Some(_), None) => "audio".to_string(),
        (Some(_), Some(l)) => format!("audio, link {l}"),
    };
    let audio = match c.sync {
        Some(d) => format!("{audio}, sync {d:+}f"),
        None => audio,
    };
    let speed = match &c.speed {
        Some(ClipSpeed::Scalar(0.0)) => ", freeze".to_string(),
        Some(ClipSpeed::Scalar(x)) => format!(", {}%", Speed::percent(*x)),
        Some(ClipSpeed::Label(_)) | None => String::new(),
    };
    format!(
        "{:<5} {} -> {} {}f  {}  [{} src {}..{}, {}{}{}]",
        c.id.to_string(),
        c.start_tc,
        c.end_tc,
        c.duration,
        c.name.as_deref().unwrap_or_default(),
        c.media,
        c.source_in,
        c.source_out,
        audio,
        speed,
        if c.enabled { "" } else { ", disabled" }
    )
}

fn edit_point(e: Option<SelectedEdit>, names: &TrackNames) -> String {
    match e {
        None => "-".into(),
        Some(e) => format!(
            "{} {} {}",
            e.at,
            names.track_name(e.track),
            serde_json::to_value(e.side)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default()
        ),
    }
}

fn selection(a: &SelectionAnswer, names: &TrackNames) {
    let ids = |xs: Vec<String>| {
        if xs.is_empty() {
            "-".into()
        } else {
            xs.join(" ")
        }
    };
    let edits = if a.edits.is_empty() {
        "-".into()
    } else {
        a.edits
            .iter()
            .map(|&e| edit_point(Some(e), names))
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!(
        "clips {}  cues {}  media {}  thumbnails {}  ranges {}  edit {}",
        ids(a.clips.iter().map(ToString::to_string).collect()),
        ids(a.cues.iter().map(ToString::to_string).collect()),
        ids(a.media.iter().map(ToString::to_string).collect()),
        ids(a.thumbnails.iter().map(ToString::to_string).collect()),
        a.ranges.len(),
        edit_point(a.edit, names)
    );
    println!("edits {edits}");
}
