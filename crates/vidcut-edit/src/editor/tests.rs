use super::{ProjectChange, over, same_content};

use vidcut_commands::history::MarkerEdit;
use vidcut_project::model::Marker;

#[test]
fn past_the_limit_all_but_90_percent_of_it_go() {
    assert_eq!(over((1 << 17) + 1), 13108);
}

#[test]
fn a_marker_that_only_moved_changes_only_its_time() {
    use vidcut_project::model::{Project, Settings};

    let mut base = Project::new(Settings::default());
    let tl = base.new_timeline("T1".into(), String::new());
    base.add_timeline(tl);
    let id = base.alloc_marker_id();
    let sheet = base.open_sheet();
    base.markers_mut(&sheet).push(Marker {
        id,
        at: 10,
        duration: 1,
        name: "a".into(),
        color: "blue".into(),
        note: String::new(),
        keywords: Vec::new(),
    });
    let mut edited = base.clone();
    edited.markers_mut(&sheet)[0].at = 25;
    let diff = vidcut_commands::project_diff::compare(&base, &edited);
    let change = ProjectChange::from_diff(&base, &edited, &diff).unwrap();
    let tl_change = &change.timelines.as_ref().unwrap().modified[0].1;
    let markers = tl_change.markers.as_ref().unwrap();
    assert_eq!(markers.modified.len(), 1);
    assert_eq!(
        markers.modified[0].1,
        MarkerEdit::At(vidcut_commands::history::Swap {
            before: 10,
            after: 25,
        })
    );
}

#[test]
fn project_change_diffs_marker_and_still_and_round_trips() {
    use vidcut_project::model::{
        ColorGroup, Copied, Grab, GradeNode, Project, Settings, SharedNode, Still,
    };

    let mut base = Project::new(Settings::default());
    let tl = base.new_timeline("T1".into(), String::new());
    let tl_id = tl.id;
    base.add_timeline(tl);
    let fps = base.fps();
    let clip_id = base.alloc_clip_id();
    let cg_id = base.alloc_color_group_id();
    let still_id = base.alloc_still_id();
    let album_id = base.albums[0].id;
    base.stills.push(Still {
        id: still_id,
        album: album_id,
        clip: Some(clip_id),
        timeline: Some(tl_id),
        track: 1,
        shot: 1,
        grab: Copied::new(Grab::default(), fps),
        label: "look".into(),
        picture: "s1.exr".into(),
        imported: false,
    });
    base.shared_nodes.push(SharedNode {
        number: 1,
        node: Copied::new(
            GradeNode::corrector(None, [0.0, 0.0], [1920.0, 1080.0]).shared_part(),
            fps,
        ),
    });
    base.color_groups.push(ColorGroup {
        id: cg_id,
        name: "G1".into(),
        pre: None,
        post: None,
        versions: None,
    });

    let mut edited = base.clone();
    let marker_id = edited.alloc_marker_id();
    edited.markers_mut(&edited.open_sheet()).push(Marker {
        id: marker_id,
        at: 12,
        duration: 1,
        name: "m".into(),
        color: "blue".into(),
        note: String::new(),
        keywords: Vec::new(),
    });
    edited.stills[0].label = "warm".into();

    let diff = vidcut_commands::project_diff::compare(&base, &edited);
    let actual = ProjectChange::from_diff(&base, &edited, &diff).unwrap();
    let still_swap = &actual.stills.as_ref().unwrap().modified[0].1;
    assert_eq!(still_swap.before.label, "look");
    assert_eq!(still_swap.after.label, "warm");
    assert!(actual.shared_nodes.is_none());
    assert!(actual.color_groups.is_none());

    let mut round_trip = edited.clone();
    actual.apply(&mut round_trip, false).unwrap();
    assert!(same_content(&round_trip, &base));
    actual.apply(&mut round_trip, true).unwrap();
    assert!(same_content(&round_trip, &edited));
}

#[test]
fn project_set_applies_plain_options() {
    use super::calc::{CalcCtx, KnownValues};
    use super::media::project_set;
    use crate::EditSettings;
    use vidcut_commands::ProjectSet;
    use vidcut_project::model::{LoudnessScale, Project, Scaling, Settings};

    let mut p = Project::new(Settings::default());
    let set = ProjectSet {
        ripple_on: Some(true),
        position_lock: Some(true),
        scaling: Some(Scaling::Fill),
        loudness_scale: Some(LoudnessScale::Ebu18),
        ..Default::default()
    };
    let settings = EditSettings::default();
    let known = KnownValues::default();
    let mut used = Vec::new();
    let mut file_writes = Vec::new();
    let mut render_stills = Vec::new();
    let mut import_stills = Vec::new();
    let mut copy_stills = Vec::new();
    let mut export_stills = Vec::new();
    let mut write_sidecars = Vec::new();
    let mut remove_transcripts = Vec::new();
    let mut mask_puts = Vec::new();
    let mut remove_proxies = Vec::new();
    let mut save_voices = Vec::new();
    let calc = CalcCtx {
        settings: &settings,
        known: &known,
        used: &mut used,
        file_writes: &mut file_writes,
        render_stills: &mut render_stills,
        import_stills: &mut import_stills,
        copy_stills: &mut copy_stills,
        export_stills: &mut export_stills,
        write_sidecars: &mut write_sidecars,
        remove_transcripts: &mut remove_transcripts,
        mask_puts: &mut mask_puts,
        remove_proxies: &mut remove_proxies,
        save_voices: &mut save_voices,
        now_ms: 0,
        step: 0,
    };
    assert!(project_set(&mut p, &set, &calc).is_ok());
    assert!(p.settings.ripple_on);
    assert!(p.settings.position_lock);
    assert_eq!(p.settings.scaling, Scaling::Fill);
    assert_eq!(p.settings.loudness_scale, LoudnessScale::Ebu18);
}

#[test]
fn grade_link_made_only_edit_produces_change_and_round_trips() {
    use vidcut_project::model::{Grade, GradeLink, Project, Settings};

    let mut before = Project::new(Settings::default());
    let mut tl = before.new_timeline("T1".into(), String::new());
    let mut g = Grade::usual([1920.0, 1080.0]);
    g.output = Some(GradeLink {
        made: 1,
        ..GradeLink::picture(1)
    });
    tl.grade = Some(g);
    before.add_timeline(tl);

    let mut after = before.clone();
    after.timeline_mut().unwrap().grade.as_mut().unwrap().output = Some(GradeLink {
        made: 2,
        ..GradeLink::picture(1)
    });

    let p_diff = vidcut_commands::project_diff::compare(&before, &after);
    let diff = ProjectChange::from_diff(&before, &after, &p_diff).unwrap();
    let tl_change = &diff.timelines.as_ref().unwrap().modified[0].1;
    let grade = tl_change.grade.as_ref().unwrap();
    assert_eq!(grade.before.as_ref().unwrap().output.unwrap().made, 1);
    assert_eq!(grade.after.as_ref().unwrap().output.unwrap().made, 2);

    let mut round_trip = after.clone();
    diff.apply(&mut round_trip, false).unwrap();
    assert!(same_content(&round_trip, &before));
    diff.apply(&mut round_trip, true).unwrap();
    assert!(same_content(&round_trip, &after));
}

#[test]
fn project_set_changes_fps_of_a_timeline_that_uses_the_project_settings() {
    use super::calc::{CalcCtx, KnownValues};
    use super::media::project_set;
    use crate::EditSettings;
    use vidcut_commands::ProjectSet;
    use vidcut_project::model::{Project, Settings};
    use vidcut_project::time::Rational;

    let mut p = Project::new(Settings::default());
    let tl = p.new_timeline("T1".into(), String::new());
    p.add_timeline(tl);
    let settings = EditSettings::default();
    let known = KnownValues::default();
    let mut used = Vec::new();
    let mut file_writes = Vec::new();
    let mut render_stills = Vec::new();
    let mut import_stills = Vec::new();
    let mut copy_stills = Vec::new();
    let mut export_stills = Vec::new();
    let mut write_sidecars = Vec::new();
    let mut remove_transcripts = Vec::new();
    let mut mask_puts = Vec::new();
    let mut remove_proxies = Vec::new();
    let mut save_voices = Vec::new();
    let calc = CalcCtx {
        settings: &settings,
        known: &known,
        used: &mut used,
        file_writes: &mut file_writes,
        render_stills: &mut render_stills,
        import_stills: &mut import_stills,
        copy_stills: &mut copy_stills,
        export_stills: &mut export_stills,
        write_sidecars: &mut write_sidecars,
        remove_transcripts: &mut remove_transcripts,
        mask_puts: &mut mask_puts,
        remove_proxies: &mut remove_proxies,
        save_voices: &mut save_voices,
        now_ms: 0,
        step: 0,
    };
    assert!(
        project_set(
            &mut p,
            &ProjectSet {
                fps: Some(Rational::new(24, 1).unwrap()),
                ..Default::default()
            },
            &calc,
        )
        .is_ok()
    );
    assert_eq!(
        p.timelines.iter().next().unwrap().sheet.fps,
        Rational::new(24, 1).unwrap()
    );
}
