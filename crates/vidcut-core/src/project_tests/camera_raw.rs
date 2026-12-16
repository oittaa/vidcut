use vidcut_project::camera_raw::*;
use vidcut_project::model::MediaId;

fn sample_dng_info() -> RawInfo {
    RawInfo {
        format: RawFormat::CinemaDng,
        camera: Some("TestCam".into()),
        color_science: Some(RawColorScience::Gen4),
        color_space: Some("Rec. 709".into()),
        gamma: Some("Rec. 709".into()),
        iso: Some(800),
        iso_list: Vec::new(),
        exposure: 0.5,
        color_temp: 5200.0,
        tint: 8.0,
        sidecar: false,
        dng_default: None,
        braw_default: None,
    }
}

fn req(method: &str, params: serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "method": method, "params": params })
}

#[test]
fn raw_set_reset_and_undo_update_render_plan_and_force_full_res() {
    use crate::test_support::{Fixture, media_info};

    let mut info = media_info(
        2.0,
        vidcut_project::time::Rational::new(24, 1).unwrap(),
        false,
    );
    info.video.as_mut().unwrap().raw = Some(sample_dng_info());
    let mut f = Fixture::new(&[]);
    f.env = f.env.with("/shoot/A001.dng", info);
    f.ok(req(
        "media.add",
        serde_json::json!({ "paths": ["/shoot/A001.dng"] }),
    ));
    let clip = f.append("m1", 0, 24);

    f.ok(req(
        "raw.set",
        serde_json::json!({
            "clips": [clip],
            "decode_quality": "quarter",
            "decode_using": "clip",
            "cinema_dng": { "exposure": 1.25 }
        }),
    ));
    let got = f
        .ok(req("raw.get", serde_json::json!({ "clip": clip })))
        .result;
    assert_eq!(got["resolved"]["decode_quality"], "quarter");
    assert_eq!(got["resolved"]["params"]["exposure"], 1.25);

    let mut plan = vidcut_plan::render::flatten(f.editor.project(), &f.sheet(), 0, 24).unwrap();
    let vidcut_plan::render::VideoPiece::Source { camera_raw, .. } = &plan.video[0] else {
        panic!("expected Source");
    };
    assert_eq!(
        camera_raw.as_ref().unwrap().decode_quality,
        RawDecodeQuality::Quarter
    );
    plan.force_highest_raw_quality();
    let vidcut_plan::render::VideoPiece::Source { camera_raw, .. } = &plan.video[0] else {
        panic!("expected Source");
    };
    assert_eq!(
        camera_raw.as_ref().unwrap().decode_quality,
        RawDecodeQuality::Full
    );

    f.ok(req("history.undo", serde_json::json!({})));
    let undone = f
        .ok(req("raw.get", serde_json::json!({ "clip": clip })))
        .result;
    assert_eq!(undone["resolved"]["decode_quality"], "full");
    assert_eq!(undone["resolved"]["params"]["exposure"], 0.5);
}

#[test]
fn raw_sidecar_saves_and_reloads_braw_settings() {
    use crate::test_support::{Fixture, media_info};

    let dir = tempfile::tempdir().unwrap();
    let clip_path = dir.path().join("A001.braw");
    let mut info = media_info(
        2.0,
        vidcut_project::time::Rational::new(24, 1).unwrap(),
        false,
    );
    info.video.as_mut().unwrap().raw = Some(RawInfo {
        format: RawFormat::BlackmagicRaw,
        camera: Some("Pocket 6K".into()),
        color_science: Some(RawColorScience::Gen5),
        color_space: Some("Blackmagic Design".into()),
        gamma: Some("Blackmagic Design Film".into()),
        iso: Some(800),
        iso_list: vec![400, 800, 1600],
        exposure: 0.0,
        color_temp: 5600.0,
        tint: 10.0,
        sidecar: false,
        dng_default: None,
        braw_default: None,
    });
    let mut f = Fixture::new(&[]);
    f.env = f.env.with(clip_path.to_str().unwrap(), info);
    f.ok(req(
        "media.add",
        serde_json::json!({ "paths": [clip_path] }),
    ));
    let clip = f.append("m1", 0, 24);

    f.ok(req(
        "raw.set",
        serde_json::json!({
            "clips": [clip],
            "decode_using": "clip",
            "blackmagic_raw": { "exposure": 1.5, "iso": 1600, "white_balance": "custom", "color_temp": 4400.0, "tint": -6.0 }
        }),
    ));
    f.ok(req(
        "raw.sidecar",
        serde_json::json!({ "clip": clip, "action": "save" }),
    ));
    assert!(sidecar_path(&clip_path).is_file());
    let saved_raw = f
        .editor
        .project()
        .media(MediaId::new(1))
        .unwrap()
        .info
        .video
        .as_ref()
        .unwrap()
        .raw
        .as_ref()
        .unwrap();
    assert_eq!(saved_raw.exposure, 1.5);
    assert_eq!(saved_raw.iso, Some(1600));
    assert_eq!(saved_raw.color_temp, 4400.0);
    assert_eq!(saved_raw.tint, -6.0);

    f.ok(req("raw.reset", serde_json::json!({ "clips": [clip] })));
    let reloaded = f
        .ok(req(
            "raw.sidecar",
            serde_json::json!({ "clip": clip, "action": "reload" }),
        ))
        .result;
    assert_eq!(reloaded["settings"]["exposure"], 1.5);
    assert_eq!(reloaded["settings"]["iso"], 1600);
    assert_eq!(reloaded["settings"]["color_temp"], 4400.0);
}

#[test]
fn grade_clear_camera_raw_palette_resets_clip_override() {
    use crate::test_support::{Fixture, media_info};

    let mut info = media_info(
        2.0,
        vidcut_project::time::Rational::new(24, 1).unwrap(),
        false,
    );
    info.video.as_mut().unwrap().raw = Some(sample_dng_info());
    let mut f = Fixture::new(&[]);
    f.env = f.env.with("/shoot/A002.dng", info);
    f.ok(req(
        "media.add",
        serde_json::json!({ "paths": ["/shoot/A002.dng"] }),
    ));
    let clip = f.append("m1", 0, 24);
    f.ok(req(
        "raw.set",
        serde_json::json!({
            "clips": [clip],
            "decode_using": "clip",
            "cinema_dng": { "exposure": -1.5 }
        }),
    ));
    f.ok(req(
        "grade.clear",
        serde_json::json!({ "clips": [clip], "palette": "camera_raw" }),
    ));
    let got = f
        .ok(req("raw.get", serde_json::json!({ "clip": clip })))
        .result;
    assert!(got["raw"].is_null());
}
