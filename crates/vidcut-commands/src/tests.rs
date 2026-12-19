use std::path::PathBuf;

use vidcut_settings::preferences::GuidesPatch;

use crate::protocol::method_params;
use crate::*;

#[test]
fn an_unknown_method_names_the_method() {
    let e = Request::from_parts("no.such", None).unwrap_err();
    assert_eq!(e.message, "unknown method \"no.such\"; see `vidcut schema`");
}

#[test]
fn keyframes_parses_as_a_panel() {
    let request = Request::from_parts(
        "gui.show",
        Some(serde_json::json!({ "panel": "keyframes" })),
    )
    .unwrap();
    assert_eq!(
        request,
        Request::Window(WindowCommand::GuiShow(crate::GuiShow::new(
            GuiPanel::Keyframes
        )))
    );
}

#[test]
fn a_bad_panel_is_invalid_params() {
    let e =
        Request::from_parts("gui.show", Some(serde_json::json!({ "panel": "log" }))).unwrap_err();
    assert!(
        e.message
            .starts_with("invalid params for gui.show: unknown variant `log`, expected "),
        "{e}"
    );
}

#[test]
fn every_parameter_given_is_known() {
    use serde_json::json;
    for params in [
        json!({ "auto": false }),
        json!({ "media": null, "width": null, "auto": false }),
        json!({ "media": ["m1"], "auto": true }),
    ] {
        Request::from_parts("proxy.generate", Some(params.clone()))
            .unwrap_or_else(|e| panic!("{params}: {e}"));
    }
    for params in [json!({ "autoo": true }), json!({ "autoo": false })] {
        let e = Request::from_parts("proxy.generate", Some(params)).unwrap_err();
        assert_eq!(
            e.message,
            "unknown parameter(s) autoo for proxy.generate; see `vidcut schema proxy.generate`"
        );
    }
}

#[test]
fn an_empty_search_list_is_a_parameter() {
    let request =
        Request::from_parts("media.relink", Some(serde_json::json!({ "search": [] }))).unwrap();
    assert_eq!(
        request,
        Request::Media(MediaCommand::MediaRelink {
            media: None,
            path: None,
            search: Vec::new(),
        })
    );
}

#[test]
fn null_params_are_missing_params() {
    let request = Request::from_parts("project.get", Some(serde_json::Value::Null)).unwrap();
    assert_eq!(request, Request::Project(ProjectCommand::ProjectGet {}));
}

#[test]
fn a_bad_parameter_in_apply_names_the_entry() {
    let e = Request::from_parts(
        "apply",
        Some(serde_json::json!({
            "commands": [
                {"method": "project.get", "params": {}},
                {"method": "proxy.generate", "params": {"autoo": true}}
            ]
        })),
    )
    .unwrap_err();
    assert_eq!(
        e.message,
        "entry 2: unknown parameter(s) autoo for proxy.generate; see `vidcut schema proxy.generate`"
    );
}

#[test]
fn an_unknown_method_in_apply_names_the_entry() {
    let e = Request::from_parts(
        "apply",
        Some(serde_json::json!({
            "commands": [
                {"method": "project.get", "params": {}},
                {"method": "no.such", "params": {}}
            ]
        })),
    )
    .unwrap_err();
    assert_eq!(
        e.message,
        "entry 2: unknown method \"no.such\"; see `vidcut schema`"
    );
}

#[test]
fn paths_include_those_of_batched_commands() {
    let mut r = Request::from_parts(
        "apply",
        Some(serde_json::json!({"commands": [
            {"method": "media.add", "params": {"paths": ["a.mp4", "b.mp4"]}},
            {"method": "edit.split", "params": {"at": "1s"}},
            {"method": "timeline.import", "params": {"path": "c.otio", "search": ["d"]}},
        ]})),
    )
    .unwrap();
    let paths: Vec<_> = r.paths_mut().into_iter().map(|p| p.clone()).collect();
    assert_eq!(paths, ["a.mp4", "b.mp4", "c.otio", "d"].map(PathBuf::from));
}

#[test]
fn viewer_set_reads_a_count_without_a_mode() {
    let r = Request::from_parts(
        "viewer.set",
        Some(serde_json::json!({ "display": "timer1" })),
    )
    .unwrap();
    assert_eq!(
        r,
        Request::Window(WindowCommand::ViewerSet(crate::ViewerSet {
            display: Some(TimecodeDisplay::Timer1),
            ..Default::default()
        }))
    );
}

#[test]
fn viewer_guides_round_trips() {
    let request = Request::from_parts(
        "viewer.guides",
        Some(serde_json::json!({ "framing": "social_9_16", "center": true })),
    )
    .unwrap();
    assert_eq!(
        request,
        Request::Window(WindowCommand::ViewerGuides(GuidesPatch {
            framing: Some(vidcut_settings::preferences::Framing::Social9_16),
            center: Some(true),
            ..GuidesPatch::default()
        }))
    );
    let back = serde_json::to_value(&request).unwrap();
    assert_eq!(back["method"], "viewer.guides");
    assert_eq!(back["params"]["framing"], "social_9_16");
    assert_eq!(back["params"]["center"], true);
    assert!(back["params"].get("enabled").is_none());
}

#[test]
fn viewer_guides_with_no_fields_is_empty() {
    let request = Request::from_parts("viewer.guides", Some(serde_json::json!({}))).unwrap();
    assert_eq!(
        request,
        Request::Window(WindowCommand::ViewerGuides(GuidesPatch::default()))
    );
}

#[test]
fn gui_only_reads_video_only() {
    let request =
        Request::from_parts("gui.only", Some(serde_json::json!({ "video_only": true }))).unwrap();
    assert_eq!(
        request,
        Request::Window(WindowCommand::GuiOnly {
            video_only: Some(true),
            audio_only: None,
        })
    );
}

#[test]
fn viewer_overlay_with_no_field_toggles() {
    let request = Request::from_parts("gui.viewer_overlay", Some(serde_json::json!({}))).unwrap();
    assert_eq!(
        request,
        Request::Window(WindowCommand::GuiViewerOverlay { on: None })
    );
}

#[test]
fn fast_review_with_no_field_toggles() {
    let request = Request::from_parts("player.fast_review", Some(serde_json::json!({}))).unwrap();
    assert_eq!(
        request,
        Request::Window(WindowCommand::PlayerFastReview { on: None })
    );
}

#[test]
fn viewer_frame_sets_full_screen() {
    let request = Request::from_parts(
        "viewer.frame",
        Some(serde_json::json!({ "mode": "full_screen" })),
    )
    .unwrap();
    assert_eq!(
        request,
        Request::Window(WindowCommand::ViewerFrame {
            mode: ViewerFrame::FullScreen,
        })
    );
}

#[test]
fn viewer_frame_sets_the_enhanced_viewer() {
    let request = Request::from_parts(
        "viewer.frame",
        Some(serde_json::json!({ "mode": "enhanced" })),
    )
    .unwrap();
    assert_eq!(
        request,
        Request::Window(WindowCommand::ViewerFrame {
            mode: ViewerFrame::Enhanced,
        })
    );
}

#[test]
fn shift_f_toggles_full_screen() {
    assert_eq!(
        viewer_frame_after(ViewerFrame::Page, ViewerFrameKey::FullScreen),
        ViewerFrame::FullScreen
    );
}

#[test]
fn shift_f_again_returns_to_the_page() {
    assert_eq!(
        viewer_frame_after(ViewerFrame::FullScreen, ViewerFrameKey::FullScreen),
        ViewerFrame::Page
    );
}

#[test]
fn alt_f_from_full_screen_opens_the_enhanced_viewer() {
    assert_eq!(
        viewer_frame_after(ViewerFrame::FullScreen, ViewerFrameKey::Enhanced),
        ViewerFrame::Enhanced
    );
}

#[test]
fn escape_leaves_the_enhanced_viewer() {
    assert_eq!(
        viewer_frame_after(ViewerFrame::Enhanced, ViewerFrameKey::Escape),
        ViewerFrame::Page
    );
}

#[test]
fn viewer_guides_is_a_projectless_preference() {
    let request = Request::from_parts("viewer.guides", Some(serde_json::json!({}))).unwrap();
    assert!(request.is_projectless());
    assert!(!request.is_live());
    assert!(!request.is_mutation());
}

#[test]
fn flattened_grade_window_set_round_trips_flat_json() {
    let params = serde_json::json!({
        "clip": "c1",
        "layer": 2,
        "node": 1,
        "window": 0,
        "size": 0.4,
        "follow": null
    });
    let request = Request::from_parts("grade.window.set", Some(params.clone())).unwrap();
    let out = serde_json::to_value(&request).unwrap();
    assert_eq!(out["method"], "grade.window.set");
    assert_eq!(out["params"], params);
}

#[test]
fn flattened_speech_params_keeps_flat_wire_paths_and_mutation() {
    let mut request = Request::from_parts(
        "media.transcribe",
        Some(serde_json::json!({
            "media": "m1",
            "model": "xai",
            "model_file": "m.gguf",
            "vad_file": "v.bin",
            "speakers": true,
            "xai": { "format": true }
        })),
    )
    .unwrap();
    assert!(request.is_mutation());
    let paths: Vec<PathBuf> = request.paths_mut().into_iter().map(|p| p.clone()).collect();
    assert_eq!(paths, [PathBuf::from("m.gguf"), PathBuf::from("v.bin")]);
    let out = serde_json::to_value(&request).unwrap();
    assert_eq!(out["params"]["model"], "xai");
    assert_eq!(out["params"]["speakers"], true);
    assert!(out["params"].get("speech").is_none());
}

#[test]
fn flattened_methods_expose_flat_schema_properties() {
    let params = method_params();
    for (method, expected) in [
        ("grade.set", ["clips", "timeline", "layer", "group", "lift"]),
        (
            "grade.window.set",
            ["clip", "timeline", "layer", "size", "follow"],
        ),
        (
            "grade.keys.add",
            ["clip", "timeline", "layer", "window", "sizing"],
        ),
        (
            "grade.mask.set",
            ["clip", "layer", "node", "invert", "blur_radius"],
        ),
        (
            "picture.set",
            ["clips", "position", "opacity", "dynamic_zoom", "follow"],
        ),
        ("titles.set", ["clip", "text", "align", "look", "at"]),
        ("keyframes.move", ["clips", "param", "frames", "at", "by"]),
        (
            "media.transcribe",
            ["media", "model", "model_file", "speakers", "xai"],
        ),
    ] {
        let known = &params[method];
        for key in expected {
            assert!(known.contains(key), "{method} missing {key}");
        }
        for wrapper in ["target", "change", "speech"] {
            assert!(!known.contains(wrapper), "{method} leaked {wrapper}");
        }
    }
}

#[test]
fn gui_timeline_viewer_background_round_trips_all_modes() {
    for (wire, expected) in [
        ("black", ViewerBackground::Black),
        ("checkerboard", ViewerBackground::Checkerboard),
        ("grey", ViewerBackground::Grey),
        ("alert_red", ViewerBackground::AlertRed),
    ] {
        let params = serde_json::json!({ "viewer_background": wire });
        let request = Request::from_parts("gui.timeline", Some(params.clone())).unwrap();
        match &request {
            Request::Window(WindowCommand::GuiTimeline { options, .. }) => {
                assert_eq!(options.viewer_background, Some(expected))
            }
            other => panic!("unexpected request: {other:?}"),
        }
        let out = serde_json::to_value(&request).unwrap();
        assert_eq!(out["method"], "gui.timeline");
        assert_eq!(out["params"]["viewer_background"], wire);
    }
}

#[test]
fn comp_set_image_file_participates_in_paths_mut() {
    let mut set = Request::from_parts(
        "comp.set",
        Some(serde_json::json!({
            "clip": "c1",
            "node": "Text1",
            "image_file": "tex/clip.mp4"
        })),
    )
    .unwrap();
    let paths: Vec<PathBuf> = set.paths_mut().into_iter().map(|p| p.clone()).collect();
    assert_eq!(paths, [PathBuf::from("tex/clip.mp4")]);

    let mut clear = Request::from_parts(
        "comp.set",
        Some(serde_json::json!({
            "clip": "c1",
            "node": "Text1",
            "image_file": ""
        })),
    )
    .unwrap();
    assert!(clear.paths_mut().is_empty());
}

#[test]
fn protocol_schema_has_unique_methods_without_other_editor_or_page_refs() {
    let root = protocol_schema();
    let mut seen = std::collections::HashSet::new();
    for variant in root["oneOf"].as_array().expect("oneOf") {
        for name in method_names(variant) {
            assert!(!name.is_empty());
            assert!(seen.insert(name.to_string()), "duplicate method {name}");
        }
    }
    let text = serde_json::to_string(root).expect("schema json");
    let forbidden = concat!("Re", "solve");
    assert!(
        !text.contains(forbidden),
        "protocol schema mentions forbidden editor name"
    );
    for pat in ["(p. ", "(pp. ", " p. ", " pp. "] {
        assert!(
            !text.contains(pat),
            "protocol schema contains manual page reference {pat:?}"
        );
    }
}

#[test]
fn request_routing_flags_are_mutually_consistent() {
    let samples = [
        ("schema", serde_json::json!({})),
        ("doctor", serde_json::json!({})),
        ("looks.list", serde_json::json!({})),
        (
            "looks.delete",
            serde_json::json!({"kind": "subtitles", "name": "x"}),
        ),
        ("presets.list", serde_json::json!({})),
        ("project.get", serde_json::json!({})),
        ("timeline.get", serde_json::json!({})),
        ("player.state", serde_json::json!({})),
        ("selection.get", serde_json::json!({})),
        ("gui.quit", serde_json::json!({})),
        ("edit.split", serde_json::json!({"at": "1s"})),
        ("history.undo", serde_json::json!({})),
    ];
    for (method, params) in samples {
        let req = Request::from_parts(method, Some(params)).unwrap();
        assert!(
            !(req.is_live() && req.is_projectless()),
            "{method} cannot be both live and projectless"
        );
        assert!(
            !(req.is_projectless() && req.is_mutation()),
            "{method} cannot be both projectless and a project mutation"
        );
        assert!(
            !(req.is_live() && req.is_mutation()),
            "{method} cannot be both live and a project mutation"
        );
    }
}

fn sample_project_and_extras() -> (
    vidcut_project::model::Project,
    vidcut_project::model::PowerGradesDelta,
    crate::steps::Mark,
    crate::steps::Step,
) {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use vidcut_project::automation::{
        Automation, OnStop, Param as AutoParam, Point as AutoPoint, RecordMode, Touch,
    };
    use vidcut_project::camera_raw::{
        BrawSettings, ClipCameraRaw, ClipDecodeQuality, ClipDecodeUsing, ProjectCameraRaw,
        RawDecodeQuality, RawFormat, RawInfo,
    };
    use vidcut_project::export::{ExportOverride, ExportParams, ExportSettings};
    use vidcut_project::model::*;
    use vidcut_project::shared::{Shared, SharedVec};
    use vidcut_project::time::Rational;

    let mut next_id = NextIds::first();
    let m1_id = next_id.alloc_media();
    let m2_id = next_id.alloc_media();
    let t1_id = next_id.alloc_timeline();
    let t2_id = next_id.alloc_timeline();
    let cmp_id = next_id.alloc_timeline();
    let mc_id = next_id.alloc_timeline();
    let tr_v1 = next_id.alloc_track();
    let tr_a1 = next_id.alloc_track();
    let tr_a2 = next_id.alloc_track();
    let tr_cv1 = next_id.alloc_track();
    let tr_mv1 = next_id.alloc_track();
    let tr_ma1 = next_id.alloc_track();
    let st_1 = next_id.alloc_subtitle_track();
    let c_media = next_id.alloc_clip();
    let c_audio = next_id.alloc_clip();
    let c_layer = next_id.alloc_clip();
    let c_title = next_id.alloc_clip();
    let c_gen = next_id.alloc_clip();
    let c_carried = next_id.alloc_clip();
    let c_cmp = next_id.alloc_clip();
    let c_mc = next_id.alloc_clip();
    let c_adj = next_id.alloc_clip();
    let c_off = next_id.alloc_clip();
    let c_sub_media = next_id.alloc_clip();
    let c_mc_v = next_id.alloc_clip();
    let c_mc_a = next_id.alloc_clip();
    let mk_tl = next_id.alloc_marker();
    let mk_clip = next_id.alloc_marker();
    let mk_media = next_id.alloc_marker();
    let x_pic = next_id.alloc_transition();
    let x_aud = next_id.alloc_transition();
    let x_kept = next_id.alloc_transition();
    let q1_id = next_id.alloc_cue();
    let g1_id = next_id.alloc_group();
    let s1_id: StillId = serde_json::from_str("\"s1\"").unwrap();
    next_id.still += 1;
    let a1_id: AlbumId = serde_json::from_str("\"a1\"").unwrap();
    next_id.album += 1;
    let cg1_id = next_id.alloc_color_group();
    let sh1_num = next_id.shared;
    next_id.shared += 1;
    let job_id: RenderJobId = serde_json::from_str("\"r1\"").unwrap();
    let pg_album: AlbumId = serde_json::from_str("\"p1\"").unwrap();
    let pg_still: StillId = serde_json::from_str("\"pg1\"").unwrap();
    let b1 = FIRST_BUS;
    let b2: BusId = serde_json::from_str("\"B2\"").unwrap();
    let vca1 = FIRST_VCA;

    let fps_23976 = Rational::new(24_000, 1001).unwrap();
    let fps_2997 = Rational::new(30_000, 1001).unwrap();
    let frame = [3840.0, 2160.0];

    let mut fillers = BTreeMap::new();
    fillers.insert("en".to_string(), vec!["um".to_string(), "uh".to_string()]);
    let mut camera_raw = ProjectCameraRaw::default();
    camera_raw.cinema_dng.decode_quality = RawDecodeQuality::Half;
    camera_raw.blackmagic_raw.decode_quality = RawDecodeQuality::Quarter;
    let settings = Settings {
        fps: fps_2997,
        width: 3840,
        height: 2160,
        sample_rate: 96_000,
        channels: 6,
        ripple_on: false,
        position_lock: true,
        automation_follows_edit: false,
        automation_mode: RecordMode::Trim,
        automation_touch: Touch::Latch,
        automation_on_stop: OnStop::Return,
        automation_enables: vec![AutoParam::Fader, AutoParam::Mute],
        drop_frame: true,
        auto_format: false,
        use_proxies: true,
        fillers,
        timeline_colors: TimelineColors::DaVinciWideGamut,
        output_colors: OutputColors::Pq,
        scaling: Scaling::Fill,
        resize_filter: ResizeFilter::Lanczos,
        retime: ProjectRetime::FrameBlend,
        upscaler: ProjectUpscaler::Classic,
        render_cache: RenderCache::Smart,
        input_lut: Some(PathBuf::from("luts/in.cube")),
        output_lut: Some(PathBuf::from("luts/out.cube")),
        video_monitor_lut: Some(PathBuf::from("luts/mon.cube")),
        color_viewer_lut: MonitorLut::File(PathBuf::from("luts/viewer.cube")),
        scopes_lut: MonitorLut::File(PathBuf::from("luts/scopes.cube")),
        dynamics_profile: DynamicsProfile { start: 2, end: 3 },
        node_stack_layers: vec!["Base".to_string(), "Look".to_string()],
        target_loudness: -14.0,
        loudness_scale: LoudnessScale::Ebu18,
        apply_keys: ApplyKeys::StartFrames,
        preserve_nodes: 2,
        use_labels_on_still_export: true,
        version_names: vec!["Warm".to_string(), "Cool".to_string()],
        remote_versions: true,
        camera_raw,
    };

    let sample_marker = |id, at| Marker {
        id,
        at,
        duration: 5,
        name: "Beat".to_string(),
        color: "blue".to_string(),
        note: "Check cut".to_string(),
        keywords: vec!["action".to_string()],
    };

    let mut m1 = Media::new(m1_id, PathBuf::from("media/cam_a.braw"));
    m1.name = "Cam A".to_string();
    m1.size = 123_456;
    m1.mtime_ns = 9_999;
    m1.bin = "Dailies/Day 1".to_string();
    m1.info = MediaInfo {
        format: "mov".to_string(),
        duration: 12.5,
        start_time: 0.0,
        video: Some(VideoInfo {
            codec: "prores".to_string(),
            profile: Some("HQ".to_string()),
            level: Some(40),
            width: 3840,
            height: 2160,
            sar: [1, 1],
            pix_fmt: "yuv422p10le".to_string(),
            fps: fps_23976,
            vfr: false,
            first_pts: 0.0,
            duration: 12.5,
            rotation: 90,
            fields: None,
            hdr: Some(Hdr::Pq),
            still: false,
            mastering: None,
            light: None,
            hdr10plus: true,
            alpha: true,
            dolby_vision: None,
            raw: Some(RawInfo {
                format: RawFormat::BlackmagicRaw,
                camera: Some("Pocket 6K".to_string()),
                color_science: None,
                color_space: None,
                gamma: None,
                iso: Some(800),
                iso_list: vec![400, 800, 3200],
                exposure: 0.0,
                color_temp: 5600.0,
                tint: 0.0,
                sidecar: true,
                dng_default: None,
                braw_default: Some(BrawSettings::default()),
            }),
        }),
        audio: vec![AudioInfo {
            index: 0,
            codec: "pcm_s24le".to_string(),
            sample_rate: 48_000,
            channels: 2,
            tracks: StreamTracks::One,
            first_pts: 0.0,
            duration: 12.5,
        }],
        timecode: Some(StartTimecode {
            count: 86_400,
            rate: fps_23976,
            drop_frame: false,
        }),
    };
    m1.marks = Marks {
        mark_in: Some(10),
        mark_out: Some(120),
        audio: Some(MarkPair {
            mark_in: Some(12),
            mark_out: Some(118),
        }),
    };
    m1.proxy = Some(Proxy {
        file: "cam_a_proxy.mov".to_string(),
        source_size: 123_456,
        source_mtime_ns: 9_999,
        width: 960,
        height: 540,
        codec: "h264".to_string(),
        color_space: ColorSpace::Bt709,
    });
    m1.color = Some("teal".to_string());
    m1.flags = vec!["blue".to_string()];
    m1.camera = Some("A".to_string());
    m1.reel = Some("R001".to_string());
    m1.created = Some("2026-12-19".to_string());
    m1.scene = Some("12".to_string());
    m1.shot = Some("3".to_string());
    m1.take = Some("2".to_string());
    m1.comment = Some("Hero".to_string());
    m1.fingerprint = Some("deadbeef".to_string());
    m1.color_space = ColorSpace::Pq;
    m1.input_lut = Some(PathBuf::from("luts/cam_a.cube"));
    m1.alpha_mode = AlphaMode::Premultiplied;
    m1.upscale = MediaUpscale {
        on: true,
        sharpness: Sharpness::High,
        upscaler: MediaUpscaler::Classic,
    };
    m1.left_out = vec![(20, 30)];
    m1.words = vec![ChosenWords {
        stream: 0,
        main: Some("tr_1".to_string()),
        changes: vec![WordsChange {
            start: 1.0,
            end: 2.0,
            words: vec![ChangedWord {
                text: "hello".to_string(),
                start: 1.0,
                end: 1.5,
                joined: false,
            }],
            from: Some("tr_0".to_string()),
        }],
    }];
    m1.markers = vec![sample_marker(mk_media, 24)];
    m1.remote_versions = vec![Copied::new(
        GradeVersion {
            name: "Remote 1".to_string(),
            grade: Some(Grade::usual(frame)),
            render_disabled: true,
            flat_pass: true,
        },
        fps_23976,
    )];

    let mut m2 = Media::new(m2_id, PathBuf::from("media/boom.wav"));
    m2.name = "Boom".to_string();
    m2.size = 44_100;
    m2.mtime_ns = 1_234;
    m2.info = MediaInfo {
        format: "wav".to_string(),
        duration: 10.0,
        start_time: 0.0,
        video: None,
        audio: vec![AudioInfo {
            index: 0,
            codec: "pcm_s24le".to_string(),
            sample_rate: 48_000,
            channels: 1,
            tracks: StreamTracks::One,
            first_pts: 0.0,
            duration: 10.0,
        }],
        timecode: None,
    };
    m2.subtitles = Some(SubtitleFile {
        format: SubtitleFileFormat::Srtx,
        encoding: "UTF-8".to_string(),
        cues: 1,
        language: Some("en".to_string()),
        first: "Hello".to_string(),
        warnings: vec!["minor".to_string()],
    });

    let media = MediaPool::of(vec![m1, m2]).unwrap();

    let keyframe = Keyframe {
        frame: 5,
        value: 0.75,
        in_handle: Some(Handle {
            frames: -2.0,
            value: -0.1,
        }),
        out_handle: Some(Handle {
            frames: 2.0,
            value: 0.2,
        }),
        step: Some(KeyStep::In),
        repeat: Some(KeyRepeat::Loop),
    };

    let corrector = Corrector {
        lift: [0.05, 0.0, -0.02, 0.01],
        contrast: 1.15,
        saturation: 62.0,
        ..Corrector::default()
    };
    let mut c_node = GradeNode::corrector(Some(GradeLink::picture(0)), [0.5, 0.0], frame);
    c_node.label = "Primary".to_string();
    c_node.tool = GradeTool::Corrector(Box::new(corrector.clone()));
    c_node.keys = vec![GradeKey {
        frame: 10,
        kind: GradeKeyKind::Dynamic,
        start: 1,
        end: 1,
        values: corrector.clone(),
        mix: Vec::new(),
        key: KeyOutput::default(),
        key_input: KeyInput::default(),
        qualifier: Qualifier::default(),
        edl: true,
    }];
    c_node.animated = true;
    c_node.qualifier.mode = QualifierMode::Rgb;
    c_node.qualifier.hue_center = 35.0;
    c_node.windows[0].on = true;
    c_node.windows[0].name = "Box".to_string();
    c_node.windows[0].keys = vec![WindowKey {
        frame: 0,
        kind: GradeKeyKind::Static,
        start: 1,
        end: 1,
        window: c_node.windows[0].untracked(),
        edl: false,
    }];
    let shared_node_data = c_node.shared_part();
    c_node.shared = Some(sh1_num);
    let rich_grade = Grade {
        nodes: vec![c_node],
        output: Some(GradeLink {
            node: 1,
            key: false,
            made: 2,
            output: 0,
        }),
        alpha: Some(AlphaOutput {
            link: Some(GradeLink::key(1)),
        }),
        layers: vec![Grade::usual(frame)],
        kept_layers: vec![Grade::usual(frame)],
    };

    let motion_path = MotionPath {
        subject: Some(Subject::Face),
        tracked: true,
        samples: Arc::new(vec![PathSample {
            frame: 0,
            center: [0.5, 0.5],
            size: [0.2, 0.3],
            rotation: 4.0,
        }]),
        tracks: vec![[0, 10]],
        bends: vec![PathBend {
            after: 0,
            before: 10,
            center: [0.51, 0.49],
        }],
    };
    let composition = Composition {
        nodes: vec![
            Node {
                name: "MediaIn1".to_string(),
                tool: Tool::MediaIn,
                input: None,
                foreground: None,
                effect_mask: None,
                detail_map: None,
                brightness_map: None,
                color_images: Default::default(),
                pass_through: false,
                locked: false,
                blend: None,
                blur_alpha: true,
                pre_divide_post_multiply: true,
                multiply_by_mask: false,
                mask_channel: None,
                mask_range: None,
                mask_clip: None,
                place: [0.0, 0.0],
                keys: Vec::new(),
                connect: None,
                connect_numbers: Vec::new(),
            },
            Node {
                name: "Tracker1".to_string(),
                tool: Tool::Tracker(Tracker {
                    patterns: vec![Pattern {
                        name: "Pattern 1".to_string(),
                        path: Some(motion_path),
                        ..Pattern::default()
                    }],
                    ..Tracker::default()
                }),
                input: Some("MediaIn1".to_string()),
                foreground: None,
                effect_mask: None,
                detail_map: None,
                brightness_map: None,
                color_images: Default::default(),
                pass_through: false,
                locked: false,
                blend: Some(0.9),
                blur_alpha: true,
                pre_divide_post_multiply: true,
                multiply_by_mask: false,
                mask_channel: Some(MaskChannel::Luminance),
                mask_range: Some([0.1, 0.9]),
                mask_clip: Some([true, true]),
                place: [1.0, 0.0],
                keys: vec![EffectKeys {
                    value: EffectValue::Strength,
                    keys: vec![keyframe],
                    y: Vec::new(),
                }],
                connect: None,
                connect_numbers: Vec::new(),
            },
            Node {
                name: "MediaOut1".to_string(),
                tool: Tool::MediaOut,
                input: Some("Tracker1".to_string()),
                foreground: None,
                effect_mask: None,
                detail_map: None,
                brightness_map: None,
                color_images: Default::default(),
                pass_through: false,
                locked: false,
                blend: None,
                blur_alpha: true,
                pre_divide_post_multiply: true,
                multiply_by_mask: false,
                mask_channel: None,
                mask_range: None,
                mask_clip: None,
                place: [2.0, 0.0],
                keys: Vec::new(),
                connect: None,
                connect_numbers: Vec::new(),
            },
        ],
        loop_play: false,
        ping_pong: true,
        start: 10,
    };

    let kept_effects = Effects {
        from: 0,
        list: vec![Kept::from(r#"{"OTIO_SCHEMA":"Effect.1","name":"Blur"}"#)],
        items: vec![KeptEffect {
            name: "Blur".to_string(),
            head_fade: 2.0,
            tail_fade_video: 3.0,
            tail_fade_audio: 0.0,
            has_tail_video_param: true,
            has_tail_audio_param: false,
            active_without_fades: true,
            fade_keeps_active: true,
            eq_on: false,
            eq_band: false,
            has_keys: true,
            without_fades_hash: [1, 2],
            stretches: vec![1.5],
        }],
        ops: vec![EffectOp::Stretch { ratio: 1.5 }],
    };

    let picture = Picture {
        position: Some([0.45, 0.52]),
        position_keys: vec![keyframe],
        zoom: Some([1.2, 1.2]),
        zoom_link: Some(false),
        rotation: Some(3.5),
        anchor: Some([0.4, 0.6]),
        pitch: Some(0.1),
        yaw: Some(-0.1),
        flip_horizontal: true,
        crop: Crop {
            left: 0.05,
            right: 0.05,
            top: 0.02,
            bottom: 0.02,
        },
        crop_softness: Some(12.0),
        scaling: ClipScaling::Crop,
        resize_filter: ClipResizeFilter::Bicubic,
        dynamic_zoom: Some(DynamicZoom {
            start: ZoomBox {
                center: [0.5, 0.5],
                size: 0.8,
            },
            end: ZoomBox {
                center: [0.55, 0.45],
                size: 1.0,
            },
            ease: Ease::EaseInOut,
        }),
        composite_mode: Some(CompositeMode::Screen),
        opacity: Some(0.85),
        effects: vec![Effect {
            on: true,
            kind: EffectKind::GaussianBlur(GaussianBlur {
                strength: Some(0.3),
                ..GaussianBlur::default()
            }),
            blend: Some(0.7),
            use_alpha: false,
            render_cache: true,
            mask: None,
            keys: vec![EffectKeys {
                value: EffectValue::Strength,
                keys: vec![keyframe],
                y: Vec::new(),
            }],
        }],
        composition: Some(composition),
        grade: Some(rich_grade.clone()),
        stabilization: Some(Stabilization {
            values: Stabilizing {
                mode: StabilizeMode::Similarity,
                camera_lock: false,
                zoom: true,
                cropping_ratio: Some(0.6),
                smooth: Some(0.4),
                strength: Some(0.8),
            },
            off: false,
            made: Some(Stabilized {
                with: Stabilizing::default(),
                first: 0,
                frames: Arc::new(vec![[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]]),
            }),
        }),
        rate: Some(fps_23976),
        input_sizing: Some(InputSizing {
            values: Sizing {
                zoom: 1.1,
                ..Sizing::default()
            },
            keys: vec![SizingKey {
                frame: 0,
                kind: GradeKeyKind::Static,
                start: 1,
                end: 1,
                values: Sizing::default(),
            }],
        }),
        pre_clip_grade: None,
        follow: Some(PathFollow::new(c_media, "Tracker1".to_string(), 1)),
        ..Picture::default()
    };

    let eq_band = EqBand {
        on: true,
        kind: EqKind::Bell,
        freq: 1000.0,
        gain: 2.5,
        q: 1.4,
    };
    let mut plugin_params = BTreeMap::new();
    plugin_params.insert(42_u32, 0.75);
    let audio_plugin = AudioPlugin {
        format: PluginFormat::Vst3,
        id: "com.example.comp".to_string(),
        name: "Example Comp".to_string(),
        on: true,
        params: plugin_params,
        state: Some("AQID".to_string()),
    };
    let clip_audio = ClipAudio {
        stream: 0,
        channels: vec![0, 1],
        gain_db: -3.5,
        gain_keys: vec![keyframe],
        muted: false,
        pan: -20.0,
        pan_on: true,
        pan_keys: vec![keyframe],
        equalizer: Some(Equalizer {
            on: true,
            bands: [eq_band; 6],
        }),
        plugins: vec![audio_plugin.clone()],
        effects: Some(kept_effects.clone()),
        fade_in: Some(SoundFade {
            frames: 12.5,
            x_level: -40.0,
            x_point: 35.0,
        }),
        fade_out: Some(SoundFade {
            frames: 10.0,
            x_level: -60.0,
            x_point: 50.0,
        }),
        elastic_wave: ElasticWave::Voice,
        ..ClipAudio::default()
    };

    let base_clip = |id, source, video| Clip {
        id,
        source,
        duration: 48,
        source_in: 10,
        phase: 0.25,
        video,
        audio: None,
        enabled: true,
        name: None,
        effects: None,
        picture: None,
        speed: None,
        retime: ClipRetime::Project,
        color: None,
        render_cache: ClipCache::Auto,
        link: None,
        linked_at: None,
        color_group: None,
        versions: None,
        takes: None,
        camera_raw: None,
        rendered: false,
        grade_modified: None,
        sound_channels: Vec::new(),
        markers: Vec::new(),
    };

    let mut hero_clip = base_clip(c_media, ClipSource::Media(m1_id), true);
    hero_clip.name = Some("Opening".to_string());
    hero_clip.effects = Some(kept_effects);
    hero_clip.picture = Some(Shared::new(picture));
    hero_clip.speed = Some(Speed {
        sections: Arc::from([
            Section {
                at: 0,
                from: 0.0,
                speed: 1.0,
                ease: Some([0.0, 4.0]),
            },
            Section {
                at: 24,
                from: 24.0,
                speed: 2.0,
                ease: None,
            },
        ]),
        skip: 3,
        effect: Some(Kept::from(
            r#"{"OTIO_SCHEMA":"LinearTimeWarp.1","time_scalar":2.0}"#,
        )),
    });
    hero_clip.retime = ClipRetime::AiFast;
    hero_clip.color = Some("orange".to_string());
    hero_clip.render_cache = ClipCache::On;
    hero_clip.link = Some(1);
    hero_clip.linked_at = Some(0);
    hero_clip.color_group = Some(cg1_id);
    hero_clip.versions = Some(GradeVersions {
        local: vec![
            GradeVersion {
                name: "V1".to_string(),
                grade: None,
                render_disabled: false,
                flat_pass: false,
            },
            GradeVersion {
                name: "V2".to_string(),
                grade: Some(Grade::usual(frame)),
                render_disabled: true,
                flat_pass: true,
            },
        ],
        current: 1,
        remote: false,
    });
    hero_clip.takes = Some(Takes {
        list: vec![
            Take { source: None },
            Take {
                source: Some(TakeSource {
                    media: Some(m2_id),
                    compound: None,
                    source_in: 5,
                    phase: 0.0,
                    duration: 30,
                    adjustment: false,
                    angle: None,
                }),
            },
        ],
        current: 1,
        ripple: true,
        length: 48,
        out: 58,
        shown: 48,
    });
    hero_clip.camera_raw = Some(ClipCameraRaw {
        decode_quality: ClipDecodeQuality::Half,
        decode_using: ClipDecodeUsing::Clip,
        cinema_dng: None,
        blackmagic_raw: Some(BrawSettings::default()),
    });
    hero_clip.rendered = true;
    hero_clip.grade_modified = Some(1_700_000_000_000);
    hero_clip.markers = vec![sample_marker(mk_clip, 12)];

    let mut audio_clip = base_clip(c_audio, ClipSource::Media(m2_id), false);
    audio_clip.audio = Some(clip_audio.clone());
    audio_clip.sound_channels = vec![0];

    let mut layer_clip = base_clip(c_layer, ClipSource::Media(m2_id), false);
    layer_clip.audio = Some(clip_audio);

    let title_clip = base_clip(
        c_title,
        ClipSource::Title(Box::new(Title {
            text: "<b>Hello</b> World".to_string(),
            position: Some([0.5, 0.5]),
            ..Title::default()
        })),
        true,
    );
    let gen_clip = base_clip(
        c_gen,
        ClipSource::Generator(Generator::SolidColor {
            color: [16, 128, 240],
        }),
        true,
    );
    let carried_clip = base_clip(
        c_carried,
        ClipSource::Generator(Generator::Carried {
            name: "Foreign Title".to_string(),
            offline: false,
            reference: Some(Kept::from(r#"{"OTIO_SCHEMA":"GeneratorReference.1"}"#)),
        }),
        true,
    );
    let cmp_clip = base_clip(
        c_cmp,
        ClipSource::Timeline {
            id: cmp_id,
            angle: None,
        },
        true,
    );
    let mc_clip = base_clip(
        c_mc,
        ClipSource::Timeline {
            id: mc_id,
            angle: Some(1),
        },
        true,
    );
    let adj_clip = base_clip(c_adj, ClipSource::Adjustment, true);
    let off_clip = base_clip(c_off, ClipSource::Offline, true);

    let mut v1_transitions = Transitions::default();
    v1_transitions.push(Transition {
        id: x_pic,
        from: Some(c_media),
        to: Some(c_title),
        before: 6,
        after: 6,
        kind: TransitionKind::Picture(PictureTransition::DipToColor { color: [0, 0, 0] }),
        name: "Dip".to_string(),
        kept_otio: None,
    });
    v1_transitions.push(Transition {
        id: x_kept,
        from: Some(c_title),
        to: Some(c_gen),
        before: 4,
        after: 4,
        kind: TransitionKind::Other,
        name: "StarWipe".to_string(),
        kept_otio: Some(Kept::from(r#"{"OTIO_SCHEMA":"Transition.1"}"#)),
    });

    let mut a1_transitions = Transitions::default();
    a1_transitions.push(Transition {
        id: x_aud,
        from: Some(c_audio),
        to: None,
        before: 8,
        after: 0,
        kind: TransitionKind::Audio(AudioTransition::CrossFade {
            curve: FadeGain::Plus3Db,
            fade_in: Some(FadeGain::ZeroDb),
            fade_out: Some(FadeGain::Minus3Db),
        }),
        name: "Cross Fade".to_string(),
        kept_otio: None,
    });

    let bare_track = |id, kind| Track {
        id,
        kind,
        clips: SharedVec::new(),
        layers: Vec::new(),
        locked: false,
        muted: false,
        solo: false,
        solo_safe: false,
        volume_db: 0.0,
        voice_isolation: None,
        dialogue_leveler: None,
        duck: None,
        inserts: Vec::new(),
        effects_in: true,
        effects_order: EffectsOrder::FxDyEq,
        trim_db: 0.0,
        polarity: false,
        equalizer: None,
        dynamics: None,
        pan: 0.0,
        pan_on: true,
        video_enabled: kind == TrackKind::Video,
        format: TrackFormat::Stereo,
        outputs: vec![b1],
        sends: Vec::new(),
        vca: None,
        automation: Automation::default(),
        automation_armed: false,
        name: None,
        sync_lock: true,
        auto_select: true,
        color: None,
        position_lock: false,
        transitions: Transitions::default(),
        render_cache: true,
        monitor: false,
        adc: true,
    };

    let mut v1 = bare_track(tr_v1, TrackKind::Video);
    v1.clips = vec![
        Timed {
            start: 0,
            clip: hero_clip,
        },
        Timed {
            start: 48,
            clip: title_clip,
        },
        Timed {
            start: 96,
            clip: gen_clip,
        },
        Timed {
            start: 144,
            clip: carried_clip,
        },
        Timed {
            start: 192,
            clip: cmp_clip,
        },
        Timed {
            start: 240,
            clip: mc_clip,
        },
        Timed {
            start: 288,
            clip: adj_clip,
        },
        Timed {
            start: 336,
            clip: off_clip,
        },
    ]
    .into();
    v1.name = Some("Main Video".to_string());
    v1.color = Some("blue".to_string());
    v1.transitions = v1_transitions;

    let mut a1 = bare_track(tr_a1, TrackKind::Audio);
    a1.clips = vec![Timed {
        start: 0,
        clip: audio_clip,
    }]
    .into();
    a1.layers = vec![
        vec![Timed {
            start: 12,
            clip: layer_clip,
        }]
        .into(),
    ];
    a1.volume_db = -2.0;
    a1.solo_safe = true;
    a1.duck = Some(Duck::new(vec![tr_a2]));
    let mut dyn1 = vidcut_project::dynamics::first::<BusOrTrack>();
    dyn1.makeup_db = 2.0;
    dyn1.sidechain.on = true;
    dyn1.sidechain.source = Some(BusOrTrack::Track(tr_a2));
    a1.dynamics = Some(dyn1);
    a1.equalizer = Some(TrackEqualizer {
        on: true,
        r#type: EqType::Fire,
        bands: [eq_band; 6],
        hi_pass_slope: 12,
        lo_pass_slope: 24,
        gain_db: 1.5,
    });
    a1.inserts = vec![Insert::Plugin(audio_plugin)];
    a1.effects_order = EffectsOrder::DyEqFx;
    a1.trim_db = 1.0;
    a1.polarity = true;
    a1.pan = 15.0;
    a1.format = TrackFormat::FiveOne;
    a1.outputs = vec![b2];
    a1.sends = vec![BusSend::new(b1)];
    a1.vca = Some(vca1);
    a1.automation = Automation {
        fader: vec![AutoPoint {
            frame: 0,
            value: -2.0,
        }],
        pan: vec![AutoPoint {
            frame: 10,
            value: 5.0,
        }],
        mute: vec![AutoPoint {
            frame: 20,
            value: 0.0,
        }],
    };
    a1.automation_armed = true;
    a1.name = Some("Dialogue".to_string());
    a1.monitor = true;
    a1.adc = false;
    a1.transitions = a1_transitions;

    let mut a2 = bare_track(tr_a2, TrackKind::Audio);
    a2.name = Some("Music".to_string());

    let mut t1_tracks = Tracks::default();
    t1_tracks.push(v1);
    t1_tracks.push(a1);
    t1_tracks.push(a2);

    let sub_track = SubtitleTrack {
        id: st_1,
        name: Some("English".to_string()),
        language: Some("en".to_string()),
        shown: true,
        destination: true,
        locked: false,
        style: SubtitleStyle {
            font: Some("Geist".to_string()),
            size: Some(0.05),
            color: Some("#ffffff".to_string()),
            outline: Some(SubtitleOutline {
                color: Some("#000000".to_string()),
                size: Some(2.0),
                outside: Some(true),
            }),
            background: Some(SubtitleBackground {
                color: "#111111".to_string(),
                opacity: Some(0.6),
                off: None,
            }),
            align: Some(SubtitleAlign::Center),
            ..SubtitleStyle::default()
        },
        cues: vec![Cue {
            id: q1_id,
            start: 0,
            duration: 60,
            text: "<b>Hello</b> <font color=\"#ffd400\">world</font>".to_string(),
            place: Place::Bottom,
            words: vec![CueWord {
                at: Some(0),
                style: Some(SubtitleStyle {
                    bold: Some(true),
                    ..SubtitleStyle::default()
                }),
            }],
            speaker: Some("Speaker 1".to_string()),
            color: Some("#00ff00".to_string()),
            style: None,
            picture: Some(Shared::new(Picture {
                opacity: Some(0.95),
                ..Picture::default()
            })),
        }]
        .into(),
    };

    let t1 = Timeline {
        id: t1_id,
        name: "Main Edit".to_string(),
        bin: "Timelines".to_string(),
        own: Some(Canvas {
            width: 1920,
            height: 1080,
            timeline_colors: TimelineColors::Sdr,
            output_colors: OutputColors::Sdr,
            scaling: Scaling::Fit,
            resize_filter: ResizeFilter::Sharper,
        }),
        grade: Some(rich_grade.clone()),
        render: RenderRange::InOut,
        clip_filter: ClipFilter::Graded,
        buses: Some(vec![
            Bus::new(b1, TrackFormat::Stereo),
            Bus::new(b2, TrackFormat::FiveOne),
        ]),
        monitor: Some(BusOrTrack::Bus(b2)),
        vcas: vec![Vca::new(vca1)],
        automation: true,
        nested_end: Some(400),
        offline_ref: Some(OfflineRef {
            media: m1_id,
            offset: 2,
            offset_locked: true,
        }),
        sheet: Sheet {
            fps: fps_2997,
            drop_frame: true,
            start_tc: 108_000,
            tracks: t1_tracks,
            marks: Marks {
                mark_in: Some(0),
                mark_out: Some(384),
                audio: None,
            },
            markers: vec![sample_marker(mk_tl, 48)].into(),
        },
        subtitles: vec![sub_track].into(),
    };

    let mut t2_tracks = Tracks::default();
    let mut t2_v1 = bare_track(next_id.alloc_track(), TrackKind::Video);
    t2_v1.clips = vec![Timed {
        start: 0,
        clip: base_clip(c_sub_media, ClipSource::Media(m1_id), true),
    }]
    .into();
    t2_tracks.push(t2_v1);
    let t2 = Timeline {
        id: t2_id,
        name: "Alt Cut".to_string(),
        bin: String::new(),
        own: None,
        grade: None,
        render: RenderRange::Entire,
        clip_filter: ClipFilter::All,
        buses: None,
        monitor: None,
        vcas: Vec::new(),
        automation: false,
        nested_end: None,
        offline_ref: None,
        sheet: Sheet::new(fps_23976, false, 0, t2_tracks),
        subtitles: Subtitles::default(),
    };

    let mut cmp_tracks = Tracks::default();
    cmp_tracks.push(bare_track(tr_cv1, TrackKind::Video));
    let compound = Compound {
        id: cmp_id,
        name: "Intro Compound".to_string(),
        bin: "Compounds".to_string(),
        removed: false,
        sequence_id: "seq-cmp-1".to_string(),
        frames: 96,
        sheet: Sheet::new(fps_23976, false, 0, cmp_tracks),
        kept_otio: Some(Kept::from(r#"{"OTIO_SCHEMA":"Stack.1","name":"Intro"}"#)),
        kept: Some(KeptCompound {
            has_clips: true,
            is_timeline: false,
            sequence_ids: vec!["seq-cmp-1".to_string()],
        }),
        multicam: false,
        multicam_audio: MulticamAudio::Source,
    };

    let mut mc_tracks = Tracks::default();
    let mut mc_v1 = bare_track(tr_mv1, TrackKind::Video);
    mc_v1.clips = vec![Timed {
        start: 0,
        clip: base_clip(c_mc_v, ClipSource::Media(m1_id), true),
    }]
    .into();
    let mut mc_a1 = bare_track(tr_ma1, TrackKind::Audio);
    mc_a1.clips = vec![Timed {
        start: 0,
        clip: base_clip(c_mc_a, ClipSource::Media(m2_id), false),
    }]
    .into();
    mc_tracks.push(mc_v1);
    mc_tracks.push(mc_a1);
    let multicam = Compound {
        id: mc_id,
        name: "Cam Multicam".to_string(),
        bin: "Multicam".to_string(),
        removed: false,
        sequence_id: "seq-mc-1".to_string(),
        frames: 120,
        sheet: Sheet::new(fps_23976, false, 0, mc_tracks),
        kept_otio: Some(Kept::from(r#"{"OTIO_SCHEMA":"Stack.1","name":"MC"}"#)),
        kept: Some(KeptCompound {
            has_clips: true,
            is_timeline: true,
            sequence_ids: vec!["seq-mc-1".to_string()],
        }),
        multicam: true,
        multicam_audio: MulticamAudio::Adaptive,
    };

    let mut sp_names = BTreeMap::new();
    sp_names.insert("s1".to_string(), "Alice".to_string());
    let mut sp_links = BTreeMap::new();
    sp_links.insert("m2/0/0".to_string(), "s1".to_string());
    let mut sp_colors = BTreeMap::new();
    sp_colors.insert("s1".to_string(), "#ffaa00".to_string());
    let speakers = Speakers {
        names: sp_names,
        links: sp_links,
        assigned: vec![Assigned {
            media: m2_id,
            stream: 0,
            start: 0.0,
            end: 2.0,
            person: "s1".to_string(),
        }],
        colors: sp_colors,
    };

    let grab = Copied::new(
        Grab {
            frame: 12,
            layers: 2,
            source: StillSource {
                first: 0,
                last: 47,
                at: 12,
                origin: 3600.0,
            },
            grade: Some(rich_grade),
            timeline_grade: Some(Grade::usual(frame)),
            timeline_mode: true,
        },
        fps_2997,
    );
    let still = Still {
        id: s1_id,
        album: a1_id,
        clip: Some(c_media),
        timeline: Some(t1_id),
        track: 1,
        shot: 1,
        grab: grab.clone(),
        label: "Hero".to_string(),
        picture: "s1.exr".to_string(),
        imported: false,
    };

    let project = Project {
        rev: 42,
        edited: Some(1_700_000_000_123),
        settings,
        media,
        draft: Draft::default(),
        compounds: vec![compound, multicam].into(),
        compound_path: vec![OpenCompound {
            compound: cmp_id,
            target: CompoundTarget::Clip { clip: c_cmp },
        }],
        tape_marks: TapeMarks {
            mark_in: Some(0),
            mark_out: Some(100),
            order: vec![m1_id, m2_id],
        },
        timelines: vec![t1, t2].into(),
        recent: vec![t1_id, t2_id],
        next_id,
        bins: vec![
            "Compounds".to_string(),
            "Dailies/Day 1".to_string(),
            "Multicam".to_string(),
            "Timelines".to_string(),
        ],
        groups: vec![SyncGroup {
            id: g1_id,
            name: "Scene 1".to_string(),
            bin: "Dailies/Day 1".to_string(),
            start: 86_400,
            rows: vec![GroupRow {
                camera: Some("A".to_string()),
                locked: true,
                clips: vec![GroupClip {
                    media: m1_id,
                    at: 86_400,
                    hidden: 0,
                    head: 2,
                    tail: 4,
                }],
            }],
            dropped: vec![m2_id],
        }]
        .into(),
        speakers,
        queue: vec![RenderJob {
            id: job_id,
            name: Some("Master".to_string()),
            timeline: t1_id,
            export: ExportParams {
                output: PathBuf::from("out/master.mp4"),
                preset: Some("h264-master".to_string()),
                settings: Some(ExportSettings {
                    container: vidcut_project::export::Container::Mp4,
                    video: None,
                    audio: None,
                    declick: true,
                    render_speed: None,
                }),
                set: vec![
                    ExportOverride::VideoBitrate(Some(20_000_000)),
                    ExportOverride::AudioLoudness(Some(-14.0)),
                    ExportOverride::Declick(true),
                ],
                ..ExportParams::default()
            },
            status: Some(RenderStatus::Completed { seconds: 12.5 }),
        }]
        .into(),
        stills: vec![still].into(),
        shared_nodes: vec![SharedNode {
            number: sh1_num,
            node: Copied::new(shared_node_data, fps_2997),
        }]
        .into(),
        albums: vec![Album {
            id: a1_id,
            name: "Stills 1".to_string(),
        }]
        .into(),
        color_groups: vec![ColorGroup {
            id: cg1_id,
            name: "Hero Group".to_string(),
            pre: Some(Copied::new(Grade::usual(frame), fps_2997)),
            post: Some(Copied::new(Grade::usual(frame), fps_2997)),
            versions: Some(GroupVersions {
                list: vec![GroupVersion {
                    name: "Default".to_string(),
                    pre: None,
                    post: None,
                }],
                current: 1,
            }),
        }]
        .into(),
        memories: vec![Memory {
            slot: 'A',
            clip: Some(c_media),
            timeline: Some(t1_id),
            grab,
            picture: "m_a.exr".to_string(),
        }]
        .into(),
    };

    let pg_delta = PowerGradesDelta {
        albums: vec![(
            pg_album,
            None,
            Some(Album {
                id: pg_album,
                name: "PG 1".to_string(),
            }),
        )],
        stills: vec![(pg_still, Some(project.stills[0].clone()), None)],
    };

    let mark = crate::steps::Mark {
        step: 7,
        name: "Cut 1".to_string(),
        time: Some(1_700_000_000_000),
    };

    let flat_req = Request::from_parts(
        "grade.window.set",
        Some(serde_json::json!({
            "clip": "c1",
            "layer": 2,
            "node": 1,
            "window": 0,
            "size": 0.4,
            "follow": null
        })),
    )
    .unwrap();
    let step = crate::steps::Step {
        label: "Adjust window".to_string(),
        id: Some(9),
        kind: Some("grade.window.set".to_string()),
        by: Some(Client::new(ClientKind::Cli, Some("script".to_string()))),
        time: Some(1_700_000_000_500),
        opened: Some(1_700_000_000_000),
        restored: None,
        clips: vec![c_media],
        spans: vec![
            crate::steps::Span {
                track: Some(AnyTrackId::Track(tr_v1)),
                from: 0,
                to: 48,
            },
            crate::steps::Span {
                track: Some(AnyTrackId::Subtitle(st_1)),
                from: 0,
                to: 60,
            },
        ],
        parts: vec!["grade".to_string()],
        request: Some(crate::steps::Call(flat_req)),
        playhead: Some([12, 24]),
    };

    (project, pg_delta, mark, step)
}

#[test]
fn msgpack_round_trips_sample_project() {
    use vidcut_project::model::{
        AngleChoice, AngleStep, EffectParam, EffectValue, KeyParam, KeyValue, PowerGradesDelta,
        Project,
    };

    let (project, pg_delta, mark, step) = sample_project_and_extras();

    let proj_bytes = rmp_serde::to_vec_named(&project).expect("encode project");
    let proj_back: Project = rmp_serde::from_slice(&proj_bytes).expect("decode project");
    assert_eq!(proj_back, project);

    for angle in [
        AngleChoice::Number(2),
        AngleChoice::Step(AngleStep::Next),
        AngleChoice::Step(AngleStep::Previous),
    ] {
        let bytes = rmp_serde::to_vec_named(&angle).expect("encode angle");
        let back: AngleChoice = rmp_serde::from_slice(&bytes).expect("decode angle");
        assert_eq!(back, angle);
    }

    for (param, value) in [
        (
            KeyParam::Effect(EffectParam {
                effect: 0,
                value: EffectValue::Strength,
            }),
            KeyValue::Scalar(0.5),
        ),
        (KeyParam::Position, KeyValue::Pair([0.25, 0.75])),
    ] {
        let sample = (param, value);
        let bytes = rmp_serde::to_vec_named(&sample).expect("encode key");
        let back: (KeyParam, KeyValue) = rmp_serde::from_slice(&bytes).expect("decode key");
        assert_eq!(back, sample);
    }

    let pg_bytes = rmp_serde::to_vec_named(&pg_delta).expect("encode pg delta");
    let pg_back: PowerGradesDelta = rmp_serde::from_slice(&pg_bytes).expect("decode pg delta");
    assert_eq!(pg_back, pg_delta);

    let mark_bytes = rmp_serde::to_vec_named(&mark).expect("encode mark");
    let mark_back: crate::steps::Mark = rmp_serde::from_slice(&mark_bytes).expect("decode mark");
    assert_eq!(mark_back, mark);

    let step_bytes = rmp_serde::to_vec_named(&step).expect("encode step");
    let step_back: crate::steps::Step = rmp_serde::from_slice(&step_bytes).expect("decode step");
    assert_eq!(step_back, step);
}
