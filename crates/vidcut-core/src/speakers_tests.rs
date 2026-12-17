use vidcut_project::model::NextIds;
use vidcut_project::speakers::{Assigned, Speakers};
use vidcut_project::time::Rational;
use vidcut_project::transcript::{Layout, Said, Turn, Word, cues, give_speakers};

fn word(text: &str, start: f64, end: f64, speaker: Option<u32>) -> Word {
    Word {
        start,
        end,
        text: text.into(),
        joined: false,
        speaker,
    }
}

fn said(words: Vec<Word>) -> Said {
    Said {
        start: 0.0,
        end: 10.0,
        text: String::new(),
        words,
        speech: Vec::new(),
    }
}

fn turn(start: f64, end: f64, speaker: u32) -> Turn {
    Turn {
        start,
        end,
        speaker,
    }
}

#[test]
fn a_word_takes_the_speaker_heard_over_most_of_it() {
    let mut heard = vec![said(vec![word("hello", 1.0, 2.0, None)])];
    give_speakers(&mut heard, &[turn(0.0, 1.3, 1), turn(1.3, 3.0, 2)]);
    assert_eq!(heard[0].words[0].speaker, Some(2));
}

#[test]
fn a_word_between_turns_has_no_speaker() {
    let mut heard = vec![said(vec![word("the", 2.0, 2.2, None)])];
    give_speakers(&mut heard, &[turn(0.0, 1.5, 1), turn(2.5, 4.0, 2)]);
    assert_eq!(heard[0].words[0].speaker, None);
}

#[test]
fn a_word_outside_every_turn_has_no_speaker() {
    let mut heard = vec![said(vec![word("hello", 5.0, 6.0, Some(3))])];
    give_speakers(&mut heard, &[turn(0.0, 1.0, 1)]);
    assert_eq!(heard[0].words[0].speaker, None);
}

#[test]
fn a_cue_ends_where_the_speaker_changes() {
    let heard = vec![said(vec![
        word("yes", 0.0, 0.4, Some(1)),
        word("no", 0.5, 0.9, Some(2)),
    ])];
    let layout = Layout {
        chars: 42,
        lines: 1,
        gap: 0,
    };
    let texts: Vec<String> = cues(&heard, Rational::new(25, 1).unwrap(), layout)
        .into_iter()
        .map(|m| m.text)
        .collect();
    assert_eq!(texts, ["yes", "no"]);
}

#[test]
fn a_speaker_is_the_runs_person_until_linked() {
    let m1 = NextIds::first().alloc_media();
    let s = Speakers::default();
    assert_eq!(s.person(m1, 0, "r7", 2, 1.0), "r7/2");
}

#[test]
fn a_linked_speaker_is_the_person_it_was_linked_to() {
    let mut ids = NextIds::first();
    let _ = ids.alloc_media();
    let m2 = ids.alloc_media();
    let mut s = Speakers::default();
    s.links.insert("m2/0/1".into(), "r7/2".into());
    assert_eq!(s.person(m2, 0, "r9", 1, 1.0), "r7/2");
}

#[test]
fn an_assigned_word_is_its_new_persons() {
    let m1 = NextIds::first().alloc_media();
    let mut s = Speakers::default();
    s.assign(Assigned {
        media: m1,
        stream: 0,
        start: 4.0,
        end: 6.0,
        person: "r7/1".into(),
    });
    assert_eq!(s.person(m1, 0, "r7", 2, 5.0), "r7/1");
}

#[test]
fn an_assigned_word_without_a_speaker_is_its_new_persons() {
    let m1 = NextIds::first().alloc_media();
    let mut s = Speakers::default();
    s.assign(Assigned {
        media: m1,
        stream: 0,
        start: 4.0,
        end: 6.0,
        person: "will".into(),
    });
    let w = word("road", 5.0, 5.4, None);
    assert_eq!(s.word(m1, 0, Some("r7"), &w).as_deref(), Some("will"));
}

#[test]
fn assigning_no_one_gives_the_words_back_to_their_speaker() {
    let m1 = NextIds::first().alloc_media();
    let mut s = Speakers::default();
    let a = |person: &str| Assigned {
        media: m1,
        stream: 0,
        start: 4.0,
        end: 6.0,
        person: person.into(),
    };
    s.assign(a("r7/1"));
    s.assign(a(""));
    assert!(s.assigned.is_empty());
}

#[test]
fn assigning_inside_a_stretch_keeps_the_words_around_it() {
    let m1 = NextIds::first().alloc_media();
    let mut s = Speakers::default();
    let a = |start: f64, end: f64, person: &str| Assigned {
        media: m1,
        stream: 0,
        start,
        end,
        person: person.into(),
    };
    s.assign(a(0.0, 10.0, "will"));
    s.assign(a(4.0, 6.0, "nikki"));
    assert_eq!(s.assigned_to(m1, 0, 8.0).as_deref(), Some("will"));
}

#[test]
fn a_person_made_up_by_name_is_called_that() {
    assert_eq!(Speakers::default().name("Will"), "Will");
}

#[test]
fn an_unnamed_person_is_speaker_and_its_number() {
    assert_eq!(Speakers::default().name("r7/3"), "Speaker 3");
}

fn signed_speech(
    run: &str,
    words: Vec<Word>,
    sigs: &[(u32, f64, [f32; 4])],
) -> std::sync::Arc<vidcut_project::transcript::Speech> {
    let mut signatures = std::collections::BTreeMap::new();
    for &(spk, secs, vec) in sigs {
        signatures.insert(
            spk,
            vidcut_project::voices::Signature {
                model: vidcut_project::voices::MODEL.into(),
                secs,
                vector: vidcut_project::voices::normalize(&vec).unwrap(),
            },
        );
    }
    std::sync::Arc::new(vidcut_project::transcript::Speech {
        model: "test".into(),
        device: "cpu".into(),
        language: Some("en".into()),
        timing: vidcut_project::transcript::Timing::Words,
        pieces: 1,
        longest_piece: 10.0,
        said: vec![said(words)],
        warnings: Vec::new(),
        found: vidcut_project::speech::FindSpeech::Sound,
        sound_db: None,
        speakers: Some(run.into()),
        speakers_by: Some("sortformer".into()),
        signatures,
        notes: Vec::new(),
    })
}

fn two_clip_fixture() -> crate::test_support::Fixture {
    let mut f = crate::test_support::Fixture::new(&[(10.0, true), (10.0, true)]);
    let alice = [1.0, 0.0, 0.0, 0.0];
    let bob = [0.0, 1.0, 0.0, 0.0];
    let carol = [0.0, 0.0, 1.0, 0.0];
    f.env.transcripts.insert(
        std::path::PathBuf::from("/media/1.mp4"),
        signed_speech(
            "run1",
            vec![
                word("hello", 0.5, 1.5, Some(1)),
                word("there", 3.0, 4.0, Some(2)),
            ],
            &[(1, 4.0, alice), (2, 4.0, bob)],
        ),
    );
    f.env.transcripts.insert(
        std::path::PathBuf::from("/media/2.mp4"),
        signed_speech(
            "run2",
            vec![
                word("again", 0.5, 1.5, Some(1)),
                word("world", 3.0, 4.0, Some(2)),
            ],
            &[(1, 4.0, carol), (2, 4.0, alice)],
        ),
    );
    f
}

#[test]
fn speakers_match_links_cross_clip_voices_and_undoes_cleanly() {
    use serde_json::json;
    let mut f = two_clip_fixture();
    f.append("m1", 0, 250);
    f.append("m2", 0, 250);
    f.ok(json!({
        "method": "subtitles.add",
        "params": {"track": "S1", "at": "0f", "end": "50f", "text": "hello", "speaker": "run1/1"}
    }));
    f.ok(json!({
        "method": "subtitles.add",
        "params": {"track": "S1", "at": "300f", "end": "350f", "text": "world", "speaker": "run2/2"}
    }));

    let r = f.ok(json!({"method": "speakers.match", "params": {}}));
    assert_eq!(r.result["matched"].as_array().unwrap().len(), 1);
    assert_eq!(r.result["cues"], 1);
    assert_eq!(
        f.editor
            .project()
            .speakers
            .links
            .get("m2/0/2")
            .map(String::as_str),
        Some("run1/1")
    );
    assert!(!f.editor.project().speakers.links.contains_key("m2/0/1"));
    assert_eq!(
        f.editor.project().subtitles(&f.sheet())[0].cues[1]
            .speaker
            .as_deref(),
        Some("run1/1")
    );

    f.ok(json!({"method": "history.undo", "params": {}}));
    assert!(f.editor.project().speakers.links.is_empty());
    assert_eq!(
        f.editor.project().subtitles(&f.sheet())[0].cues[1]
            .speaker
            .as_deref(),
        Some("run2/2")
    );

    f.ok(json!({"method": "history.redo", "params": {}}));
    assert_eq!(
        f.editor
            .project()
            .speakers
            .links
            .get("m2/0/2")
            .map(String::as_str),
        Some("run1/1")
    );
}

#[test]
fn voices_save_and_speakers_match_recognize_voices_across_projects() {
    use serde_json::json;
    let mut a = two_clip_fixture();
    a.ok(json!({
        "method": "speakers.set",
        "params": {"person": "run1/1", "name": "Alice", "color": "#4488ff"}
    }));
    let saved = a.ok(json!({
        "method": "voices.save",
        "params": {"person": "run1/1"}
    }));
    assert_eq!(saved.result["created"], true);
    assert_eq!(saved.result["voice"]["name"], "Alice");
    assert_eq!(saved.result["voice"]["color"], "#4488ff");

    let library = a.env.known_voices.lock().unwrap().clone();
    let mut b = two_clip_fixture();
    *b.env.known_voices.lock().unwrap() = library;

    let r = b.ok(json!({"method": "speakers.match", "params": {}}));
    assert_eq!(r.result["known"].as_array().unwrap().len(), 2);
    assert_eq!(r.result["matched"].as_array().unwrap().len(), 0);
    let people = b.ok(json!({"method": "speakers.list", "params": {}}));
    let alice = people.result["people"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "Alice")
        .unwrap();
    assert_eq!(alice["known_voice"], saved.result["voice"]["id"]);
    assert_eq!(alice["color"], "#4488ff");
    assert_eq!(alice["signed"], true);
    assert_eq!(alice["voices"].as_array().unwrap().len(), 2);
}

#[test]
fn speakers_reset_clears_links_and_names_and_undoes() {
    use serde_json::json;
    let mut f = two_clip_fixture();
    f.ok(json!({
        "method": "speakers.set",
        "params": {"person": "run1/1", "name": "Alice"}
    }));
    f.ok(json!({"method": "speakers.match", "params": {}}));
    assert!(!f.editor.project().speakers.links.is_empty());

    let reset = f.ok(json!({"method": "speakers.reset", "params": {}}));
    assert_eq!(reset.result["links"], 1);
    assert_eq!(reset.result["names"], 1);
    assert!(f.editor.project().speakers.links.is_empty());
    assert!(f.editor.project().speakers.names.is_empty());

    f.ok(json!({"method": "history.undo", "params": {}}));
    assert_eq!(
        f.editor
            .project()
            .speakers
            .names
            .get("run1/1")
            .map(String::as_str),
        Some("Alice")
    );
    assert_eq!(
        f.editor
            .project()
            .speakers
            .links
            .get("m2/0/2")
            .map(String::as_str),
        Some("run1/1")
    );
}

#[test]
fn subtitles_transcribe_auto_matches_known_and_cross_clip_speakers() {
    use serde_json::json;
    let mut f = two_clip_fixture();
    f.append("m1", 0, 250);
    f.append("m2", 0, 250);
    f.env
        .known_voices
        .lock()
        .unwrap()
        .enroll(
            None,
            Some("Alice"),
            Some("#4488ff".into()),
            vidcut_project::voices::VoiceSample {
                secs: 4.0,
                vector: vec![1.0, 0.0, 0.0, 0.0],
                source: None,
            },
            vidcut_project::voices::MODEL,
        )
        .unwrap();

    f.ok(json!({
        "method": "subtitles.transcribe",
        "params": {"hear": "transcript", "speakers": true}
    }));
    let cues = &f.editor.project().subtitles(&f.sheet())[0].cues;
    assert_eq!(cues.len(), 4);
    assert_eq!(cues[0].text, "hello");
    assert_eq!(cues[3].text, "world");
    assert_eq!(cues[0].speaker, cues[3].speaker);
    let alice_key = cues[0].speaker.as_deref().unwrap();
    assert_eq!(f.editor.project().speakers.name(alice_key), "Alice");
    assert_ne!(cues[1].speaker, cues[2].speaker);
}
