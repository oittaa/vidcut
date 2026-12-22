use vidcut_project::analysis::{SilenceSettings, SpeechSettings, non_speech, silences};

use super::ducking::Measured;
use super::sounds::FileSound;

pub(crate) fn quiet_parts(
    heard: &[(FileSound, Measured)],
    (a, b): (i64, i64),
    per_frame: f64,
    s: &SilenceSettings,
    speech: Option<&SpeechSettings>,
) -> Vec<(i64, i64)> {
    let range = (a as f64 * per_frame, b as f64 * per_frame);
    let mut quiet = vec![range];
    for (sound, measured) in heard {
        let (from, to) = (sound.from.max(range.0), sound.to.min(range.1));
        if from >= to {
            continue;
        }
        let min = sound.seconds(s.min as f64 * per_frame);
        let found = sound.parts((from, to), |x, y| match (measured, speech) {
            (Measured::Speech(va), Some(speech)) => {
                let min_speech = sound.seconds(speech.min_speech as f64 * per_frame);
                non_speech(va, x, y, speech.threshold, min_speech, min)
            }
            (Measured::Levels(l), None) => silences(l, x, y, sound.limit(s.threshold_db)),
            _ => Vec::new(),
        });
        quiet = quiet_in(&quiet, (from, to), &found);
    }
    let frames = quiet
        .into_iter()
        .map(|(x, y)| (x / per_frame, y / per_frame));
    with_margins(frames, (a, b), s)
}

fn quiet_in(quiet: &[(f64, f64)], (from, to): (f64, f64), found: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut allowed: Vec<(f64, f64)> = vec![(f64::NEG_INFINITY, from)];
    for &(x, y) in found.iter().chain([&(to, f64::INFINITY)]) {
        match allowed.last_mut() {
            Some(last) if x <= last.1 => last.1 = y,
            _ => allowed.push((x, y)),
        }
    }
    (quiet.iter())
        .flat_map(|&(x, y)| allowed.iter().map(move |&(a, b)| (x.max(a), y.min(b))))
        .filter(|(x, y)| y > x)
        .collect()
}

fn with_margins(
    quiet: impl Iterator<Item = (f64, f64)>,
    (a, b): (i64, i64),
    s: &SilenceSettings,
) -> Vec<(i64, i64)> {
    let least = s.min as f64 - 1e-6;
    (quiet.filter(|(x, y)| y - x >= least))
        .filter_map(|(x, y)| {
            let x = match x <= a as f64 + 1e-6 {
                true => a as f64,
                false => x + s.post_tail as f64,
            };
            let y = match y >= b as f64 - 1e-6 {
                true => b as f64,
                false => y - s.pre_head as f64,
            };
            let (x, y) = ((x - 1e-6).ceil() as i64, (y + 1e-6).floor() as i64);
            let (x, y) = (x.max(a), y.min(b));
            (y > x).then_some((x, y))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_parts_keep_heads_and_tails() {
        let s = SilenceSettings {
            threshold_db: -40.0,
            pre_head: 2,
            post_tail: 3,
            min: 5,
        };
        let quiet = [(100.0, 110.0), (115.0, 130.0), (132.0, 140.0)];
        assert_eq!(
            with_margins(quiet.into_iter(), (100, 140), &s),
            vec![(100, 108), (118, 128), (135, 140)]
        );
    }
}
