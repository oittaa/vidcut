use super::diff::{moved_only, project_change, to_json, undo_step};
use super::state::over;

use vidcut_project::model::{Marker, NextIds};

#[test]
fn past_the_limit_all_but_90_percent_of_it_go() {
    assert_eq!(over((1 << 17) + 1), 13108);
}

#[test]
fn a_marker_that_only_moved_changes_only_its_time() {
    let id = NextIds::first().alloc_marker();
    let marker = |at| Marker {
        id,
        at,
        duration: 1,
        name: "a".into(),
        color: "blue".into(),
        note: String::new(),
        keywords: Vec::new(),
    };
    let change = moved_only(&mut marker(10), &mut marker(25), |k| &mut k.at, "at");
    assert_eq!(
        serde_json::to_value(change).unwrap(),
        serde_json::json!({"fields": {"at": {"set": {"was": 10, "is": 25}}}})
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

    let actual = project_change(&mut base, &mut edited).unwrap();
    let val = serde_json::to_value(&actual).unwrap();
    assert_eq!(
        val["fields"]["stills"]["items"]["changed"]["s1"]["fields"]["label"],
        serde_json::json!({"set": {"was": "look", "is": "warm"}})
    );
    assert!(val["fields"].get("shared_nodes").is_none());
    assert!(val["fields"].get("color_groups").is_none());

    let mut round_trip = edited.clone();
    undo_step(&mut round_trip, &actual, false).unwrap();
    assert_eq!(to_json(&round_trip), to_json(&base));
    undo_step(&mut round_trip, &actual, true).unwrap();
    assert_eq!(to_json(&round_trip), to_json(&edited));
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
    let mut remove_files = Vec::new();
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
        remove_files: &mut remove_files,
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
    use super::diff::changed;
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

    let diff = changed(&mut before, &mut after).unwrap();
    let val = serde_json::to_value(&diff).unwrap();
    assert_eq!(
        val["fields"]["timelines"]["items"]["changed"]["t1"]["fields"]["grade"]["fields"]["output"]
            ["fields"]["made"],
        serde_json::json!({"set": {"was": 1, "is": 2}})
    );

    let mut round_trip = after.clone();
    undo_step(&mut round_trip, &diff, false).unwrap();
    assert_eq!(to_json(&round_trip), to_json(&before));
    undo_step(&mut round_trip, &diff, true).unwrap();
    assert_eq!(to_json(&round_trip), to_json(&after));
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
    let mut remove_files = Vec::new();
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
        remove_files: &mut remove_files,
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
