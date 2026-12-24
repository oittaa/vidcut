use vidcut_commands::{LoudnessAnswer, Response, SoundAnswer, SpeakersMatchAnswer};
use vidcut_project::model::BusOrTrack;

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
            loudness(r, a);
        }
        other => println!(
            "{}",
            vidcut_json::pretty_answer_json(
                &vidcut_commands::Answer::Sound(other.clone()),
                &r.track_names
            )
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

fn loudness(r: &Response, a: &LoudnessAnswer) {
    let unit = if a.absolute { "LUFS" } else { "LU" };
    let state = if a.running { "running" } else { "paused" };
    println!("{state} ({unit}, 0 LU = {:.1} LUFS)", a.target);
    let h = &a.history;
    let curves = [
        (h.integrated, "Integrated"),
        (h.momentary, "Momentary"),
        (h.short, "Short Term"),
    ];
    let curves: Vec<&str> = (curves.into_iter())
        .filter_map(|(on, name)| on.then_some(name))
        .collect();
    let curves = match curves.is_empty() {
        true => "no curve".into(),
        false => curves.join(", "),
    };
    println!("Loudness History: {}, {curves}", h.bus);
    let shown = |x: Option<f64>| match x {
        Some(x) if a.absolute => format!("{x:.1}"),
        Some(x) => format!("{:+.1}", x - a.target),
        None => "--".into(),
    };
    for b in &a.buses {
        let name = match b.bus {
            Some(BusOrTrack::Bus(id)) => id.to_string(),
            Some(BusOrTrack::Track(id)) => r.track_names.track_name(id),
            None => "mix".into(),
        };
        let m = &b.reading;
        let peak = match m.true_peak {
            Some(x) => format!("{x:.1} dBTP"),
            None => "--".into(),
        };
        println!(
            "{name}: M {} (max {}), short {} (max {}), range {:.1} LU, integrated {}, true peak {peak}",
            shown(m.momentary),
            shown(m.momentary_max),
            shown(m.short),
            shown(m.short_max),
            m.range,
            shown(m.integrated),
        );
    }
}
