use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::test_support::Fixture;
use vidcut_interop::subtitles::parse;
use vidcut_project::retime::{Spoken, word_starts};
use vidcut_project::subtitles::fill_times;
use vidcut_project::time::Rational;
use vidcut_project::transcript::{Layout, Said, Speech, Timing, Word, cues};

fn req(method: &str, params: Value) -> Value {
    json!({ "method": method, "params": params })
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

fn spoken(text: &str, start: f64) -> Spoken {
    Spoken {
        start,
        end: start + 0.3,
        text: text.into(),
    }
}

fn words_of(f: &Fixture, cue: &str) -> Vec<i64> {
    f.editor
        .project()
        .subtitles(&f.sheet())
        .iter()
        .flat_map(|t| &t.cues)
        .find(|c| c.id.to_string() == cue)
        .unwrap()
        .times()
}

fn one_cue(f: &mut Fixture) {
    f.ok(req(
        "subtitles.add",
        json!({"text": "one two three", "at": "0f", "duration": "100f", "words": [0, 40, 80]}),
    ));
}

#[test]
fn a_cue_from_speech_keeps_its_words_starts() {
    let said = Said {
        start: 1.0,
        end: 2.5,
        text: "Hello big world.".into(),
        words: vec![
            word("Hello", 1.0, 1.3),
            word("big", 1.4, 1.7),
            word("world.", 2.0, 2.5),
        ],
        speech: vec![(1.0, 2.5)],
    };
    let fps = Rational::new(25, 1).unwrap();
    let layout = Layout {
        chars: 42,
        lines: 1,
        gap: 0,
    };
    let made = cues(&[said], fps, layout);
    assert_eq!(made[0].start, 25);
    assert_eq!(made[0].words, vec![0, 10, 25]);
}

#[test]
fn trimming_a_cues_start_shifts_its_words() {
    let mut f = Fixture::new(&[]);
    one_cue(&mut f);
    f.ok(req("subtitles.set", json!({"cue": "q1", "start": "30f"})));
    assert_eq!(words_of(&f, "q1"), vec![0, 10, 50]);
}

#[test]
fn a_ripple_delete_inside_a_cue_moves_the_cut_word_to_the_second_part() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 250);
    one_cue(&mut f);
    f.ok(req("edit.delete_range", json!({"range": "30f..50f"})));
    assert_eq!(words_of(&f, "q2"), vec![0, 0, 30]);
}

#[test]
fn splitting_a_cue_rebases_the_right_parts_words() {
    let mut f = Fixture::new(&[]);
    one_cue(&mut f);
    let r = f.ok(req("subtitles.split", json!({"cue": "q1", "at": "50f"})));
    let right = r.result["cue"].as_str().unwrap().to_string();
    assert_eq!(words_of(&f, &right), vec![0, 0, 30]);
}

#[test]
fn new_text_with_more_words_spreads_them_by_their_characters() {
    let mut f = Fixture::new(&[]);
    one_cue(&mut f);
    f.ok(req(
        "subtitles.set",
        json!({"cue": "q1", "text": "one two three four"}),
    ));
    assert_eq!(words_of(&f, "q1"), vec![0, 21, 42, 73]);
}

#[test]
fn word_times_that_dont_match_the_text_are_refused() {
    let mut f = Fixture::new(&[]);
    one_cue(&mut f);
    let e = f.err(req("subtitles.set", json!({"cue": "q1", "words": [0, 10]})));
    assert_eq!(e.message, "the text has 3 word(s) and 2 word time(s)");
}

#[test]
fn a_cues_words_take_the_heard_words_times() {
    let cue = vec!["Hello,".to_string(), "big".into(), "world".into()];
    let heard = [
        spoken("hello", 1.0),
        spoken("big", 1.5),
        spoken("world", 2.0),
    ];
    assert_eq!(
        word_starts(&[cue], &heard),
        vec![vec![Some(1.0), Some(1.5), Some(2.0)]]
    );
}

#[test]
fn an_unmatched_word_is_spread_between_its_neighbors() {
    assert_eq!(
        fill_times(&[Some(1.0), None, Some(3.0)], &[2.0, 2.0, 2.0], 0.0, 4.0),
        vec![1.0, 2.0, 3.0]
    );
}

#[test]
fn webvtt_timestamps_become_word_times() {
    let vtt =
        "WEBVTT\n\n00:00:01.000 --> 00:00:04.000\none <00:00:02.000>two <00:00:03.000>three\n";
    let (read, _, _) = parse(vtt.as_bytes(), Path::new("a.vtt")).unwrap();
    assert_eq!(read.cues[0].words, vec![1.0, 2.0, 3.0]);
}

#[test]
fn a_reversed_webvtt_cue_keeps_its_word_time_inside_the_span() {
    let vtt = "WEBVTT\n\n00:00:02.000 --> 00:00:01.000\nhello <00:00:01.500>world\n";
    let (read, _, _) = parse(vtt.as_bytes(), Path::new("a.vtt")).unwrap();
    assert_eq!(read.cues[0].words, vec![1.0, 1.5]);
}

fn kept_speech(f: &mut Fixture) {
    let said = vec![
        Said {
            start: 0.2,
            end: 1.0,
            text: "one two".into(),
            words: vec![word("one", 0.2, 0.5), word("two", 0.6, 1.0)],
            speech: vec![(0.2, 1.0)],
        },
        Said {
            start: 2.2,
            end: 3.0,
            text: "three four".into(),
            words: vec![word("three", 2.2, 2.5), word("four", 2.6, 3.0)],
            speech: vec![(2.2, 3.0)],
        },
    ];
    let speech = Speech {
        model: "Parakeet Ultra".into(),
        device: "CPU".into(),
        language: Some("en".into()),
        timing: Timing::Words,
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
    };
    f.env
        .transcripts
        .insert("/media/1.mp4".into(), Arc::new(speech));
}

fn spoken_fixture() -> Fixture {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 250);
    kept_speech(&mut f);
    f
}

#[test]
fn updating_word_timings_for_one_cue_leaves_other_cues_alone() {
    let mut f = spoken_fixture();
    f.ok(req(
        "subtitles.add",
        json!({"text": "one two", "at": "0f", "duration": "50f"}),
    ));
    f.ok(req(
        "subtitles.add",
        json!({"text": "three four", "at": "50f", "duration": "50f"}),
    ));
    let r = f.ok(req("subtitles.time_words", json!({"cues": "q2"})));
    assert_eq!(r.result["cues"], 1);
    assert_eq!(r.result["matched"], 2);
    assert_eq!(words_of(&f, "q1"), Vec::<i64>::new());
    assert_eq!(words_of(&f, "q2"), vec![5, 15]);
}

#[test]
fn updating_one_cue_finds_its_hidden_track_without_naming_track() {
    let mut f = spoken_fixture();
    f.ok(req("track.add", json!({"kind": "subtitle"})));
    f.ok(req("track.add", json!({"kind": "subtitle"})));
    f.ok(req(
        "subtitles.add",
        json!({"track": "S2", "text": "one two", "at": "0f", "duration": "50f"}),
    ));
    let r = f.ok(req("subtitles.time_words", json!({"cues": "q1"})));
    assert_eq!(r.result["track"], "S2");
    assert_eq!(words_of(&f, "q1"), vec![5, 15]);
}

#[test]
fn updating_one_cue_ignores_in_out_marks_when_range_is_omitted() {
    let mut f = spoken_fixture();
    f.ok(req(
        "subtitles.add",
        json!({"text": "three four", "at": "50f", "duration": "50f"}),
    ));
    f.ok(req("marks.set", json!({"in": "0f", "out": "25f"})));
    f.ok(req("subtitles.time_words", json!({"cues": "q1"})));
    assert_eq!(words_of(&f, "q1"), vec![5, 15]);
}

#[test]
fn updating_cues_on_different_tracks_without_track_is_refused() {
    let mut f = spoken_fixture();
    f.ok(req("track.add", json!({"kind": "subtitle"})));
    f.ok(req("track.add", json!({"kind": "subtitle"})));
    f.ok(req(
        "subtitles.add",
        json!({"track": "S1", "text": "one two", "at": "0f", "duration": "50f"}),
    ));
    f.ok(req(
        "subtitles.add",
        json!({"track": "S2", "text": "three four", "at": "50f", "duration": "50f"}),
    ));
    let e = f.err(req("subtitles.time_words", json!({"cues": ["q1", "q2"]})));
    assert_eq!(e.message, "the cues to time are on different tracks");
}

#[test]
fn updating_a_cue_not_on_the_named_track_is_refused() {
    let mut f = spoken_fixture();
    f.ok(req("track.add", json!({"kind": "subtitle"})));
    f.ok(req("track.add", json!({"kind": "subtitle"})));
    f.ok(req(
        "subtitles.add",
        json!({"track": "S1", "text": "one two", "at": "0f", "duration": "50f"}),
    ));
    f.ok(req(
        "subtitles.add",
        json!({"track": "S2", "text": "three four", "at": "50f", "duration": "50f"}),
    ));
    let e = f.err(req(
        "subtitles.time_words",
        json!({"track": "S1", "cues": ["q1", "q2"]}),
    ));
    assert_eq!(e.message, "q2 is not on S1");
}

#[test]
fn updating_one_cue_on_a_locked_track_is_refused() {
    let mut f = spoken_fixture();
    f.ok(req(
        "subtitles.add",
        json!({"text": "one two", "at": "0f", "duration": "50f"}),
    ));
    f.ok(req("track.set", json!({"track": "S1", "locked": true})));
    let e = f.err(req("subtitles.time_words", json!({"cues": "q1"})));
    assert_eq!(e.message, "subtitle track S1 is locked");
}

#[test]
fn describe_names_update_word_timings_when_cues_are_given() {
    let mut f = Fixture::new(&[]);
    f.ok(req(
        "subtitles.add",
        json!({"text": "one two", "at": "0f", "duration": "50f"}),
    ));
    assert_eq!(
        vidcut_edit::describe::describe(
            &f.sheet(),
            &vidcut_commands::Request::from_parts(
                "subtitles.time_words",
                Some(json!({"cues": ["q1"]})),
            )
            .unwrap(),
            Some(f.editor.project()),
        ),
        "Update Word Timings on \u{201c}one two\u{201d}"
    );
}

#[test]
fn describe_names_synchronize_word_timings_for_a_track() {
    let f = Fixture::new(&[]);
    assert_eq!(
        vidcut_edit::describe::describe(
            &f.sheet(),
            &vidcut_commands::Request::from_parts(
                "subtitles.time_words",
                Some(json!({"track": "S1"}))
            )
            .unwrap(),
            Some(f.editor.project()),
        ),
        "Synchronize Word Timings on S1"
    );
}
