use vidcut_project::lookup::grade;
use vidcut_project::model::MediaId;

fn matte_key_fixture() -> (
    crate::test_support::Fixture,
    vidcut_project::model::ClipId,
    vidcut_project::model::ClipId,
    u32,
    vidcut_project::model::MatteTiming,
    vidcut_project::model::MatteTransform,
) {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_project::model::{MatteTiming, MatteTransform};

    let mut f = Fixture::new(&[(4.0, false)]);
    let a = f.append("m1", 0, 30);
    let b = f.append("m1", 30, 60);
    let fps = vidcut_project::time::Rational::new(25, 1).unwrap();
    f.env = f.env.with(
        "/media/tm.mp4",
        crate::test_support::media_info(4.0, fps, false),
    );
    f.ok(json!({
        "method": "media.add",
        "params": { "paths": ["/media/tm.mp4"], "matte": {} }
    }));
    let n = f
        .ok(json!({ "method": "grade.add", "params": { "clip": a, "add": "matte", "matte": "m1" } }))
        .result["node"]
        .as_u64()
        .unwrap() as u32;
    f.ok(json!({
        "method": "grade.set",
        "params": {
            "clips": a,
            "node": n,
            "matte_lock": false,
            "matte_offset": 5,
            "matte_loop": false,
            "matte_freeze": true,
            "matte_pan": 300.0,
            "matte_tilt": -100.0,
            "matte_zoom": 2.0,
            "matte_rotate": 90.0,
            "matte_width": 1.5,
            "matte_height": 0.5,
            "matte_flip_horizontal": true,
            "matte_flip_vertical": true
        }
    }));
    let timing = MatteTiming {
        offset: 5,
        loop_matte: false,
        freeze: true,
    };
    let tr = MatteTransform {
        pan: 300.0,
        tilt: -100.0,
        zoom: 2.0,
        rotate: 90.0,
        width: 1.5,
        height: 0.5,
        flip_horizontal: true,
        flip_vertical: true,
    };
    (f, a, b, n, timing, tr)
}

#[test]
fn select_matte_keeps_key_palette_timing_and_transform() {
    use serde_json::json;

    let (mut f, a, _, n, want_timing, want_tr) = matte_key_fixture();
    f.ok(json!({ "method": "grade.set", "params": { "clips": a, "node": n, "matte": "m2" } }));
    let m = grade::whole(f.editor.project(), &f.sheet(), a)
        .unwrap()
        .unwrap()
        .node(n)
        .unwrap()
        .tool
        .matte()
        .unwrap()
        .clone();
    let m2 = f.editor.project().media.iter().nth(1).unwrap().id;
    assert_eq!(
        (m.media, m.lock, m.timing, m.transform),
        (Some(m2), false, want_timing, want_tr)
    );
}

#[test]
fn grade_apply_copies_matte_key_palette_timing_and_transform() {
    use serde_json::json;

    let (mut f, a, b, n, want_timing, want_tr) = matte_key_fixture();
    f.ok(json!({ "method": "grade.apply", "params": { "from": a, "clips": b } }));
    let copied = grade::whole(f.editor.project(), &f.sheet(), b)
        .unwrap()
        .unwrap()
        .node(n)
        .unwrap()
        .tool
        .matte()
        .unwrap()
        .clone();
    let m1 = f.editor.project().media.iter().next().unwrap().id;
    assert_eq!(
        (copied.media, copied.lock, copied.timing, copied.transform),
        (Some(m1), false, want_timing, want_tr)
    );
}

#[test]
fn grade_clear_key_palette_resets_matte_timing_and_transform() {
    use serde_json::json;
    use vidcut_project::model::{MatteTiming, MatteTransform};

    let (mut f, a, _, n, _, _) = matte_key_fixture();
    f.ok(json!({ "method": "grade.clear", "params": { "clips": a, "node": n, "palette": "key" } }));
    let reset = grade::whole(f.editor.project(), &f.sheet(), a)
        .unwrap()
        .unwrap()
        .node(n)
        .unwrap()
        .tool
        .matte()
        .unwrap()
        .clone();
    let m1 = f.editor.project().media.iter().next().unwrap().id;
    assert_eq!(
        (
            reset.media,
            reset.lum,
            reset.lock,
            reset.timing,
            reset.transform
        ),
        (
            Some(m1),
            true,
            true,
            MatteTiming::default(),
            MatteTransform::default()
        )
    );
}

#[test]
fn matte_key_set_rejects_non_matte_locked_node_and_out_of_range() {
    use crate::test_support::Fixture;
    use serde_json::json;

    let mut f = Fixture::new(&[(4.0, false)]);
    let a = f.append("m1", 0, 30);
    assert_eq!(
        f.err(json!({ "method": "grade.set", "params": { "clips": a, "node": 1, "matte_lock": false } })).message,
        "node 1 is not a matte node"
    );
    let n = f.ok(json!({ "method": "grade.add", "params": { "clip": a, "add": "matte", "matte": "m1" } })).result["node"]
        .as_u64()
        .unwrap() as u32;
    assert_eq!(
        f.err(json!({ "method": "grade.set", "params": { "clips": a, "node": n, "matte_zoom": 10.0 } })).message,
        "matte_zoom must be from 0.25 to 4"
    );
    f.ok(json!({ "method": "grade.set", "params": { "clips": a, "node": n, "locked": true } }));
    assert_eq!(
        f.err(
            json!({ "method": "grade.set", "params": { "clips": a, "node": n, "matte_offset": 2 } })
        )
        .message,
        format!("node {n} is locked")
    );
}

#[test]
fn mattes_of_dedups_by_media_and_timing() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_project::model::MatteTiming;

    let mut f = Fixture::new(&[(4.0, false)]);
    let a = f.append("m1", 0, 30);
    let n1 = f.ok(json!({ "method": "grade.add", "params": { "clip": a, "add": "matte", "matte": "m1" } })).result["node"]
        .as_u64()
        .unwrap() as u32;
    let n2 = f.ok(json!({ "method": "grade.add", "params": { "clip": a, "add": "matte", "matte": "m1" } })).result["node"]
        .as_u64()
        .unwrap() as u32;
    let n3 = f.ok(json!({ "method": "grade.add", "params": { "clip": a, "add": "matte", "matte": "m1" } })).result["node"]
        .as_u64()
        .unwrap() as u32;
    f.ok(json!({ "method": "grade.set", "params": { "clips": a, "node": n2, "lum": false } }));
    f.ok(json!({ "method": "grade.set", "params": { "clips": a, "node": n3, "matte_offset": 4, "matte_freeze": true } }));
    let g = grade::whole(f.editor.project(), &f.sheet(), a).unwrap();
    let files = vidcut_plan::render::mattes_of(f.editor.project(), g.as_ref());
    let summary: Vec<(MediaId, MatteTiming, bool)> = files
        .iter()
        .map(|m| (m.media, m.timing, m.alpha.is_some()))
        .collect();
    let m1 = f.editor.project().media.iter().next().unwrap().id;
    assert_eq!(
        summary,
        vec![
            (m1, MatteTiming::default(), true),
            (
                m1,
                MatteTiming {
                    offset: 4,
                    loop_matte: true,
                    freeze: true,
                },
                false,
            ),
        ]
    );
    let _ = n1;
}

#[test]
fn qualifier_finesse_validates_blends_and_resets_via_rpc() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_project::model::{MorphMode, Qualifier};

    let mut f = Fixture::new(&[(4.0, false)]);
    let a = f.append("m1", 0, 30);
    f.ok(json!({
        "method": "grade.set",
        "params": {
            "clips": a,
            "node": 1,
            "qualifier_blur_radius": 20.0,
            "qualifier_clean_black": 30.0,
            "qualifier_clean_white": 40.0,
            "qualifier_morph_mode": "opening",
            "qualifier_morph_radius": 50.0
        }
    }));
    let q = &grade::whole(f.editor.project(), &f.sheet(), a)
        .unwrap()
        .unwrap()
        .nodes[0]
        .qualifier;
    assert_eq!(
        (
            q.blur_radius,
            q.clean_black,
            q.clean_white,
            q.morph_mode,
            q.morph_radius,
        ),
        (20.0, 30.0, 40.0, MorphMode::Opening, 50.0)
    );
    let mid = Qualifier::default().blended(q, 0.5);
    assert_eq!(
        (
            mid.blur_radius,
            mid.clean_black,
            mid.clean_white,
            mid.morph_mode,
            mid.morph_radius,
        ),
        (10.0, 15.0, 20.0, MorphMode::Shrink, 25.0)
    );
    assert_eq!(
        f.err(json!({
            "method": "grade.set",
            "params": { "clips": a, "node": 1, "qualifier_blur_radius": 2001.0 }
        }))
        .message,
        "qualifier_blur_radius must be from 0 to 2000"
    );
    assert_eq!(
        f.err(json!({
            "method": "grade.set",
            "params": { "clips": a, "node": 1, "qualifier_clean_black": 101.0 }
        }))
        .message,
        "qualifier_clean_black must be from 0 to 100"
    );
    f.ok(json!({
        "method": "grade.clear",
        "params": { "clips": a, "node": 1, "palette": "qualifier" }
    }));
    assert!(
        grade::whole(f.editor.project(), &f.sheet(), a)
            .unwrap()
            .is_none()
    );
}

#[test]
fn grade_set_and_clear_handle_soft_clip_and_curve_handles() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_project::model::{GradeTool, SoftClip};

    let mut f = Fixture::new(&[(4.0, false)]);
    let a = f.append("m1", 0, 30);
    let handles = [
        vec![[[0.0, 0.0], [0.2, 0.4]], [[-0.2, -0.1], [0.0, 0.0]]],
        Vec::new(),
        Vec::new(),
        Vec::new(),
    ];
    f.ok(json!({
        "method": "grade.set",
        "params": {
            "clips": a,
            "node": 1,
            "curve_handles": handles,
            "soft_clip_low": [0.6, 0.5, 0.5],
            "soft_clip_low_soft": [0.5, 0.0, 0.0],
            "soft_clip_high": [0.4, 0.5, 0.5],
            "soft_clip_high_soft": [1.0, 0.0, 0.0]
        }
    }));
    f.ok(json!({
        "method": "grade.clear",
        "params": { "clips": a, "node": 1, "palette": "primaries" }
    }));
    let g = grade::whole(f.editor.project(), &f.sheet(), a)
        .unwrap()
        .unwrap();
    let GradeTool::Corrector(c) = &g.nodes[0].tool else {
        panic!("corrector");
    };
    assert_eq!(c.curve_handles, handles);
    assert_eq!(
        c.soft_clip,
        SoftClip {
            low: [0.6, 0.5, 0.5],
            low_soft: [0.5, 0.0, 0.0],
            high: [0.4, 0.5, 0.5],
            high_soft: [1.0, 0.0, 0.0],
        }
    );
    f.ok(json!({
        "method": "grade.clear",
        "params": { "clips": a, "node": 1, "palette": "curves" }
    }));
    assert!(
        grade::whole(f.editor.project(), &f.sheet(), a)
            .unwrap()
            .is_none()
    );
}

#[test]
fn grade_set_rejects_invalid_soft_clip_and_curve_handles() {
    use crate::test_support::Fixture;
    use serde_json::json;

    let mut f = Fixture::new(&[(4.0, false)]);
    let a = f.append("m1", 0, 30);
    assert_eq!(
        f.err(json!({
            "method": "grade.set",
            "params": { "clips": a, "node": 1, "soft_clip_low": [1.2, 0.5, 0.5] }
        }))
        .message,
        "soft_clip_low of red must be from 0 to 1"
    );
    assert_eq!(
        f.err(json!({
            "method": "grade.set",
            "params": { "clips": a, "node": 1, "soft_clip_high_soft": [0.0, 2.5, 0.0] }
        }))
        .message,
        "soft_clip_high_soft of green must be from 0 to 2"
    );
    assert_eq!(
        f.err(json!({
            "method": "grade.set",
            "params": {
                "clips": a,
                "node": 1,
                "curve_handles": [[[[0.0, 0.0], [0.2, 0.2]]], [], [], []]
            }
        }))
        .message,
        "curve_handles of red must have one pair for each point"
    );
    assert_eq!(
        f.err(json!({
            "method": "grade.set",
            "params": {
                "clips": a,
                "node": 1,
                "curve_handles": [[[[0.1, 0.0], [0.2, 0.2]], [[0.0, 0.0], [0.0, 0.0]]], [], [], []]
            }
        }))
        .message,
        "curve_handles of red must keep in x <= 0 and out x >= 0"
    );
}

#[test]
fn grade_effect_add_set_reset_remove_and_refusals() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_project::model::{EffectKind, EffectType};

    let mut f = Fixture::new(&[(4.0, false)]);
    let a = f.append("m1", 0, 30);
    f.ok(json!({
        "method": "grade.effect.add",
        "params": { "clip": a, "node": 1, "kind": "gaussian_blur" }
    }));
    f.ok(json!({
        "method": "grade.effect.set",
        "params": { "clip": a, "node": 1, "strength": 0.8 }
    }));
    let fx = |f: &Fixture, n: u32| {
        grade::whole(f.editor.project(), &f.sheet(), a)
            .unwrap()
            .and_then(|g| g.node(n)?.effect.clone())
    };
    assert!(matches!(
        fx(&f, 1).unwrap().kind,
        EffectKind::GaussianBlur(b) if b.strength == Some(0.8)
    ));
    f.ok(json!({
        "method": "grade.clear",
        "params": { "clips": a, "node": 1, "palette": "effects" }
    }));
    assert!(matches!(
        fx(&f, 1).unwrap().kind,
        EffectKind::GaussianBlur(b) if b.strength.is_none()
    ));
    f.ok(json!({
        "method": "grade.effect.add",
        "params": { "clip": a, "node": 1, "kind": "glow" }
    }));
    assert_eq!(fx(&f, 1).unwrap().kind(), EffectType::Glow);
    assert_eq!(
        f.err(json!({
            "method": "grade.effect.set",
            "params": { "clip": a, "node": 1, "mask": { "shape": "ellipse" } }
        }))
        .message,
        "a color node effect uses the node key, not an effect mask"
    );
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": a, "node": 1, "locked": true }
    }));
    assert_eq!(
        f.err(json!({
            "method": "grade.effect.remove",
            "params": { "clip": a, "node": 1 }
        }))
        .message,
        "node 1 is locked"
    );
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": a, "node": 1, "locked": false }
    }));
    f.ok(json!({
        "method": "grade.effect.remove",
        "params": { "clip": a, "node": 1 }
    }));
    assert!(
        grade::whole(f.editor.project(), &f.sheet(), a)
            .unwrap()
            .is_none()
    );
    let added = f.ok(json!({
        "method": "grade.add",
        "params": { "clip": a, "add": "serial", "node": 1, "effect": "sharpen" }
    }));
    assert_eq!(added.result["node"], json!(2));
    assert_eq!(fx(&f, 2).unwrap().kind(), EffectType::Sharpen);
    f.ok(json!({
        "method": "grade.clear",
        "params": { "clips": a, "node": 2 }
    }));
    assert!(fx(&f, 2).is_none());
}

fn whole(
    f: &crate::test_support::Fixture,
    c: vidcut_project::model::ClipId,
) -> vidcut_project::model::Grade {
    grade::whole(f.editor.project(), &f.sheet(), c)
        .unwrap()
        .unwrap()
}

#[test]
fn grade_effect_keys_copy_paste_swap_and_otio() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_project::effect_keys::Keyed;
    use vidcut_project::model::{EffectKind, EffectType, EffectValue};

    let mut f = Fixture::new(&[(4.0, false)]);
    let a = f.append("m1", 0, 30);
    let b = f.append("m1", 10, 20);
    f.ok(json!({
        "method": "grade.effect.add",
        "params": { "clip": a, "node": 1, "kind": "gaussian_blur" }
    }));
    f.ok(json!({
        "method": "grade.effect.key",
        "params": { "clip": a, "node": 1, "at": 0 }
    }));
    f.ok(json!({
        "method": "grade.effect.set",
        "params": { "clip": a, "node": 1, "at": 10, "strength": 0.9 }
    }));
    let g = whole(&f, a);
    assert!(g.is_keyed());
    let mid = g.at(5.0);
    let EffectKind::GaussianBlur(blur) = &mid.node(1).unwrap().effect.as_ref().unwrap().kind else {
        panic!("expected blur");
    };
    assert!((blur.strength.unwrap() - 0.65).abs() < 1e-6);

    let copied = f
        .ok(json!({
            "method": "grade.copy",
            "params": { "clip": a, "node": 1 }
        }))
        .result;
    f.ok(json!({
        "method": "grade.paste",
        "params": { "clips": b, "node": 1, "settings": copied["settings"] }
    }));
    let gb = whole(&f, b);
    let keys_b = gb
        .node(1)
        .unwrap()
        .effect
        .as_ref()
        .unwrap()
        .keys_of(EffectValue::Strength);
    assert_eq!(
        keys_b.iter().map(|k| k.frame).collect::<Vec<_>>(),
        vec![10, 20]
    );

    f.ok(json!({
        "method": "grade.add",
        "params": { "clip": a, "add": "serial", "node": 1, "effect": "film_grain" }
    }));
    assert!(whole(&f, a).moves_by_itself());
    f.ok(json!({
        "method": "grade.swap",
        "params": { "clip": a, "node": 1, "with": 2 }
    }));
    let swapped = whole(&f, a);
    assert_eq!(
        swapped.node(1).unwrap().effect.as_ref().unwrap().kind(),
        EffectType::FilmGrain
    );
    assert_eq!(
        swapped.node(2).unwrap().effect.as_ref().unwrap().kind(),
        EffectType::GaussianBlur
    );

    let doc = vidcut_interop::otio::export(
        f.editor.project(),
        &f.sheet(),
        "t",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    let mut f2 = Fixture::new(&[]);
    f2.env = f.env;
    f2.ok(json!({
        "method": "timeline.import",
        "params": { "otio": doc, "mode": "replace" }
    }));
    let imported = &f2.editor.project().tracks(&f2.sheet()).at(0).clips[0];
    assert_eq!(
        imported.picture.as_ref().unwrap().grade.as_ref().unwrap(),
        &swapped
    );
}

#[test]
fn grade_effect_shared_node_propagates_to_linked_clip() {
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_project::model::EffectKind;

    let mut f = Fixture::new(&[(4.0, false)]);
    let a = f.append("m1", 0, 20);
    let b = f.append("m1", 0, 20);
    f.ok(json!({
        "method": "grade.effect.add",
        "params": { "clip": a, "node": 1, "kind": "gaussian_blur" }
    }));
    let shared = f
        .ok(json!({
            "method": "grade.share",
            "params": { "clip": a, "node": 1 }
        }))
        .result["shared"]
        .as_u64()
        .unwrap();
    f.ok(json!({
        "method": "grade.shared.add",
        "params": { "clip": b, "node": 1, "shared": shared }
    }));
    f.ok(json!({
        "method": "grade.set",
        "params": { "clips": a, "node": 1, "locked": false }
    }));
    f.ok(json!({
        "method": "grade.effect.set",
        "params": { "clip": a, "node": 1, "strength": 0.75 }
    }));
    let gb = grade::whole(f.editor.project(), &f.sheet(), b)
        .unwrap()
        .unwrap();
    assert!(matches!(
        &gb.node(2).unwrap().effect.as_ref().unwrap().kind,
        EffectKind::GaussianBlur(blur) if blur.strength == Some(0.75)
    ));
}
