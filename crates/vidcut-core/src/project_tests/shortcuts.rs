use vidcut_settings::shortcuts::*;

#[test]
fn key_file_round_trips_rebound_keyframe_actions() {
    let base = vidcut_settings::key_sets::built_in()
        .into_iter()
        .find(|s| s.name == vidcut_settings::key_sets::OWN)
        .unwrap();
    let mut custom = Custom::new();
    custom.insert(Action::CopyKeyframes, vec!["Alt+C".parse().unwrap()]);
    custom.insert(
        Action::DeleteKeyframes,
        vec!["Shift+Delete".parse().unwrap()],
    );
    let exported = vidcut_settings::key_file::text(&custom, &base).unwrap();
    assert!(exported.contains("#vidcut copy_keyframes := Alt+C"));
    assert!(exported.contains("#vidcut delete_keyframes := Shift+Del"));
    let parsed = vidcut_settings::key_file::parse(&exported, |_| Ok(Custom::new())).unwrap();
    assert_eq!(parsed.keys, custom);
}

#[test]
fn built_in_key_sets_and_key_file_keep_new_edit_actions() {
    let sets = vidcut_settings::key_sets::built_in();
    assert_eq!(sets.len(), 5);
    let base = sets
        .into_iter()
        .find(|s| s.name == vidcut_settings::key_sets::OWN)
        .unwrap();
    let mut custom = Custom::new();
    custom.insert(Action::AutoSelectVideo1, vec!["Alt+F10".parse().unwrap()]);
    custom.insert(Action::LockAudio1, vec!["Alt+Shift+F10".parse().unwrap()]);
    custom.insert(Action::MarkClip, vec!["Shift+X".parse().unwrap()]);
    let exported = vidcut_settings::key_file::text(&custom, &base).unwrap();
    assert!(exported.contains("#vidcut auto_select_video_1 := Alt+F10"));
    assert!(exported.contains("#vidcut lock_audio_1 := Alt+Shift+F10"));
    assert!(exported.contains("#vidcut mark_clip := Shift+X"));
    let parsed = vidcut_settings::key_file::parse(&exported, |_| Ok(Custom::new())).unwrap();
    assert_eq!(parsed.keys, custom);
}
