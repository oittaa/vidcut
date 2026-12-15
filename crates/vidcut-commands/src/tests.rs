use std::path::PathBuf;

use vidcut_project::preferences::GuidesPatch;

use crate::protocol::method_params;
use crate::*;

#[test]
fn an_unknown_method_names_the_method() {
    let e = Request::from_parts("no.such", None).unwrap_err();
    assert_eq!(e, "unknown method \"no.such\"; see `vidcut schema`");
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
        Request::Window(WindowCommand::GuiShow {
            panel: GuiPanel::Keyframes,
            track: None,
            insert: None,
            clip: None,
            plugin: None,
            native: None,
        })
    );
}

#[test]
fn a_bad_panel_is_invalid_params() {
    let e =
        Request::from_parts("gui.show", Some(serde_json::json!({ "panel": "log" }))).unwrap_err();
    assert!(
        e.starts_with("invalid params for gui.show: unknown variant `log`, expected "),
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
            e,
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
        e,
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
        e,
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
        Request::Window(WindowCommand::ViewerSet {
            mode: None,
            display: Some(TimecodeDisplay::Timer1),
            reset_timer1: false,
            paste: None,
            angle: None,
            alone: None,
            multicam: None,
            tracks: None,
            multicam_grid: None,
            multicam_page: None,
        })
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
            framing: Some(vidcut_project::preferences::Framing::Social9_16),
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
            Request::Window(WindowCommand::GuiTimeline(opts)) => {
                assert_eq!(opts.viewer_background, Some(expected))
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

#[test]
fn one_or_many_direct_deserializer_and_selection_all() {
    let one = Request::from_parts(
        "clip.set",
        Some(serde_json::json!({ "clips": "c1", "enabled": false })),
    )
    .unwrap();
    match &one {
        Request::Edit(EditCommand::ClipSet { clips, .. }) => {
            assert_eq!(clips.as_slice(), &["c1"]);
        }
        other => panic!("unexpected: {other:?}"),
    }
    let many = Request::from_parts(
        "clip.set",
        Some(serde_json::json!({ "clips": ["c1", "c2"], "enabled": true })),
    )
    .unwrap();
    match &many {
        Request::Edit(EditCommand::ClipSet { clips, .. }) => {
            assert_eq!(clips.as_slice(), &["c1", "c2"]);
        }
        other => panic!("unexpected: {other:?}"),
    }
    let at_one: OneOrMany<vidcut_project::time::TimeSpec> =
        serde_json::from_str("\"10f\"").unwrap();
    let at_num: OneOrMany<vidcut_project::time::TimeSpec> = serde_json::from_str("25").unwrap();
    assert_eq!(at_one.as_slice().len(), 1);
    assert_eq!(at_num.as_slice().len(), 1);

    let sel =
        Request::from_parts("selection.set", Some(serde_json::json!({ "all": true }))).unwrap();
    assert!(matches!(
        sel,
        Request::Timeline(TimelineCommand::SelectionSet { all: true, .. })
    ));
}

#[test]
fn changes_and_one_or_many_share_backing_and_match_schema() {
    use vidcut_project::shared::SharedVec;

    let mut changes = Changes {
        created: SharedVec::from_vec(vec!["c1".into()]),
        modified: SharedVec::from_vec(vec!["c2".into()]),
        deleted: SharedVec::new(),
    };
    let cloned = changes.clone();
    assert!(SharedVec::ptr_eq(&changes.created, &cloned.created));
    assert!(SharedVec::ptr_eq(&changes.modified, &cloned.modified));

    let raw = serde_json::to_string(&changes).unwrap();
    assert_eq!(raw, r#"{"created":["c1"],"modified":["c2"]}"#);
    let back: Changes = serde_json::from_str(&raw).unwrap();
    assert_eq!(back, changes);

    changes.created.clear();
    changes.modified.clear();
    assert!(changes.is_empty());

    let many: OneOrMany<String> = serde_json::from_str(r#"["a","b"]"#).unwrap();
    assert_eq!(many.as_slice(), &["a", "b"]);
    assert_eq!(serde_json::to_string(&many).unwrap(), r#"["a","b"]"#);
    let changes_schema = serde_json::to_value(schemars::schema_for!(Changes)).unwrap();
    assert!(changes_schema["properties"]["created"].is_object());
}
