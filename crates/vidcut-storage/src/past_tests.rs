use std::path::Path;

use crate::store::{Store, load_editor, transact_editor};
use crate::test_support::FakeEnv;
use vidcut_commands::{Envelope, HistoryUndo, MediaCommand, ProjectCommand, Request};
use vidcut_edit::past::Past;
use vidcut_project::model::{Project, Settings};

fn store(dir: &Path) -> Store {
    let path = dir.join("p.vidcut");
    let project = Project::new(Settings {
        auto_format: false,
        ..Settings::default()
    });
    Store::create(&path, &project).unwrap()
}

fn run(store: &Store, req: Request) {
    let e = Envelope::new(req);
    transact_editor(store, |ed| {
        ed.apply(e, &FakeEnv::default().settings(), None, 0, |_| Ok(()))
    })
    .unwrap();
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

#[test]
fn walking_back_through_the_history_applies_one_step_a_row() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    bins(&s, &["a", "b", "c", "d", "e"]);
    let editor = load_editor(&s).unwrap();
    let mut past = Past::default();
    for step in (0..5).rev() {
        past.project_at(&editor, step).unwrap();
    }
    assert_eq!(past.applied(), 5);
}

#[test]
fn a_new_revision_forgets_the_states_it_kept() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    bins(&s, &["a", "b", "c"]);
    let mut past = Past::default();
    past.project_at(&load_editor(&s).unwrap(), 2).unwrap();
    undo(&s, 2);
    bins(&s, &["x", "y"]);
    let then = past.project_at(&load_editor(&s).unwrap(), 2).unwrap();
    assert_eq!(then.bins, ["a", "x"]);
}

#[test]
fn a_versions_step_shows_the_project_as_it_was_then() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    bins(&s, &["a", "b", "c"]);
    undo(&s, 2);
    bins(&s, &["d"]);
    let then = Past::default()
        .version_at(&load_editor(&s).unwrap(), 2, 0)
        .unwrap();
    assert_eq!(then.bins, ["a", "b"]);
}

#[test]
fn a_redo_step_is_made_from_the_nearest_state() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(dir.path());
    bins(&s, &["a", "b", "c", "d"]);
    undo(&s, 4);
    let editor = load_editor(&s).unwrap();
    let mut past = Past::default();
    for step in 1..=4 {
        past.project_at(&editor, step).unwrap();
    }
    assert_eq!(
        (
            past.applied(),
            past.project_at(&editor, 3).unwrap().bins.clone()
        ),
        (4, vec!["a".to_string(), "b".into(), "c".into()])
    );
}
