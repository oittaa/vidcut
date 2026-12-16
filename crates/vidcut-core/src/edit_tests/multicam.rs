use crate::editor::Editor;
use crate::otio::{Locations, export, import};
use crate::test_support::{FakeEnv, media_info};
use serde_json::Value;
use serde_json::json;
use std::path::PathBuf;
use vidcut_commands::Envelope;
use vidcut_edit::multicam::*;
use vidcut_project::analysis::Listen;
use vidcut_project::analysis::SoundMatch;
use vidcut_project::model::AngleSync;
use vidcut_project::model::MediaId;
use vidcut_project::model::MulticamAudio;
use vidcut_project::model::Project;
use vidcut_project::model::TimelineId;
use vidcut_project::model::TrackFormat;
use vidcut_project::model::TrackKind;
use vidcut_project::model::{AudioInfo, MediaTags, Settings, StartTimecode, StreamTracks};
use vidcut_project::time::Rational;

fn ok(ed: &mut Editor, env: &FakeEnv, method: &str, params: Value) -> Value {
    let req = Envelope::from_json(json!({ "method": method, "params": params })).unwrap();
    ed.apply(req, env, None).unwrap().result
}

fn add_file(ed: &mut Editor, env: &FakeEnv, path: &str) -> MediaId {
    ok(ed, env, "media.add", json!({ "paths": [path] }))["media"][0]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

fn audio_stream(index: usize, channels: u16, tracks: StreamTracks) -> AudioInfo {
    AudioInfo {
        index: index as u32,
        codec: "pcm_s16le".into(),
        sample_rate: 48_000,
        channels,
        tracks,
        first_pts: 0.0,
        duration: 5.0,
    }
}

fn clip_info(streams: &[(u16, StreamTracks)]) -> vidcut_project::model::MediaInfo {
    let mut info = media_info(5.0, Rational::new(24, 1).unwrap(), false);
    info.audio = streams
        .iter()
        .enumerate()
        .map(|(i, &(ch, tr))| audio_stream(i, ch, tr))
        .collect();
    info
}

#[test]
fn multicam_subtracks_use_adaptive_k_and_empty_adaptive_2() {
    let mut env = FakeEnv::default();
    let specs: [(&str, &[(u16, StreamTracks)]); 7] = [
        ("a_m1.mov", &[(1, StreamTracks::One)]),
        ("b_st.mov", &[(2, StreamTracks::One)]),
        (
            "c_m2.mov",
            &[(1, StreamTracks::One), (1, StreamTracks::One)],
        ),
        (
            "d_st2.mov",
            &[(2, StreamTracks::One), (2, StreamTracks::One)],
        ),
        ("e_s51.mov", &[(6, StreamTracks::FiveOne)]),
        (
            "f_st4.mov",
            &[
                (2, StreamTracks::One),
                (2, StreamTracks::One),
                (2, StreamTracks::One),
                (2, StreamTracks::One),
            ],
        ),
        ("g_nosound.mov", &[]),
    ];
    for (name, streams) in specs {
        env.files.insert(PathBuf::from(name), clip_info(streams));
    }
    let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
    let mut ids = Vec::new();
    for (name, _) in specs {
        ids.push(add_file(&mut ed, &env, name));
    }
    let made = ok(
        &mut ed,
        &env,
        "multicam.clip",
        json!({ "media": ids, "sync": "timecode" }),
    );
    let cid: TimelineId = made["compound"].as_str().unwrap().parse().unwrap();
    let k = ed.project().compound(cid).unwrap();
    let audio: Vec<(TrackFormat, usize)> = k
        .sheet
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .map(|t| (t.format, t.clips.len()))
        .collect();
    assert_eq!(
        audio,
        vec![
            (TrackFormat::Adaptive(1), 1),
            (TrackFormat::Adaptive(2), 1),
            (TrackFormat::Adaptive(2), 1),
            (TrackFormat::Adaptive(4), 1),
            (TrackFormat::Adaptive(6), 1),
            (TrackFormat::Adaptive(8), 1),
            (TrackFormat::Adaptive(2), 0),
        ]
    );
}

#[test]
fn multicam_source_audio_keeps_homogeneous_and_collapses_mixed_to_mono() {
    let mut env = FakeEnv::default();
    env.files.insert(
        PathBuf::from("st1.mov"),
        clip_info(&[(2, StreamTracks::One)]),
    );
    env.files.insert(
        PathBuf::from("st2.mov"),
        clip_info(&[(2, StreamTracks::One)]),
    );
    env.files.insert(
        PathBuf::from("mono.mov"),
        clip_info(&[(1, StreamTracks::One)]),
    );
    env.files
        .insert(PathBuf::from("nosound.mov"), clip_info(&[]));
    env.files.insert(
        PathBuf::from("s51.mov"),
        clip_info(&[(6, StreamTracks::FiveOne)]),
    );
    let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
    let (st1, st2, mono, nosound, s51) = (
        add_file(&mut ed, &env, "st1.mov"),
        add_file(&mut ed, &env, "st2.mov"),
        add_file(&mut ed, &env, "mono.mov"),
        add_file(&mut ed, &env, "nosound.mov"),
        add_file(&mut ed, &env, "s51.mov"),
    );
    let layout_of = |ed: &mut Editor, media: Value| {
        let cid = ok(ed, &env, "multicam.clip", json!({ "media": media }))["compound"]
            .as_str()
            .unwrap()
            .parse::<TimelineId>()
            .unwrap();
        let k = ed.project().compound(cid).unwrap();
        audio_layout(ed.project(), k)
    };
    assert_eq!(
        layout_of(&mut ed, json!([st1, st2])),
        vec![MulticamTrack {
            format: TrackFormat::Stereo,
            angle: None,
            channels: vec![0, 1],
        }]
    );
    assert_eq!(
        layout_of(&mut ed, json!([st1, nosound])),
        vec![MulticamTrack {
            format: TrackFormat::Stereo,
            angle: None,
            channels: vec![0, 1],
        }]
    );
    assert_eq!(
        layout_of(&mut ed, json!([mono, st1])),
        vec![
            MulticamTrack {
                format: TrackFormat::Mono,
                angle: None,
                channels: vec![0],
            },
            MulticamTrack {
                format: TrackFormat::Mono,
                angle: None,
                channels: vec![1],
            },
        ]
    );
    let mixed = layout_of(&mut ed, json!([s51, st1, nosound, mono]));
    assert_eq!(mixed.len(), 6);
    assert!(mixed.iter().all(|t| t.format == TrackFormat::Mono));
    assert_eq!(
        mixed.iter().map(|t| t.channels.clone()).collect::<Vec<_>>(),
        vec![vec![0], vec![1], vec![2], vec![3], vec![4], vec![5]]
    );
}

#[test]
fn multicam_reference_audio_copies_angle_one() {
    let mut env = FakeEnv::default();
    env.files.insert(
        PathBuf::from("a_s51.mov"),
        clip_info(&[(6, StreamTracks::FiveOne)]),
    );
    env.files
        .insert(PathBuf::from("b_nosound.mov"), clip_info(&[]));
    env.files.insert(
        PathBuf::from("c_st.mov"),
        clip_info(&[(2, StreamTracks::One)]),
    );
    let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
    let (s51, st, nosound) = (
        add_file(&mut ed, &env, "a_s51.mov"),
        add_file(&mut ed, &env, "c_st.mov"),
        add_file(&mut ed, &env, "b_nosound.mov"),
    );
    let ref_id = ok(
        &mut ed,
        &env,
        "multicam.clip",
        json!({ "media": [&s51, &st, &nosound], "audio": "reference" }),
    )["compound"]
        .as_str()
        .unwrap()
        .parse::<TimelineId>()
        .unwrap();
    let ref_k = ed.project().compound(ref_id).unwrap();
    let ref_audio_tracks: Vec<(TrackFormat, Option<MediaId>)> = ref_k
        .sheet
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .map(|t| (t.format, t.clips[0].media()))
        .collect();
    assert_eq!(
        ref_audio_tracks,
        vec![
            (TrackFormat::Adaptive(6), Some(s51)),
            (TrackFormat::Adaptive(6), Some(s51)),
            (TrackFormat::Adaptive(6), Some(s51)),
        ]
    );
    assert_eq!(
        audio_layout(ed.project(), ref_k),
        vec![MulticamTrack {
            format: TrackFormat::FiveOne,
            angle: None,
            channels: vec![0, 1, 2, 3, 4, 5],
        }]
    );
}

#[test]
fn multicam_adaptive_and_all_audio_modes() {
    let mut env = FakeEnv::default();
    env.files.insert(
        PathBuf::from("a_s51.mov"),
        clip_info(&[(6, StreamTracks::FiveOne)]),
    );
    env.files
        .insert(PathBuf::from("b_nosound.mov"), clip_info(&[]));
    env.files.insert(
        PathBuf::from("c_st.mov"),
        clip_info(&[(2, StreamTracks::One)]),
    );
    let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
    let (s51, st, nosound) = (
        add_file(&mut ed, &env, "a_s51.mov"),
        add_file(&mut ed, &env, "c_st.mov"),
        add_file(&mut ed, &env, "b_nosound.mov"),
    );
    let adap_id = ok(
        &mut ed,
        &env,
        "multicam.clip",
        json!({ "media": [&s51, &st], "audio": "adaptive" }),
    )["compound"]
        .as_str()
        .unwrap()
        .parse::<TimelineId>()
        .unwrap();
    assert_eq!(
        audio_layout(ed.project(), ed.project().compound(adap_id).unwrap()),
        vec![MulticamTrack {
            format: TrackFormat::Adaptive(2),
            angle: None,
            channels: vec![0, 1],
        }]
    );
    let all_id = ok(
        &mut ed,
        &env,
        "multicam.clip",
        json!({ "media": [&s51, &nosound, &st], "audio": "all" }),
    )["compound"]
        .as_str()
        .unwrap()
        .parse::<TimelineId>()
        .unwrap();
    assert_eq!(
        audio_layout(ed.project(), ed.project().compound(all_id).unwrap()),
        vec![
            MulticamTrack {
                format: TrackFormat::FiveOne,
                angle: Some(1),
                channels: vec![0, 1, 2, 3, 4, 5],
            },
            MulticamTrack {
                format: TrackFormat::Stereo,
                angle: Some(3),
                channels: vec![0, 1],
            },
        ]
    );
}

#[test]
fn multicam_deep_copies_source_markers_to_video_and_audio_subtracks() {
    let mut env = FakeEnv::default();
    let mut info = clip_info(&[(2, StreamTracks::One)]);
    info.timecode = Some(StartTimecode {
        count: 86_400,
        rate: Rational::new(24, 1).unwrap(),
        drop_frame: false,
    });
    env.files.insert(PathBuf::from("a.mov"), info);
    let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
    let id = add_file(&mut ed, &env, "a.mov");
    let k1 = ok(
        &mut ed,
        &env,
        "markers.add",
        json!({ "media": &id, "at": "10f", "name": "Sync", "color": "blue" }),
    )["marker"]
        .as_str()
        .unwrap()
        .to_string();
    ok(
        &mut ed,
        &env,
        "markers.add",
        json!({ "media": &id, "at": "40f", "name": "Note", "color": "red" }),
    );
    let cid = ok(
        &mut ed,
        &env,
        "multicam.clip",
        json!({ "media": [&id], "name": "MC" }),
    )["compound"]
        .as_str()
        .unwrap()
        .parse::<TimelineId>()
        .unwrap();
    ok(&mut ed, &env, "markers.remove", json!({ "marker": k1 }));
    ok(
        &mut ed,
        &env,
        "markers.add",
        json!({ "media": &id, "at": "80f", "name": "Later" }),
    );
    let k = ed.project().compound(cid).unwrap();
    assert!(k.sheet.markers.is_empty());
    let v_marks: Vec<(&str, i64)> = k
        .sheet
        .tracks
        .at(0)
        .clips
        .at(0)
        .clip
        .markers
        .iter()
        .map(|m| (m.name.as_str(), m.at))
        .collect();
    let a_marks: Vec<(&str, i64)> = k
        .sheet
        .tracks
        .at(1)
        .clips
        .at(0)
        .clip
        .markers
        .iter()
        .map(|m| (m.name.as_str(), m.at))
        .collect();
    assert_eq!(v_marks, vec![("Sync", 10), ("Note", 40)]);
    assert_eq!(a_marks, vec![("Sync", 10), ("Note", 40)]);
    ok(&mut ed, &env, "edit.append", json!({ "compound": &cid }));
    let doc = export(
        ed.project(),
        &ed.project().open_sheet(),
        "T",
        None,
        Locations::Absolute,
    )
    .unwrap();
    let stack = &doc["tracks"]["children"][0]["children"][0];
    let v_otio_marks = stack["children"][0]["children"][0]["markers"]
        .as_array()
        .unwrap();
    assert_eq!(v_otio_marks.len(), 2);
    assert_eq!(
        v_otio_marks[0]["marked_range"]["start_time"]["value"].as_f64(),
        Some(86410.0)
    );
    assert_eq!(
        v_otio_marks[1]["marked_range"]["start_time"]["value"].as_f64(),
        Some(86440.0)
    );
}

#[test]
fn multicam_otio_stack_names_channels_and_round_trip() {
    let mut env = FakeEnv::default();
    env.files
        .insert(PathBuf::from("a.mov"), clip_info(&[(2, StreamTracks::One)]));
    env.files
        .insert(PathBuf::from("b.mov"), clip_info(&[(1, StreamTracks::One)]));
    let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
    let a = add_file(&mut ed, &env, "a.mov");
    let b = add_file(&mut ed, &env, "b.mov");
    let all_id = ok(
        &mut ed,
        &env,
        "multicam.clip",
        json!({ "media": [&a, &b], "name": "Show", "audio": "all" }),
    )["compound"]
        .as_str()
        .unwrap()
        .parse::<TimelineId>()
        .unwrap();
    ok(&mut ed, &env, "edit.append", json!({ "compound": &all_id }));
    let doc = export(
        ed.project(),
        &ed.project().open_sheet(),
        "T",
        None,
        Locations::Absolute,
    )
    .unwrap();
    let tracks = doc["tracks"]["children"].as_array().unwrap();
    let v_stack = &tracks[0]["children"][0];
    let a1_stack = &tracks[1]["children"][0];
    let a2_stack = &tracks[2]["children"][0];
    assert_eq!(v_stack["name"].as_str(), Some("Show - Angle 1"));
    assert_eq!(a1_stack["name"].as_str(), Some("Show"));
    assert_eq!(a2_stack["name"].as_str(), Some("Show"));
    assert_eq!(
        a1_stack["metadata"]["Resolve_OTIO"]["Channels"],
        json!([
            { "Source Channel ID": 0, "Source Track ID": 0 },
            { "Source Channel ID": 1, "Source Track ID": 0 },
        ])
    );
    assert_eq!(
        a2_stack["metadata"]["Resolve_OTIO"]["Channels"],
        json!([{ "Source Channel ID": 0, "Source Track ID": 0 }])
    );
    let imported = import(&doc, None).unwrap();
    let audio_clips: Vec<_> = imported.clips.iter().filter(|c| !c.clip.video).collect();
    assert_eq!(audio_clips.len(), 2);
    assert_eq!(
        (audio_clips[0]
            .compound
            .as_ref()
            .and_then(|k| k.own.as_ref()))
        .map(|k| k.multicam_audio),
        Some(MulticamAudio::All)
    );
    assert_eq!(audio_clips[0].clip.sound_channels, vec![0, 1]);
    assert_eq!(audio_clips[1].clip.sound_channels, vec![0]);
}

#[test]
fn media_add_populates_tags_and_groups_multicam_by_camera() {
    let mut env = FakeEnv::default();
    env.files.insert(
        PathBuf::from("c1.mov"),
        clip_info(&[(2, StreamTracks::One)]),
    );
    env.files.insert(
        PathBuf::from("c2.mov"),
        clip_info(&[(2, StreamTracks::One)]),
    );
    env.tags.insert(
        PathBuf::from("c1.mov"),
        MediaTags {
            camera: Some("B".into()),
            reel: None,
            scene: Some("4A".into()),
            take: Some("2".into()),
            comment: Some("Wide".into()),
        },
    );
    env.tags.insert(
        PathBuf::from("c2.mov"),
        MediaTags {
            camera: Some("A".into()),
            ..Default::default()
        },
    );
    let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
    let id1 = add_file(&mut ed, &env, "c1.mov");
    let id2 = add_file(&mut ed, &env, "c2.mov");
    let m1 = ed.project().media(id1).unwrap();
    assert_eq!(m1.camera.as_deref(), Some("B"));
    assert_eq!(m1.scene.as_deref(), Some("4A"));
    assert_eq!(m1.take.as_deref(), Some("2"));
    assert_eq!(m1.comment.as_deref(), Some("Wide"));
    let laid = layout(
        ed.project(),
        &env,
        &[id1, id2],
        AngleSync::Timecode,
        false,
        Listen::FirstChannel,
    )
    .unwrap();
    assert_eq!(laid.rows[0].camera.as_deref(), Some("A"));
    assert_eq!(laid.rows[1].camera.as_deref(), Some("B"));
}

#[test]
fn multicam_adaptive_multistream_plan_routes_streams_to_distinct_slots() {
    let mut env = FakeEnv::default();
    env.files.insert(
        PathBuf::from("m2.mov"),
        clip_info(&[(1, StreamTracks::One), (1, StreamTracks::One)]),
    );
    let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
    let id = add_file(&mut ed, &env, "m2.mov");
    let cid = ok(
        &mut ed,
        &env,
        "multicam.clip",
        json!({ "media": [&id], "audio": "adaptive" }),
    )["compound"]
        .as_str()
        .unwrap()
        .parse::<TimelineId>()
        .unwrap();
    ok(&mut ed, &env, "edit.append", json!({ "compound": &cid }));
    let plan = vidcut_plan::render::flatten(
        ed.project(),
        &ed.project().open_sheet(),
        0,
        ed.project().end(&ed.project().open_sheet()),
    )
    .unwrap();
    let mix = plan.audio[0][0].mix().expect("the mix of the angle");
    let heard: Vec<(u32, Vec<u32>, Vec<u32>)> = mix
        .audio
        .iter()
        .filter_map(|lane| {
            let file = lane
                .iter()
                .find_map(vidcut_plan::render::AudioPiece::file)?;
            let h = file.heard.as_ref()?;
            Some((file.stream, h.channels.clone(), h.slots.clone()))
        })
        .collect();
    assert_eq!(heard, vec![(0, vec![0], vec![0]), (1, vec![0], vec![1])]);
}

#[test]
fn multicam_direct_audio_track_placement_populates_angle_and_channels() {
    let mut env = FakeEnv::default();
    env.files
        .insert(PathBuf::from("a_nosound.mov"), clip_info(&[]));
    env.files.insert(
        PathBuf::from("b_st.mov"),
        clip_info(&[(2, StreamTracks::One)]),
    );
    let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
    let a = add_file(&mut ed, &env, "a_nosound.mov");
    let b = add_file(&mut ed, &env, "b_st.mov");
    let cid = ok(
        &mut ed,
        &env,
        "multicam.clip",
        json!({ "media": [&a, &b], "audio": "all" }),
    )["compound"]
        .as_str()
        .unwrap()
        .parse::<TimelineId>()
        .unwrap();
    ok(
        &mut ed,
        &env,
        "edit.append",
        json!({ "compound": &cid, "track": "A1" }),
    );
    let c = &ed
        .project()
        .track(&ed.project().open_sheet(), "A1")
        .unwrap()
        .clips[0];
    assert!(!c.video);
    assert_eq!(c.angle(), Some(2));
    assert_eq!(c.sound_channels, vec![0, 1]);
}

#[test]
fn multicam_all_mode_cut_and_switch_preserve_per_angle_audio_tracks() {
    let mut env = FakeEnv::default();
    env.files.insert(
        PathBuf::from("a_st.mov"),
        clip_info(&[(2, StreamTracks::One)]),
    );
    env.files.insert(
        PathBuf::from("b_mono.mov"),
        clip_info(&[(1, StreamTracks::One)]),
    );
    let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
    let a = add_file(&mut ed, &env, "a_st.mov");
    let b = add_file(&mut ed, &env, "b_mono.mov");
    let cid = ok(
        &mut ed,
        &env,
        "multicam.clip",
        json!({ "media": [&a, &b], "audio": "all" }),
    )["compound"]
        .as_str()
        .unwrap()
        .parse::<TimelineId>()
        .unwrap();
    ok(&mut ed, &env, "edit.append", json!({ "compound": &cid }));
    ok(
        &mut ed,
        &env,
        "multicam.cut",
        json!({ "angle": 2, "at": "50f" }),
    );
    let v1: Vec<Option<u32>> = ed
        .project()
        .track(&ed.project().open_sheet(), "V1")
        .unwrap()
        .clips
        .iter()
        .map(|c| c.angle())
        .collect();
    let a1: Vec<Option<u32>> = ed
        .project()
        .track(&ed.project().open_sheet(), "A1")
        .unwrap()
        .clips
        .iter()
        .map(|c| c.angle())
        .collect();
    let a2: Vec<Option<u32>> = ed
        .project()
        .track(&ed.project().open_sheet(), "A2")
        .unwrap()
        .clips
        .iter()
        .map(|c| c.angle())
        .collect();
    assert_eq!(v1, vec![Some(1), Some(2)]);
    assert_eq!(a1, vec![Some(1)]);
    assert_eq!(a2, vec![Some(2)]);
    let first_v1 = ed
        .project()
        .track(&ed.project().open_sheet(), "V1")
        .unwrap()
        .clips[0]
        .id;
    ok(
        &mut ed,
        &env,
        "multicam.switch",
        json!({ "angle": 2, "clips": [first_v1] }),
    );
    assert_eq!(
        ed.project()
            .track(&ed.project().open_sheet(), "V1")
            .unwrap()
            .clips[0]
            .angle(),
        Some(2)
    );
    assert_eq!(
        ed.project()
            .track(&ed.project().open_sheet(), "A1")
            .unwrap()
            .clips[0]
            .angle(),
        Some(1)
    );
    assert_eq!(
        ed.project()
            .track(&ed.project().open_sheet(), "A2")
            .unwrap()
            .clips[0]
            .angle(),
        Some(2)
    );
}

#[test]
fn multicam_otio_unpack_restores_clip_markers_and_decompose_preserves_channels() {
    let mut env = FakeEnv::default();
    let mut st = clip_info(&[(2, StreamTracks::One)]);
    st.timecode = Some(StartTimecode {
        count: 86_400,
        rate: Rational::new(24, 1).unwrap(),
        drop_frame: false,
    });
    env.files.insert(PathBuf::from("/a_st.mov"), st);
    env.files.insert(
        PathBuf::from("/b_mono.mov"),
        clip_info(&[(1, StreamTracks::One)]),
    );
    let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
    let a = add_file(&mut ed, &env, "/a_st.mov");
    let b = add_file(&mut ed, &env, "/b_mono.mov");
    ok(
        &mut ed,
        &env,
        "markers.add",
        json!({ "media": &a, "at": "15f", "name": "Cue" }),
    );
    let cid = ok(
        &mut ed,
        &env,
        "multicam.clip",
        json!({ "media": [&a, &b], "sync": "in", "name": "Mix" }),
    )["compound"]
        .as_str()
        .unwrap()
        .parse::<TimelineId>()
        .unwrap();
    ok(&mut ed, &env, "edit.append", json!({ "compound": &cid }));
    let mut doc = export(
        ed.project(),
        &ed.project().open_sheet(),
        "T",
        None,
        Locations::Absolute,
    )
    .unwrap();
    doc["metadata"]["vidcut"]
        .as_object_mut()
        .unwrap()
        .remove("project");
    let mut ed2 = Editor::new(Project::new(Settings::default()), Default::default());
    ok(&mut ed2, &env, "timeline.import", json!({ "otio": doc }));
    let k2 = &ed2.project().compounds[0];
    assert!(k2.sheet.markers.is_empty());
    assert_eq!(k2.sheet.tracks.at(0).clips[0].markers.len(), 1);
    assert_eq!(k2.sheet.tracks.at(0).clips[0].markers[0].at, 15);
    assert_eq!(k2.sheet.tracks.at(0).clips[0].markers[0].name, "Cue");
    assert_eq!(k2.sheet.tracks.at(2).clips[0].markers.len(), 1);
    assert_eq!(k2.sheet.tracks.at(2).clips[0].markers[0].at, 15);
    let v1_id = ed
        .project()
        .track(&ed.project().open_sheet(), "V1")
        .unwrap()
        .clips[0]
        .id;
    ok(&mut ed, &env, "edit.decompose", json!({ "clips": [v1_id] }));
    assert_eq!(
        ed.project()
            .track(&ed.project().open_sheet(), "A1")
            .unwrap()
            .clips[0]
            .audio
            .as_ref()
            .unwrap()
            .channels,
        vec![0]
    );
    assert_eq!(
        ed.project()
            .track(&ed.project().open_sheet(), "A2")
            .unwrap()
            .clips[0]
            .audio
            .as_ref()
            .unwrap()
            .channels,
        vec![1]
    );
}

#[test]
fn multicam_source_mixed_uses_outer_mono_format_and_compound_tape_plays_all_streams() {
    let mut env = FakeEnv::default();
    env.files.insert(
        PathBuf::from("a_m2.mov"),
        clip_info(&[(1, StreamTracks::One), (1, StreamTracks::One)]),
    );
    env.files.insert(
        PathBuf::from("b_mono.mov"),
        clip_info(&[(1, StreamTracks::One)]),
    );
    let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
    let a = add_file(&mut ed, &env, "a_m2.mov");
    let b = add_file(&mut ed, &env, "b_mono.mov");
    let cid = ok(
        &mut ed,
        &env,
        "multicam.clip",
        json!({ "media": [&a, &b], "audio": "source" }),
    )["compound"]
        .as_str()
        .unwrap()
        .parse::<TimelineId>()
        .unwrap();
    let tape = crate::editor::compound_tape(ed.project(), cid).unwrap();
    let tape_heard: Vec<(u32, Vec<u32>, Vec<u32>)> = tape
        .audio
        .iter()
        .filter_map(|lane| {
            let file = lane
                .iter()
                .find_map(vidcut_plan::render::AudioPiece::file)?;
            let h = file.heard.as_ref()?;
            Some((file.stream, h.channels.clone(), h.slots.clone()))
        })
        .collect();
    assert_eq!(
        tape_heard,
        vec![(0, vec![0], vec![0]), (1, vec![0], vec![1])]
    );
    ok(&mut ed, &env, "edit.append", json!({ "compound": &cid }));
    let plan = vidcut_plan::render::flatten(
        ed.project(),
        &ed.project().open_sheet(),
        0,
        ed.project().end(&ed.project().open_sheet()),
    )
    .unwrap();
    let a2_inner = plan.audio[1][0].mix().expect("the mix of the angle");
    assert_eq!(a2_inner.strips[0].format, Some(TrackFormat::Mono));
    let a2_strip = plan.strips.iter().find(|s| s.lanes == [1]).unwrap();
    assert_eq!(a2_strip.format, Some(TrackFormat::Mono));
    assert_eq!(a2_strip.law, vidcut_plan::render::PanLaw::Mono);
}

#[test]
fn multicam_source_tracks_patching_respects_audio_layout_and_lead_sound() {
    let mut env = FakeEnv::default();
    env.files.insert(
        PathBuf::from("a_st.mov"),
        clip_info(&[(2, StreamTracks::One)]),
    );
    env.files.insert(
        PathBuf::from("b_mono.mov"),
        clip_info(&[(1, StreamTracks::One)]),
    );
    let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
    let a = add_file(&mut ed, &env, "a_st.mov");
    let b = add_file(&mut ed, &env, "b_mono.mov");
    let cid = ok(
        &mut ed,
        &env,
        "multicam.clip",
        json!({ "media": [&a, &b], "audio": "all" }),
    )["compound"]
        .as_str()
        .unwrap()
        .parse::<TimelineId>()
        .unwrap();
    ok(
        &mut ed,
        &env,
        "edit.append",
        json!({
            "compound": &cid,
            "source_tracks": { "V1": null, "A1": null, "A2": "A1" }
        }),
    );
    assert!(
        ed.project()
            .track(&ed.project().open_sheet(), "V1")
            .unwrap()
            .clips
            .is_empty()
    );
    let a1 = &ed
        .project()
        .track(&ed.project().open_sheet(), "A1")
        .unwrap()
        .clips[0];
    assert!(!a1.video);
    assert_eq!(a1.angle(), Some(2));
    assert_eq!(a1.sound_channels, vec![0]);
}

#[test]
fn multicam_copied_markers_rescale_duration_across_fps_and_conform() {
    let mut env = FakeEnv::default();
    let mut info = media_info(5.0, Rational::new(48, 1).unwrap(), true);
    info.audio[0].tracks = StreamTracks::One;
    env.files.insert(PathBuf::from("hi.mov"), info);
    let mut ed = Editor::new(
        Project::new(Settings {
            fps: Rational::new(24, 1).unwrap(),
            auto_format: false,
            ..Settings::default()
        }),
        Default::default(),
    );
    let id = add_file(&mut ed, &env, "hi.mov");
    ok(
        &mut ed,
        &env,
        "markers.add",
        json!({ "media": &id, "at": "3f", "duration": "4f", "name": "Beat" }),
    );
    let cid = ok(&mut ed, &env, "multicam.clip", json!({ "media": [&id] }))["compound"]
        .as_str()
        .unwrap()
        .parse::<TimelineId>()
        .unwrap();
    let mut clip = ed
        .project()
        .compound(cid)
        .unwrap()
        .sheet
        .tracks
        .at(0)
        .clips
        .at(0)
        .cloned();
    assert_eq!((clip.markers[0].at, clip.markers[0].duration), (2, 2));
    let r = vidcut_project::conform::Rates::new(
        Rational::new(24, 1).unwrap(),
        Rational::new(48, 1).unwrap(),
    )
    .unwrap();
    vidcut_project::conform::clip(
        ed.project(),
        &mut clip,
        r,
        &std::collections::HashMap::new(),
    );
    assert_eq!((clip.markers[0].at, clip.markers[0].duration), (4, 4));
}

#[test]
fn multicam_five_one_film_preserves_order_and_loudest_match_tie_is_deterministic() {
    let mut env = FakeEnv::default();
    env.files.insert(
        PathBuf::from("film.mov"),
        clip_info(&[(6, StreamTracks::FiveOneFilm)]),
    );
    let mut ed = Editor::new(Project::new(Settings::default()), Default::default());
    let id = add_file(&mut ed, &env, "film.mov");
    let cid = ok(&mut ed, &env, "multicam.clip", json!({ "media": [&id] }))["compound"]
        .as_str()
        .unwrap()
        .parse::<TimelineId>()
        .unwrap();
    let k = ed.project().compound(cid).unwrap();
    assert_eq!(
        audio_layout(ed.project(), k),
        vec![MulticamTrack {
            format: TrackFormat::FiveOneFilm,
            angle: None,
            channels: vec![0, 2, 1, 4, 5, 3],
        }]
    );
    let a = SoundMatch {
        shift: 1.0,
        score: 20.0,
        level: -12.0,
        overlap: 6.0,
    };
    let b = SoundMatch {
        shift: 3.0,
        score: 20.0,
        level: -12.0,
        overlap: 6.0,
    };
    assert_eq!(loudest_match(&[a, b]).unwrap().shift, 3.0);
    assert_eq!(loudest_match(&[b, a]).unwrap().shift, 3.0);
}
