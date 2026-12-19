use std::path::Path;

use crate::store::{Store, transact_editor};
use crate::test_support::{FakeEnv, Fixture};
use vidcut_commands::{
    Answer, ClipRef, EditCommand, Envelope, HistoryGetAnswer, HistoryListingAnswer, HistoryUndo,
    MediaCommand, OneOrMany, ProjectAnswer, ProjectCommand, Request, TimelineCommand,
};
use vidcut_project::model::{Project, Settings};
use vidcut_project::time::TimeSpec;

fn store(dir: &Path) -> Store {
    let path = dir.join("p.vidcut");
    let project = Project::new(Settings {
        auto_format: false,
        ..Settings::default()
    });
    Store::create(&path, &project).unwrap()
}

fn run(store: &Store, req: Request) -> Answer {
    let e = Envelope::new(req);
    let r = transact_editor(store, |ed| {
        ed.apply(e, &FakeEnv::default().settings(), None, 0, |_| Ok(()))
    })
    .unwrap_or_else(|e| panic!("{e}"));
    r.result
}

fn apply_fixture(f: &mut Fixture, req: Request) -> Answer {
    f.editor
        .apply(Envelope::new(req), &f.env.settings(), None, 0, |_| Ok(()))
        .unwrap()
        .result
}

fn bins(store: &Store, names: &[&str]) {
    for n in names {
        run(
            store,
            Request::Media(MediaCommand::BinsAdd {
                path: (*n).to_string(),
            }),
        );
    }
}

fn undo(store: &Store, steps: u32) {
    run(
        store,
        Request::Project(ProjectCommand::HistoryUndo(HistoryUndo { steps })),
    );
}

fn restore(store: &Store, branch: u64) {
    run(
        store,
        Request::Project(ProjectCommand::HistoryRestore { branch }),
    );
}

fn history(store: &Store) -> Box<HistoryListingAnswer> {
    match run(
        store,
        Request::Project(ProjectCommand::HistoryGet {
            from: None,
            limit: None,
            since: None,
            branch: None,
        }),
    ) {
        Answer::Project(ProjectAnswer::HistoryGet(HistoryGetAnswer::Full(a))) => a,
        other => panic!("expected full history listing, got {other:?}"),
    }
}

fn history_since(store: &Store, since: usize, branch: Option<u64>) -> Box<HistoryListingAnswer> {
    match run(
        store,
        Request::Project(ProjectCommand::HistoryGet {
            from: None,
            limit: None,
            since: Some(since),
            branch,
        }),
    ) {
        Answer::Project(ProjectAnswer::HistoryGet(HistoryGetAnswer::Full(a))) => a,
        other => panic!("expected full history listing, got {other:?}"),
    }
}

fn fixture_history_since(f: &mut Fixture, since: usize) -> Box<HistoryListingAnswer> {
    match apply_fixture(
        f,
        Request::Project(ProjectCommand::HistoryGet {
            from: None,
            limit: None,
            since: Some(since),
            branch: None,
        }),
    ) {
        Answer::Project(ProjectAnswer::HistoryGet(HistoryGetAnswer::Full(a))) => a,
        other => panic!("expected full history listing, got {other:?}"),
    }
}

fn labels(steps: &[vidcut_commands::steps::Step]) -> Vec<String> {
    steps.iter().map(|s| s.label.clone()).collect()
}

#[test]
fn a_change_after_an_undo_keeps_the_undone_steps_as_a_branch() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    bins(&s, &["a", "b", "c"]);
    undo(&s, 2);
    bins(&s, &["d"]);
    let b = &history(&s).branches[0];
    assert_eq!(
        (b.after, labels(&b.steps)),
        (1, vec!["New bin b".to_string(), "New bin c".into()])
    );
}

#[test]
fn restoring_a_branch_brings_its_steps_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    bins(&s, &["a", "b", "c"]);
    undo(&s, 2);
    bins(&s, &["d"]);
    let id = history(&s).branches[0].id.unwrap();
    restore(&s, id);
    assert_eq!(s.load().unwrap().project.bins, ["a", "b", "c"]);
}

#[test]
fn restoring_a_branch_keeps_what_it_replaces_as_a_branch() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    bins(&s, &["a", "b", "c"]);
    undo(&s, 2);
    bins(&s, &["d"]);
    let id = history(&s).branches[0].id.unwrap();
    restore(&s, id);
    let h = history(&s);
    assert_eq!(
        (labels(&h.branches[0].steps), h.branches.len()),
        (vec!["New bin d".to_string()], 1)
    );
}

#[test]
fn a_named_step_keeps_its_name_in_a_later_run() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    bins(&s, &["a", "b"]);
    run(
        &s,
        Request::Project(ProjectCommand::HistoryMark {
            step: Some(1),
            name: "Before b".into(),
        }),
    );
    let again = Store::open(s.path()).unwrap();
    let m = &history(&again).marks[0];
    assert_eq!((m.step, m.id, m.name.as_str()), (Some(1), 1, "Before b"));
}

#[test]
fn a_name_is_not_a_project_change() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    bins(&s, &["a"]);
    let rev = s.load().unwrap().project.rev;
    run(
        &s,
        Request::Project(ProjectCommand::HistoryMark {
            step: None,
            name: "First".into(),
        }),
    );
    assert_eq!(s.load().unwrap().project.rev, rev);
}

#[test]
fn since_a_step_says_what_changed() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let c1 = f.append(0, 0, 50);
    f.append(0, 100, 150);
    apply_fixture(
        &mut f,
        Request::Edit(EditCommand::EditDelete {
            clips: OneOrMany::One(ClipRef::Id(c1)),
            lift: false,
            alone: false,
            across: false,
        }),
    );
    let r = fixture_history_since(&mut f, 3);
    assert_eq!(r.since.as_ref().unwrap().text, "2 clips deleted, 2 moved");
}

#[test]
fn restoring_a_version_inside_another_brings_both_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    bins(&s, &["a", "b", "c"]);
    undo(&s, 1);
    bins(&s, &["d"]);
    undo(&s, 2);
    bins(&s, &["e"]);
    restore(&s, 3);
    assert_eq!(s.load().unwrap().project.bins, ["a", "b", "c"]);
}

#[test]
fn since_a_step_counts_the_bins_added() {
    let mut f = Fixture::new(&[]);
    apply_fixture(
        &mut f,
        Request::Media(MediaCommand::BinsAdd { path: "a".into() }),
    );
    apply_fixture(
        &mut f,
        Request::Media(MediaCommand::BinsAdd { path: "b".into() }),
    );
    let r = fixture_history_since(&mut f, 1);
    assert_eq!(r.since.as_ref().unwrap().text, "1 bin added");
}

#[test]
fn since_a_step_says_the_in_and_out_marks_changed() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append(0, 0, 50);
    apply_fixture(
        &mut f,
        Request::Timeline(TimelineCommand::MarksSet {
            part: None,
            mark_in: Some(TimeSpec::parse("10f").unwrap()),
            out: Some(TimeSpec::parse("20f").unwrap()),
            duration: None,
        }),
    );
    let r = fixture_history_since(&mut f, 2);
    assert_eq!(r.since.as_ref().unwrap().text, "In and Out marks changed");
}

#[test]
fn since_a_step_counts_a_renamed_media_file_as_changed() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let m1 = f.editor.project().media.iter().next().unwrap().id;
    apply_fixture(
        &mut f,
        Request::Media(MediaCommand::MediaRename {
            media: m1,
            name: "Take 2".into(),
        }),
    );
    let r = fixture_history_since(&mut f, 1);
    assert_eq!(r.since.as_ref().unwrap().text, "1 media file changed");
}

#[test]
fn since_a_step_to_redo_says_what_redoing_brings() {
    let mut f = Fixture::new(&[]);
    apply_fixture(
        &mut f,
        Request::Media(MediaCommand::BinsAdd { path: "a".into() }),
    );
    apply_fixture(
        &mut f,
        Request::Project(ProjectCommand::HistoryUndo(HistoryUndo { steps: 1 })),
    );
    let r = fixture_history_since(&mut f, 1);
    let s = r.since.as_ref().unwrap();
    assert_eq!((s.text.as_str(), s.redo), ("1 bin added", true));
}

#[test]
fn restoring_a_version_inside_another_keeps_what_it_replaces() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    bins(&s, &["a", "b", "c"]);
    undo(&s, 1);
    bins(&s, &["d"]);
    undo(&s, 2);
    bins(&s, &["e"]);
    restore(&s, 3);
    let mut kept: Vec<Vec<String>> = history(&s)
        .branches
        .iter()
        .map(|b| labels(&b.steps))
        .collect();
    kept.sort();
    assert_eq!(
        kept,
        [vec!["New bin d".to_string()], vec!["New bin e".to_string()]]
    );
}

#[test]
fn since_a_step_of_a_version_says_what_going_there_brings() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    bins(&s, &["a", "b"]);
    undo(&s, 1);
    bins(&s, &["c"]);
    let r = history_since(&s, 1, Some(2));
    assert_eq!(r.since.as_ref().unwrap().text, "1 bin added, 1 deleted");
}
