use vidcut_commands::{ClipRef, PictureCommand};
use vidcut_project::model::MediaId;
#[test]
fn picture_analyze_lens_sets_distortion_and_enables_tool() {
    use crate::test_support::Fixture;
    use serde_json::json;

    let mut f = Fixture::new(&[(4.0, false)]);
    let path = f
        .editor
        .project()
        .media(MediaId::new(1))
        .unwrap()
        .path
        .clone();
    f.env.lens_distortions.insert(path, 0.325);
    let cid = f.append("m1", 0, 48);
    f.ok(json!({
        "method": "picture.set",
        "params": { "clips": cid, "lens_correction_off": true }
    }));
    let res = f.ok(json!({
        "method": "picture.analyze_lens",
        "params": { "clips": cid }
    }));
    assert_eq!(res.result["clips"][0]["distortion"], 0.325);
    let pic = f
        .editor
        .project()
        .clip(&f.sheet(), cid)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap();
    assert_eq!(pic.distortion(), 0.325);
    assert!(!pic.lens_correction_off);
}

#[test]
fn lens_looks_and_keyed_analyze_match_trimmed_and_middle_frames() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_commands::{OneOrMany, Request};
    use vidcut_project::model::{Composition, Node, Tool};

    let mut f = Fixture::new(&[(4.0, false)]);
    let path = f
        .editor
        .project()
        .media(MediaId::new(1))
        .unwrap()
        .path
        .clone();
    f.env.lens_distortions.insert(path, 0.4);
    let cid = f.append("m1", 40, 60);
    f.ok(json!({
        "method": "keyframes.add",
        "params": { "clips": cid, "param": "distortion", "value": 0.1, "at": "0f" }
    }));
    let at_five = Request::Picture(PictureCommand::PictureAnalyzeLens {
        clips: OneOrMany::One(ClipRef::Id(cid)),
        at: None,
    });
    let trimmed = crate::editor::lens_looks(f.editor.project(), &f.sheet(), &at_five, Some(5));
    assert_eq!(trimmed.len(), 1);
    assert_eq!(trimmed[0].2, 45);
    let trimmed_mid =
        crate::editor::lens_looks(f.editor.project(), &f.sheet(), &at_five, Some(999));
    assert_eq!(trimmed_mid[0].2, 49);

    let mut with_comp = f.editor.project().clone();
    let mut comp = Composition::plain();
    comp.start = 12;
    comp.nodes.push(Node::new(
        "Blur1",
        Tool::Blur(Default::default()),
        [1.0, 0.0],
    ));
    let mut pic_with_comp = with_comp
        .clip(&with_comp.open_sheet(), cid)
        .unwrap()
        .picture
        .as_deref()
        .cloned()
        .unwrap_or_default();
    pic_with_comp.composition = Some(comp);
    let (ti, ci) = with_comp.find_clip(&with_comp.open_sheet(), cid).unwrap();
    with_comp
        .tracks_mut(&with_comp.open_sheet())
        .clip_mut(ti, ci)
        .picture = Some(vidcut_project::shared::Shared::new(pic_with_comp));
    let looks_comp =
        crate::editor::lens_looks(&with_comp, &with_comp.open_sheet(), &at_five, Some(5));
    assert_eq!(looks_comp.len(), 1);
    assert_eq!(looks_comp[0].2, 45);
    assert!(looks_comp[0].1.video.iter().all(|piece| {
        piece
            .placed()
            .iter()
            .all(|p| p.picture.composition.is_none())
    }));

    f.ok(json!({
        "method": "picture.analyze_lens",
        "params": { "clips": cid, "at": "00:00:10:00" }
    }));
    let pic = f
        .editor
        .project()
        .clip(&f.sheet(), cid)
        .unwrap()
        .clip
        .picture
        .as_ref()
        .unwrap();
    assert_eq!(
        pic.distortion_keys
            .iter()
            .map(|k| k.frame)
            .collect::<Vec<_>>(),
        vec![40, 49]
    );
    assert_eq!(pic.sampled(49.0).distortion(), 0.4);
}

#[test]
fn picture_resize_filter_sets_clears_and_resolves_project_fallback() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_project::model::{ClipResizeFilter, ResizeFilter};

    let mut f = Fixture::new(&[(4.0, false)]);
    let cid = f.append("m1", 0, 60);
    f.ok(json!({
        "method": "picture.set",
        "params": { "clips": cid, "resize_filter": "lanczos", "rotation": 15.0 }
    }));
    let got = f.ok(json!({ "method": "picture.get", "params": { "clip": cid } }));
    assert_eq!(got.result["resize_filter"], json!("lanczos"));
    assert_eq!(
        ClipResizeFilter::Lanczos.or(ResizeFilter::Mitchell),
        ResizeFilter::Lanczos
    );
    assert_eq!(
        ClipResizeFilter::Project.or(ResizeFilter::Mitchell),
        ResizeFilter::Mitchell
    );
    f.ok(json!({ "method": "picture.clear", "params": { "clips": cid } }));
    let after = f.ok(json!({ "method": "picture.get", "params": { "clip": cid } }));
    assert_eq!(after.result["rotation"], json!(0.0));
    assert_eq!(after.result["resize_filter"], json!("lanczos"));
    f.ok(json!({
        "method": "picture.set",
        "params": { "clips": cid, "resize_filter": "project" }
    }));
    assert!(
        f.editor
            .project()
            .clip(&f.sheet(), cid)
            .unwrap()
            .picture
            .is_none()
    );
}
