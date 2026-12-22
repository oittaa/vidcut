use vidcut_commands::{
    Response, RetimeCorrection, RetimeErrors, SubtitlesAnswer, SubtitlesRetimeAnswer,
    SubtitlesTimeWordsAnswer, SubtitlesTranscribeAnswer,
};
use vidcut_project::transcript::Timing;

use super::clock;

pub(super) fn print(r: &Response, answer: &SubtitlesAnswer) {
    for w in &r.warnings {
        eprintln!("vidcut: warning: {w}");
    }
    match answer {
        SubtitlesAnswer::Transcribe(a) => transcribe(r, a),
        SubtitlesAnswer::TimeWords(a) => time_words(r, a),
        SubtitlesAnswer::Retime(a) => retime(r, a),
        other => println!(
            "{}",
            serde_json::to_string_pretty(&vidcut_json::answer_to_public_json(
                &vidcut_commands::Answer::Subtitles(other.clone()),
                &r.track_names
            ))
            .unwrap_or_default()
        ),
    }
}

fn transcribe(r: &Response, a: &SubtitlesTranscribeAnswer) {
    for n in &a.notes {
        eprintln!("vidcut: {n}");
    }
    for w in &a.warnings {
        eprintln!("vidcut: warning: {w}");
    }
    let verb = if r.dry_run { "would add" } else { "added" };
    match a.track {
        Some(track) => println!(
            "{verb} {} cue(s) on {} (rev {})",
            a.cues.len(),
            r.track_names.subtitle_name(track),
            r.rev
        ),
        None => println!("no speech found (rev {})", r.rev),
    }
    let timing = match a.timing {
        Timing::Words => "its words",
        Timing::Phrases => "its phrases",
        Timing::Pauses => "the pauses",
    };
    let speakers = a
        .speakers_by
        .as_deref()
        .map(|by| format!(", speakers by {by}"))
        .unwrap_or_default();
    println!(
        "  {} on {}, language {}{speakers}, timed by {timing}, {} piece(s) of up to {:.0} s",
        a.model,
        a.device.as_deref().unwrap_or_default(),
        a.language.as_deref().unwrap_or("not told"),
        a.pieces,
        a.longest_piece
    );
}

fn time_words(r: &Response, a: &SubtitlesTimeWordsAnswer) {
    for w in &a.warnings {
        eprintln!("vidcut: warning: {w}");
    }
    println!(
        "timed {} cue(s) on {}: {} of {} word(s) matched the speech (rev {})",
        a.cues,
        r.track_names.subtitle_name(a.track),
        a.matched,
        a.words,
        r.rev
    );
    if !a.unmatched.is_empty() {
        let ids: Vec<String> = a.unmatched.iter().map(ToString::to_string).collect();
        println!("  no word heard, spread: {}", ids.join(", "));
    }
}

fn retime(r: &Response, a: &SubtitlesRetimeAnswer) {
    for w in &a.warnings {
        eprintln!("vidcut: warning: {w}");
    }
    let verb = if r.dry_run { "would move" } else { "moved" };
    println!(
        "{verb} {} of {} cue(s) on {}: {} (rev {})",
        a.moved,
        a.cues,
        r.track_names.subtitle_name(a.track),
        retime_correction(&a.correction),
        r.rev
    );
    if let Some(s) = &a.speech {
        println!(
            "  speech: {}, scoring {} against {} at {}: {} times as high, {} needed",
            retime_secs(s.offset),
            s.peak,
            s.rival,
            retime_secs(s.rival_offset),
            s.clarity.map_or("far".into(), |c| format!("{c:.2}")),
            s.needed
        );
    }
    if let Some(w) = &a.words {
        println!(
            "  words: {} of {} cue(s) matched, heard by {} on {}, language {}",
            w.matched,
            a.cues,
            w.model,
            w.device.as_deref().unwrap_or_default(),
            w.language.as_deref().unwrap_or("not told")
        );
        if let Some(errors) = w.speech_errors {
            println!("  after the speech's offset: {}", retime_errors(errors));
        }
        if let Some(errors) = a.correction.errors {
            println!("  after the correction: {}", retime_errors(errors));
        }
    }
}

fn retime_secs(secs: f64) -> String {
    format!("{secs:+.2} s")
}

fn retime_errors(e: RetimeErrors) -> String {
    format!(
        "median {:.2} s, 90% within {:.2} s, {:.1}% within 0.5 s",
        e.median,
        e.p90,
        e.within * 100.0
    )
}

fn retime_correction(c: &RetimeCorrection) -> String {
    let speed = match (c.plan.speed, c.plan.ratio.as_deref()) {
        (s, Some(r)) if s != 1.0 => format!(" at {r} the speed (×{s:.5})"),
        (s, None) if s != 1.0 => format!(" at ×{s:.5} the speed"),
        _ => String::new(),
    };
    let base = match c.plan.sections.as_slice() {
        [one] => format!("{}{speed}", retime_secs(one.offset)),
        many => format!(
            "{} sections{speed}: {}",
            many.len(),
            many.iter()
                .map(|s| format!("{} from {}", retime_secs(s.offset), clock(s.from)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    match c.plan.snapped {
        0 => base,
        n => format!("{n} cue(s) to their words, the others {base}"),
    }
}
