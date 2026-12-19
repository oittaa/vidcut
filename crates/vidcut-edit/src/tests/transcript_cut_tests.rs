use serde_json::json;

use crate::test_support::{Fixture, row};
use vidcut_project::speech::{FindSpeech, SpeechModel};
use vidcut_project::time::Rational;
use vidcut_project::transcript::{
    Asked, Said, Speech, Timing, Word, sounding, spoken, word_frames,
};

fn speech(model: &str, timing: Timing, said: Vec<Said>) -> Speech {
    Speech {
        model: model.into(),
        device: "CPU".into(),
        language: Some("en".into()),
        timing,
        pieces: 1,
        longest_piece: 10.0,
        said,
        warnings: Vec::new(),
        found: Default::default(),
        sound_db: None,
        speakers: None,
        speakers_by: None,
        signatures: Default::default(),
        notes: Vec::new(),
    }
}

fn word(text: &str, start: f64, end: f64) -> Word {
    Word {
        start,
        end,
        text: text.into(),
        joined: false,
        speaker: None,
    }
}

#[test]
fn only_a_models_own_word_times_are_kept() {
    let heard = speech(
        "Parakeet Ultra",
        Timing::Words,
        vec![
            Said {
                start: 0.0,
                end: 2.0,
                text: "hello there".into(),
                words: vec![word("hello", 1.0, 1.4)],
                speech: vec![(0.0, 2.0)],
            },
            Said {
                start: 2.0,
                end: 4.0,
                text: "guessed words".into(),
                words: Vec::new(),
                speech: vec![(2.0, 4.0)],
            },
        ],
    );
    let words = spoken(&heard).unwrap();
    assert_eq!(words, vec![word("hello", 1.0, 1.4)]);
    let fps = Rational::new(25, 1).unwrap();
    assert_eq!(
        word_frames(&words, fps, 100, 200),
        vec![("hello".into(), 125, 135)]
    );
}

#[test]
fn a_model_that_times_phrases_is_refused() {
    let heard = speech("Whisper large-v3", Timing::Phrases, Vec::new());
    assert_eq!(
        spoken(&heard).unwrap_err(),
        "Whisper large-v3 times phrases, not words"
    );
}

#[test]
fn a_model_with_no_times_is_refused() {
    let heard = speech("Qwen3-ASR 1.7B", Timing::Pauses, Vec::new());
    assert_eq!(
        spoken(&heard).unwrap_err(),
        "Qwen3-ASR 1.7B has no word times"
    );
}

fn fixture() -> Fixture {
    Fixture::new(&[(10.0, true)])
}

fn req(method: &str, params: serde_json::Value) -> serde_json::Value {
    json!({ "method": method, "params": params })
}

#[test]
fn cutting_words_closes_the_gap_with_ripple_off() {
    let mut f = fixture();
    let c1 = f.append("m1", 0, 100);
    f.ok(req("project.set", json!({"ripple_on": false})));
    let mut ids = f.editor.project().next_id.clone();
    let (_, c4, _, _, _, c8) = (
        ids.alloc_clip(),
        ids.alloc_clip(),
        ids.alloc_clip(),
        ids.alloc_clip(),
        ids.alloc_clip(),
        ids.alloc_clip(),
    );
    let r = f.ok(req(
        "edit.ripple_delete_words",
        json!({
            "words": [
                {"text": "one", "start": 10, "end": 20},
                {"text": "two", "start": 20, "end": 30},
                {"text": "four", "start": 50, "end": 60}
            ]
        }),
    ));
    assert_eq!(r.result["frames"], 30);
    assert_eq!(
        r.result["removed"],
        json!([{"start": 10, "end": 30}, {"start": 50, "end": 60}])
    );
    assert_eq!(
        f.v1(),
        vec![row(c1, 0, 10, 0), row(c8, 10, 20, 30), row(c4, 30, 40, 60)]
    );
    assert!(!f.editor.project().settings.ripple_on);
}

fn levels(parts: &[(f32, usize)]) -> Vec<f32> {
    parts
        .iter()
        .flat_map(|&(level, frames)| std::iter::repeat_n(level, frames))
        .collect()
}

#[test]
fn half_a_second_of_quiet_parts_the_sound() {
    let l = levels(&[(0.5, 20), (0.0, 20), (0.5, 20)]);
    assert_eq!(
        sounding(&l, 512, -40.0),
        vec![(0, 20 * 512), (40 * 512, 60 * 512)]
    );
}

#[test]
fn a_shorter_quiet_stays_inside_the_sound() {
    let l = levels(&[(0.5, 20), (0.0, 10), (0.5, 20)]);
    assert_eq!(sounding(&l, 512, -40.0), vec![(0, 50 * 512)]);
}

#[test]
fn words_found_at_another_sound_level_arent_used_again() {
    let mut kept = speech("Parakeet Ultra", Timing::Words, Vec::new());
    kept.found = FindSpeech::Sound;
    kept.sound_db = Some(-40.0);
    let asked = Asked {
        model: SpeechModel::ParakeetUltra,
        model_file: None,
        vad_file: None,
        language: None,
        download: false,
        find: Some(FindSpeech::Sound),
        sound_db: Some(-50.0),
        speakers: false,
        speaker_model: Default::default(),
        send: false,
        xai: None,
        google: None,
    };
    assert!(!asked.made(&kept));
}

fn kept_hello(f: &mut Fixture) {
    let said = Said {
        start: 1.0,
        end: 2.0,
        text: "Hello there".into(),
        words: vec![word("Hello", 1.0, 1.4), word("there", 1.5, 2.0)],
        ..Default::default()
    };
    let kept = speech("xAI Grok Transcribe", Timing::Words, vec![said]);
    f.env
        .transcripts
        .insert("/media/1.mp4".into(), std::sync::Arc::new(kept));
}

#[test]
fn subtitles_from_the_transcript_take_its_words_without_hearing() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 250);
    kept_hello(&mut f);
    f.ok(
        json!({"method": "subtitles.transcribe", "params": {"hear": "transcript", "model": "xai"}}),
    );
    let texts: Vec<&str> = f.editor.project().subtitles(&f.sheet())[0]
        .cues
        .iter()
        .map(|c| c.text.as_str())
        .collect();
    assert_eq!(texts, vec!["Hello there"]);
}

#[test]
fn subtitles_from_the_transcript_name_the_model_that_made_it() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 250);
    kept_hello(&mut f);
    let r = f.ok(json!({"method": "subtitles.transcribe", "params": {"hear": "transcript"}}));
    assert_eq!(r.result["model"], "xAI Grok Transcribe");
}

#[test]
fn subtitles_from_the_transcript_take_its_language_not_the_one_asked() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 250);
    kept_hello(&mut f);
    let r = f.ok(json!({"method": "subtitles.transcribe", "params": {
        "hear": "transcript", "language": "fi"
    }}));
    assert_eq!(r.result["language"], "en");
}

#[test]
fn only_the_file_without_a_transcript_would_be_sent() {
    let mut f = Fixture::new(&[(10.0, true), (20.0, true)]);
    f.append("m1", 0, 250);
    f.append("m2", 0, 500);
    kept_hello(&mut f);
    let e = f.err(
        json!({"method": "subtitles.transcribe", "params": {"hear": "transcript", "model": "xai"}}),
    );
    assert_eq!(
        e.message,
        "1 file would be sent to xAI: 00:00:20.000 of audio, about 1 MB, less than $0.01 at \
         $0.10 an hour. Pass send (--send) to upload it"
    );
}
