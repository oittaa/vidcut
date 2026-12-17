use std::path::{Path, PathBuf};

use serde_json::json;

use crate::test_support::Fixture;
use vidcut_plan::render::{VideoPiece, flatten};

fn req(method: &str, params: serde_json::Value) -> serde_json::Value {
    json!({ "method": method, "params": params })
}

fn proxy_path(id: &str) -> PathBuf {
    Path::new("/proxies").join(format!("{id}-960x540.mkv"))
}

#[test]
fn use_proxies_does_not_change_the_export_plan() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.ok(req("proxy.generate", json!({"media": "m1"})));
    f.ok(req("project.set", json!({"use_proxies": true})));
    f.append("m1", 0, 25);
    let plan = flatten(f.editor.project(), &f.sheet(), 0, 25).unwrap();
    match &plan.video[0] {
        VideoPiece::Source {
            path,
            origin,
            source_frame,
            image,
            ..
        } => {
            assert_eq!(**path, *PathBuf::from("/media/1.mp4"));
            assert_eq!(*origin, 0.0);
            assert_eq!(*source_frame, 0);
            assert!(image.is_none());
        }
        other => panic!("video piece {other:?}"),
    }
    let heard = plan.audio[0][0].file().expect("a file");
    assert_eq!(&*heard.path, &PathBuf::from("/media/1.mp4"));
}

#[test]
fn dry_run_reports_the_path_without_saving_it() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let rev = f.editor.project().rev;
    let r = f.ok(json!({
        "method": "proxy.generate",
        "dry_run": true,
        "params": { "media": "m1" }
    }));
    assert!(r.dry_run);
    assert_eq!(r.result["proxies"][0]["path"], json!(proxy_path("m1")));
    assert_eq!(f.editor.project().rev, rev);
    assert!(
        f.editor
            .project()
            .media
            .iter()
            .next()
            .unwrap()
            .proxy
            .is_none()
    );
}

#[test]
fn proxy_size_keeps_aspect_and_does_not_enlarge() {
    use vidcut_project::model::proxy_size;
    assert_eq!(proxy_size(1920, 1080, 960), (960, 540));
    assert_eq!(proxy_size(320, 180, 960), (320, 180));
    assert_eq!(proxy_size(1080, 1920, 960), (540, 960));
}

#[test]
fn automatic_proxies_make_a_lost_one_again() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.env.proxy_rules.larger_than = [1, 1];
    f.ok(req("proxy.generate", json!({"media": "m1"})));
    f.env.lost_proxies.insert(proxy_path("m1"));
    let r = f.ok(req("proxy.generate", json!({"auto": true})));
    assert_eq!(r.result["proxies"][0]["media"], json!("m1"));
}

#[test]
fn automatic_proxies_leave_one_that_is_there() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.env.proxy_rules.larger_than = [1, 1];
    f.ok(req("proxy.generate", json!({"media": "m1"})));
    let r = f.ok(req("proxy.generate", json!({"auto": true})));
    assert_eq!(r.result["proxies"], json!([]));
}

#[test]
fn a_lost_proxy_is_marked_missing() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.ok(req("proxy.generate", json!({"media": "m1"})));
    f.env.lost_proxies.insert(proxy_path("m1"));
    let r = f.ok(req("media.get", json!({"media": "m1"})));
    assert_eq!(r.result["proxy"]["missing"], json!(true));
}

#[test]
fn a_lost_proxy_is_made_again_at_its_own_size() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.env.proxy_rules.larger_than = [1, 1];
    f.ok(req("proxy.generate", json!({"media": "m1", "width": 640})));
    f.env
        .lost_proxies
        .insert(Path::new("/proxies").join("m1-640x360.mkv"));
    let r = f.ok(req("proxy.generate", json!({"auto": true})));
    assert_eq!(r.result["proxies"][0]["width"], json!(640));
}

#[test]
fn use_proxies_replaces_video_even_when_project_use_proxies_is_off() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.ok(req("proxy.generate", json!({"media": "m1"})));
    f.append("m1", 0, 25);
    let mut plan = flatten(f.editor.project(), &f.sheet(), 0, 25).unwrap();
    let used = vidcut_plan::preview::use_proxies(
        &mut plan,
        f.editor.project(),
        Path::new("/proxies"),
        |_| true,
        |_, _| false,
    );
    assert_eq!(
        used,
        vec![f.editor.project().media.iter().next().unwrap().id]
    );
    match &plan.video[0] {
        VideoPiece::Source {
            path,
            image,
            color_space,
            ..
        } => {
            assert_eq!(**path, *proxy_path("m1"));
            assert!(image.is_none());
            assert_eq!(*color_space, vidcut_project::model::ColorSpace::Tagged);
        }
        other => panic!("video piece {other:?}"),
    }
    let heard = plan.audio[0][0].file().expect("a file");
    assert_eq!(&*heard.path, &PathBuf::from("/media/1.mp4"));
}

#[test]
fn use_proxies_keeps_original_when_proxy_file_is_missing() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.ok(req("proxy.generate", json!({"media": "m1"})));
    f.append("m1", 0, 25);
    let mut plan = flatten(f.editor.project(), &f.sheet(), 0, 25).unwrap();
    let used = vidcut_plan::preview::use_proxies(
        &mut plan,
        f.editor.project(),
        Path::new("/proxies"),
        |_| false,
        |_, _| false,
    );
    assert!(used.is_empty());
    match &plan.video[0] {
        VideoPiece::Source { path, .. } => assert_eq!(**path, *PathBuf::from("/media/1.mp4")),
        other => panic!("video piece {other:?}"),
    }
}

#[test]
fn use_proxies_skips_stale_proxy() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.ok(req("proxy.generate", json!({"media": "m1"})));
    f.append("m1", 0, 25);
    let mut p = f.editor.project().clone();
    let m1 = p.media.iter().next().unwrap().id;
    p.media.get_mut(m1).unwrap().size += 1;
    let mut plan = flatten(&p, &p.open_sheet(), 0, 25).unwrap();
    let used = vidcut_plan::preview::use_proxies(
        &mut plan,
        &p,
        Path::new("/proxies"),
        |_| true,
        |_, _| false,
    );
    assert!(used.is_empty());
    match &plan.video[0] {
        VideoPiece::Source { path, .. } => assert_eq!(**path, *PathBuf::from("/media/1.mp4")),
        other => panic!("video piece {other:?}"),
    }
}

#[test]
fn use_proxies_replaces_sources_inside_compound_clip() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.ok(req("proxy.generate", json!({"media": "m1"})));
    let c = f.append("m1", 0, 25);
    f.ok(req("edit.compound", json!({"clips": [c]})));
    let mut plan = flatten(f.editor.project(), &f.sheet(), 0, 25).unwrap();
    let used = vidcut_plan::preview::use_proxies(
        &mut plan,
        f.editor.project(),
        Path::new("/proxies"),
        |_| true,
        |_, _| false,
    );
    assert_eq!(
        used,
        vec![f.editor.project().media.iter().next().unwrap().id]
    );
    assert!(
        plan.video[0].layers().into_iter().any(
            |(p, _)| matches!(p, VideoPiece::Source { path, .. } if **path == *proxy_path("m1"))
        )
    );
    assert!(!plan.video[0].layers().into_iter().any(
        |(p, _)| matches!(p, VideoPiece::Source { path, .. } if **path == *Path::new("/media/1.mp4"))
    ));
}
