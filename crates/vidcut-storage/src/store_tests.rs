use crate::store::{Store, load_editor, save_editor, transact_editor};
use crate::test_support::{self, Fixture};
use vidcut_commands::{
    Answer, AnyTrackRef, ColorAnswer, ColorCommand, EditCommand, Envelope, ExportAnswer,
    ExportCommand, GalleryGrabAnswer, HistoryGetAnswer, HistoryUndo, OneOrMany, ProjectAnswer,
    ProjectCommand, RenderAddAnswer, Request, SoundCommand, SourceParams, TimelineCommand,
    TimelineSet, TrackSet,
};
use vidcut_interop::otio::{self, Locations};
use vidcut_project::export::ExportParams;
use vidcut_project::grade::GradeLevel;
use vidcut_project::model::{
    Album, AlbumKind, BusId, MediaId, OfflineRef, RenderStatus, TrackFormat,
};
use vidcut_project::time::{RangeSpec, TimeSpec};

fn with_sound() -> Fixture {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append(0, 0, 50);
    f
}

fn outputs_of(p: &vidcut_project::Project) -> Vec<BusId> {
    test_support::track(p, &p.open_sheet(), "A1")
        .unwrap()
        .outputs
        .clone()
}

fn apply_fixture(f: &mut Fixture, req: Request) -> Answer {
    f.editor
        .apply(Envelope::new(req), &f.env.settings(), None, 0, |_| Ok(()))
        .unwrap()
        .result
}

fn append_req(media: MediaId, start: i64, end: i64) -> Request {
    Request::Edit(EditCommand::EditAppend {
        source: SourceParams {
            media: Some(media),
            range: Some(RangeSpec::parse(&format!("{start}f..{end}f")).unwrap()),
            ..SourceParams::default()
        },
        keep_marks: false,
        across: false,
    })
}

#[test]
fn a_saved_project_keeps_its_buses_and_outputs() {
    let mut f = with_sound();
    apply_fixture(
        &mut f,
        Request::Sound(SoundCommand::BusAdd {
            format: Some(TrackFormat::Mono),
            name: Some("Dialog".into()),
            color: None,
        }),
    );
    let a1 = test_support::track(f.editor.project(), &f.sheet(), "A1")
        .unwrap()
        .id;
    let b2 = f.editor.project().buses()[1].id;
    apply_fixture(
        &mut f,
        Request::Timeline(TimelineCommand::TrackSet(TrackSet {
            outputs: Some(vec![b2]),
            ..TrackSet::new(AnyTrackRef::Id(a1.into()))
        })),
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.vidcut");
    Store::create(&path, f.editor.project()).unwrap();
    let back = Store::open(&path).unwrap().load().unwrap();
    let p = &back.project;
    assert_eq!(
        (p.buses()[1].name.as_str(), outputs_of(p)),
        ("Dialog", vec![p.buses()[1].id])
    );
}

#[test]
fn store_reload_after_render_ended_keeps_rendered_without_external_step() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.vidcut");
    let mut f = Fixture::new(&[(10.0, false)]);
    let c1 = f.append(0, 0, 25);
    let job = match apply_fixture(
        &mut f,
        Request::Export(ExportCommand::RenderAdd(ExportParams {
            per_clip: true,
            ..ExportParams::new("/out".into())
        })),
    ) {
        Answer::Export(ExportAnswer::RenderAdd(RenderAddAnswer::Added { id })) => id,
        other => panic!("expected added render job, got {other:?}"),
    };
    let store = Store::create(&path, f.editor.project()).unwrap();
    let before = load_editor(&store).unwrap().history_counts().0;
    let ended = Envelope::new(Request::Export(ExportCommand::RenderEnded {
        job,
        status: RenderStatus::Completed { seconds: 0.5 },
        rendered_clips: vec![c1],
    }));
    transact_editor(&store, |ed| {
        ed.apply(ended, &f.env.settings(), None, 0, |_| Ok(()))
    })
    .unwrap();
    let loaded = load_editor(&store).unwrap();
    assert_eq!(loaded.history_counts().0, before);
    assert!(
        loaded
            .project()
            .clip(&loaded.project().open_sheet(), c1)
            .unwrap()
            .rendered
    );
}

#[test]
fn offline_ref_round_trips_through_otio_and_sqlite_store() {
    let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
    let _ = f.append(0, 0, 60);
    let (m1, m2) = (
        f.editor.project().media.iter().next().unwrap().id,
        f.editor.project().media.iter().nth(1).unwrap().id,
    );
    let set = TimelineSet {
        offline_ref: Some(Some(m2)),
        offline_offset: Some(-12),
        offline_offset_locked: Some(true),
        ..Default::default()
    };
    let link = Envelope::new(Request::Timeline(TimelineCommand::TimelineSet(set)));
    f.editor
        .apply(link, &f.env.settings(), None, 0, |_| Ok(()))
        .unwrap();

    let used = otio::used_media(f.editor.project(), &f.sheet(), None);
    assert_eq!(used, vec![m1, m2]);

    let exported = otio::export(
        f.editor.project(),
        &f.sheet(),
        "Timeline 1",
        None,
        Locations::Absolute,
    )
    .unwrap();
    let imported = otio::import(&exported, None).unwrap();
    let project = imported.project.unwrap();
    let or = project.offline_ref().unwrap();
    assert_eq!((or.offset, or.offset_locked), (-12, true));

    let dir = std::env::temp_dir().join(format!("vidcut-offline-ref-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("proj.vidcut");
    let store = Store::create(&path, f.editor.project()).unwrap();
    let loaded = store.load().unwrap();
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        loaded.project.offline_ref(),
        Some(&OfflineRef {
            media: m2,
            offset: -12,
            offset_locked: true,
        })
    );
}

#[test]
fn disk_backed_history_undoes_powergrade_move_without_clobbering_other_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.vidcut");
    let f = Fixture::new(&[(4.0, false)]);
    let m1 = f.editor.project().media.iter().next().unwrap().id;
    let store = Store::create(&path, f.editor.project()).unwrap();
    let run = |ed: &mut vidcut_edit::Editor, req: Request| {
        f.env
            .apply_with_env(ed, Envelope::new(req), None)
            .unwrap()
            .result
    };
    let mut ed = load_editor(&store).unwrap();
    run(&mut ed, append_req(m1, 0, 50));
    let still = match run(
        &mut ed,
        Request::Color(ColorCommand::GalleryGrab {
            at: Some(TimeSpec::parse("5f").unwrap()),
            album: None,
            grade: GradeLevel::default(),
            memory: None,
        }),
    ) {
        Answer::Color(ColorAnswer::GalleryGrab(GalleryGrabAnswer::Still { still })) => still,
        other => panic!("expected grabbed still, got {other:?}"),
    };
    let pg_album = f.env.load_powergrades().unwrap().albums[0].id;
    run(
        &mut ed,
        Request::Color(ColorCommand::GalleryMove {
            stills: OneOrMany::One(still),
            album: pg_album,
        }),
    );
    save_editor(&store, &mut ed).unwrap();

    let mut other = f.env.load_powergrades().unwrap();
    let other_album = other.alloc_album_id();
    other.albums.push(Album {
        id: other_album,
        name: "Other Project".into(),
    });
    f.env.save_powergrades(&other).unwrap();

    let mut ed = load_editor(&Store::open(&path).unwrap()).unwrap();
    run(
        &mut ed,
        Request::Project(ProjectCommand::HistoryUndo(HistoryUndo { steps: 1 })),
    );
    let pg = f.env.load_powergrades().unwrap();
    assert!(pg.stills.is_empty());
    assert!(pg.album(other_album).is_some());
    let stills = match run(&mut ed, Request::Color(ColorCommand::GalleryGet {})) {
        Answer::Color(ColorAnswer::GalleryGet(list)) => list,
        other => panic!("expected gallery list, got {other:?}"),
    };
    assert_eq!(stills[0].id, still);
}

#[test]
fn disk_backed_history_restores_powergrade_branch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.vidcut");
    let f = Fixture::new(&[(4.0, false)]);
    let m1 = f.editor.project().media.iter().next().unwrap().id;
    let store = Store::create(&path, f.editor.project()).unwrap();
    let run = |ed: &mut vidcut_edit::Editor, req: Request| {
        f.env
            .apply_with_env(ed, Envelope::new(req), None)
            .unwrap()
            .result
    };
    let mut ed = load_editor(&store).unwrap();
    run(&mut ed, append_req(m1, 0, 50));
    let still = match run(
        &mut ed,
        Request::Color(ColorCommand::GalleryGrab {
            at: Some(TimeSpec::parse("5f").unwrap()),
            album: None,
            grade: GradeLevel::default(),
            memory: None,
        }),
    ) {
        Answer::Color(ColorAnswer::GalleryGrab(GalleryGrabAnswer::Still { still })) => still,
        other => panic!("expected grabbed still, got {other:?}"),
    };
    let pg_album = f.env.load_powergrades().unwrap().albums[0].id;
    run(
        &mut ed,
        Request::Color(ColorCommand::GalleryMove {
            stills: OneOrMany::One(still),
            album: pg_album,
        }),
    );
    run(
        &mut ed,
        Request::Project(ProjectCommand::HistoryUndo(HistoryUndo { steps: 1 })),
    );
    run(
        &mut ed,
        Request::Color(ColorCommand::GalleryAlbumAdd {
            name: Some("Extra".into()),
            kind: AlbumKind::default(),
        }),
    );
    save_editor(&store, &mut ed).unwrap();

    let mut ed = load_editor(&Store::open(&path).unwrap()).unwrap();
    let h = match run(
        &mut ed,
        Request::Project(ProjectCommand::HistoryGet {
            from: None,
            limit: None,
            since: None,
            branch: None,
        }),
    ) {
        Answer::Project(ProjectAnswer::HistoryGet(HistoryGetAnswer::Full(a))) => a,
        other => panic!("expected full history listing, got {other:?}"),
    };
    let branch = h.branches[0].steps[0].id.unwrap();
    run(
        &mut ed,
        Request::Project(ProjectCommand::HistoryRestore { branch }),
    );
    let stills = match run(&mut ed, Request::Color(ColorCommand::GalleryGet {})) {
        Answer::Color(ColorAnswer::GalleryGet(list)) => list,
        other => panic!("expected gallery list, got {other:?}"),
    };
    assert_eq!(stills[0].id.to_string(), "pg1");
    assert_eq!(f.env.load_powergrades().unwrap().stills.len(), 1);
}
