use vidcut_commands::{LoudnessAnswer, Response, SoundAnswer, SpeakersMatchAnswer};

pub(super) fn print(r: &Response, answer: &SoundAnswer) {
    for w in &r.warnings {
        eprintln!("vidcut: warning: {w}");
    }
    match answer {
        SoundAnswer::SpeakersMatch(a) => speakers_match(r, a),
        SoundAnswer::SpeakersReset(_) => {
            let verb = if r.dry_run { "would reset" } else { "reset" };
            println!("{verb} speaker data (rev {})", r.rev);
        }
        SoundAnswer::LoudnessGet(a)
        | SoundAnswer::LoudnessSet(a)
        | SoundAnswer::LoudnessReset(a) => {
            println!("{}", loudness_line(a));
        }
        other => println!(
            "{}",
            serde_json::to_string_pretty(&vidcut_json::answer_to_public_json(
                &vidcut_commands::Answer::Sound(other.clone()),
                &r.track_names
            ))
            .unwrap_or_default()
        ),
    }
}

fn speakers_match(r: &Response, a: &SpeakersMatchAnswer) {
    let verb = if r.dry_run { "would match" } else { "matched" };
    println!(
        "{verb} {} known voice(s) and {} cross-clip speaker(s) ({} cue(s) updated, rev {})",
        a.known.len(),
        a.matched.len(),
        a.cues,
        r.rev
    );
    for m in a.known.iter().chain(a.matched.iter()) {
        println!(
            "  {}/{}/{} -> {} ({:.2})",
            m.media, m.stream, m.speaker, m.name, m.score
        );
    }
}

fn loudness_line(a: &LoudnessAnswer) -> String {
    let unit = if a.absolute { "LUFS" } else { "LU" };
    let shown = |x: Option<f64>| match x {
        Some(x) if a.absolute => format!("{x:.1}"),
        Some(x) => format!("{:+.1}", x - a.target),
        None => "--".into(),
    };
    let peak = match a.reading.true_peak {
        Some(x) => format!("{x:.1} dBTP"),
        None => "--".into(),
    };
    format!(
        "{} ({unit}, 0 LU = {:.1} LUFS): M {} (max {}), short {} (max {}), range {:.1} LU, integrated {}, true peak {peak}",
        if a.reading.running {
            "running"
        } else {
            "paused"
        },
        a.target,
        shown(a.reading.momentary),
        shown(a.reading.momentary_max),
        shown(a.reading.short),
        shown(a.reading.short_max),
        a.reading.range,
        shown(a.reading.integrated),
    )
}
