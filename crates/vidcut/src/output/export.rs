use vidcut_commands::{
    ExportAnswer, ExportMediaPlan, ExportMediaResult, ExportNote, ExportPlanAnswer,
    ExportStartAnswer, ExportTimelinePlan, ExportTimelineResult, JobReport, JobState,
    PlannedEncoder, RenderAddAnswer, RenderUpdateAnswer, Response,
};
use vidcut_project::export::color::ColorChoice;
use vidcut_project::export::metadata::MetadataChoice;
use vidcut_project::export::{Copied, Rounded};

use super::{clock, size};

pub(super) fn print(method: &str, r: &Response, answer: &ExportAnswer) {
    for w in &r.warnings {
        eprintln!("vidcut: warning: {w}");
    }
    match answer {
        ExportAnswer::Plan(p) => match p.as_ref() {
            ExportPlanAnswer::Timeline(t) => timeline_plan(t),
            ExportPlanAnswer::Media(m) => media_plan(m),
        },
        ExportAnswer::Start(s) => match s.as_ref() {
            ExportStartAnswer::Job(j) => println!("{}", job_line(j)),
            ExportStartAnswer::Queued { job, .. } => println!("{job}"),
            ExportStartAnswer::Timeline(t) => timeline_result(t),
            ExportStartAnswer::Media(m) => media_result(m),
        },
        ExportAnswer::RenderAdd(RenderAddAnswer::Existing { existing })
        | ExportAnswer::RenderUpdate(RenderUpdateAnswer::Existing { existing }) => {
            match existing.is_empty() {
                true => println!("dry run: {method}: no output file exists"),
                false => println!(
                    "dry run: {method}: {} exists",
                    existing
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            }
        }
        ExportAnswer::RenderAdd(RenderAddAnswer::Added { id }) => {
            println!("ok {method}: {id} (rev {})", r.rev);
        }
        ExportAnswer::RenderRemove(a) | ExportAnswer::RenderClear(a) => {
            let removed = if a.removed.is_empty() {
                "none".to_string()
            } else {
                a.removed
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            println!("ok {method}: removed {removed} (rev {})", r.rev);
        }
        ExportAnswer::RenderUpdate(RenderUpdateAnswer::Updated)
        | ExportAnswer::RenderMove
        | ExportAnswer::RenderRename
        | ExportAnswer::RenderClearStatus
        | ExportAnswer::RenderEnded => {
            println!("ok {method} (rev {})", r.rev);
        }
        ExportAnswer::RenderList(_) | ExportAnswer::RenderStart(_) => println!(
            "{}",
            serde_json::to_string_pretty(&vidcut_json::answer_to_public_json(
                &vidcut_commands::Answer::Export(answer.clone()),
                &r.track_names
            ))
            .unwrap_or_default()
        ),
        ExportAnswer::JobsList(jobs) => {
            if jobs.is_empty() {
                println!("no jobs");
            }
            for j in jobs {
                println!("{}", job_line(j));
            }
        }
        ExportAnswer::JobsGet(j)
        | ExportAnswer::JobsCancel(j)
        | ExportAnswer::JobsPause(j)
        | ExportAnswer::JobsResume(j)
        | ExportAnswer::JobsRewind(j)
        | ExportAnswer::JobsWait(j) => println!("{}", job_line(j)),
    }
}

fn timeline_result(t: &ExportTimelineResult) {
    for o in &t.outputs {
        if o.format == "otio" {
            println!(
                "wrote {} ({} clips, {} frames)",
                o.path.display(),
                o.clips,
                o.frames
            );
        } else {
            println!(
                "wrote {} ({} clips, {} frames, {} media file(s), {})",
                o.path.display(),
                o.clips,
                o.frames,
                o.files.unwrap_or(0),
                size(o.bytes.unwrap_or(0))
            );
        }
    }
    print_notes(&t.notes);
}

fn media_result(m: &ExportMediaResult) {
    for o in &m.outputs {
        let mut enc = Vec::new();
        if let Some(v) = o.video_encoder.as_deref() {
            enc.push(v);
        }
        if let Some(a) = o.audio_encoder.as_deref() {
            enc.push(a);
        }
        println!(
            "exported {} ({} frames) with {} in {:.1} s",
            o.output.display(),
            o.frames,
            enc.join(" + "),
            o.seconds
        );
        if o.gpu_frames > 0 {
            println!(
                "  {} of the frames decoded and scaled on the GPU",
                o.gpu_frames
            );
        }
        if let Some(why) = o.through_memory.as_deref() {
            println!("  the frames went to the encoder through memory: {why}");
        }
        print_rounded(o.rounded.as_ref());
        for w in &o.widened {
            println!("  {w}");
        }
        print_copies(&o.copies);
        print_color(o.color.as_ref());
        print_metadata(o.metadata.as_ref());
    }
    for u in &m.upscaled {
        let name = u.path.file_name().unwrap_or(u.path.as_os_str());
        println!("  Upscale: {}: {}", name.to_string_lossy(), u.how);
    }
    print_notes(&m.notes);
}

fn timeline_plan(t: &ExportTimelinePlan) {
    for o in &t.outputs {
        let media = match o.bytes {
            Some(bytes) => format!(", {} media file(s), {}", o.files.unwrap_or(0), size(bytes)),
            None => String::new(),
        };
        println!(
            "{}  {}  frames {}..{} ({} clips{media})",
            o.format,
            o.path.display(),
            o.range[0],
            o.range[1],
            o.clips
        );
    }
    print_notes(&t.notes);
}

fn encoder_summary(enc: Option<&PlannedEncoder>) -> String {
    match enc {
        None => "none".to_string(),
        Some(PlannedEncoder::Failed { error }) => format!("unavailable: {error}"),
        Some(PlannedEncoder::Ready { name, pixel, .. }) => format!("{name} ({pixel})"),
    }
}

fn audio_codec(settings: &vidcut_project::export::ExportSettings) -> String {
    match settings.audio.as_ref() {
        Some(a) => serde_json::to_value(a.codec)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_else(|| "none".into()),
        None => "none".into(),
    }
}

fn media_plan(p: &ExportMediaPlan) {
    let container = match p.settings.container {
        vidcut_project::export::Container::Tiff => "tiff",
        c => c.extension(),
    };
    println!(
        "preset {}  container {}  video {}  audio {}",
        p.preset.as_deref().unwrap_or("custom"),
        container,
        encoder_summary(p.video_encoder.as_ref()),
        audio_codec(&p.settings),
    );
    for o in &p.outputs {
        println!(
            "  {}  frames {}..{} ({} frames, {} video pieces, {} audio lanes)",
            o.path.display(),
            o.range[0],
            o.range[1],
            o.frames,
            o.video_pieces,
            o.audio_lanes
        );
        print_rounded(o.rounded.as_ref());
        print_color(o.color.as_ref());
        print_metadata(o.metadata.as_ref());
        for m in &o.more {
            println!(
                "  and {}  video {}  audio {}",
                m.path.display(),
                encoder_summary(m.video_encoder.as_ref()),
                audio_codec(&m.settings),
            );
            print_rounded(m.rounded.as_ref());
            print_color(m.color.as_ref());
            print_metadata(m.metadata.as_ref());
        }
    }
    print_notes(&p.notes);
}

fn print_color(c: Option<&ColorChoice>) {
    if let Some(c) = c
        && !c.why.is_empty()
    {
        println!("    {}", c.why.join("; "));
    }
}

fn print_metadata(m: Option<&MetadataChoice>) {
    let Some(m) = m else { return };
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

fn print_copies(c: &Copied) {
    let mb = |n: u64| n as f64 / f64::from(1 << 20);
    let down = format!("{} ({:.0} MB)", c.down, mb(c.down_bytes));
    let up = format!("{} ({:.0} MB)", c.up, mb(c.up_bytes));
    match (c.down > 0, c.up > 0) {
        (true, true) => println!("  frames copied down from the GPU: {down}, up to it: {up}"),
        (true, false) => println!("  frames copied down from the GPU: {down}"),
        (false, true) => println!("  frames copied up to the GPU: {up}"),
        (false, false) => {}
    }
}

fn print_rounded(rounded: Option<&Rounded>) {
    if let Some(r) = rounded {
        println!("  {}", r.message);
    }
}

fn print_notes(notes: &[ExportNote]) {
    for n in notes {
        let hint = if n.set.is_empty() {
            String::new()
        } else {
            let set: Vec<String> = n
                .set
                .iter()
                .map(|s| format!("--set {}", vidcut_json::format_export_override(s)))
                .collect();
            format!("; to keep it HDR: {}", set.join(" "))
        };
        println!("note: {}{hint}", n.message);
    }
}

fn job_line(j: &JobReport) -> String {
    let state = match j.state {
        JobState::Queued => "queued",
        JobState::Running => "running",
        JobState::Paused => "paused",
        JobState::Done => "done",
        JobState::Failed => "failed",
        JobState::Cancelled => "cancelled",
    };
    let time = match (j.state, j.eta) {
        (JobState::Running, Some(eta)) => format!("ETA {}", clock(eta)),
        (JobState::Running, None) => "starting".into(),
        (JobState::Queued, _) => "waiting".into(),
        (JobState::Paused, _) => format!("paused at {}", clock(j.elapsed)),
        _ => format!("took {}", clock(j.elapsed)),
    };
    let error = j
        .error
        .as_ref()
        .map(|e| format!("  ({})", e.message))
        .unwrap_or_default();
    let uses = match &j.details.speech {
        Some(speech) => {
            let device = speech
                .device
                .as_deref()
                .map(|d| format!(" on {d}"))
                .unwrap_or_default();
            let speakers = speech
                .speakers_by
                .as_deref()
                .map(|by| format!(", speakers by {by}"))
                .unwrap_or_default();
            format!(
                "  ({}{device}, language {}{speakers})",
                speech.model,
                speech.language.as_deref().unwrap_or("auto")
            )
        }
        None => String::new(),
    };
    format!(
        "{:<4} {:<9} {:>3}%  {:<10} {}{uses}{error}",
        j.id,
        state,
        (j.progress * 100.0).floor(),
        time,
        j.title
    )
}
