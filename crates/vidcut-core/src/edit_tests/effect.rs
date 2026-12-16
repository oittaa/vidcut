use crate::test_support::Fixture;
use serde_json::json;
use vidcut_project::model::EffectKind;

#[test]
fn cst_gamma_changes_auto_toggle_ootf_and_preserve_explicit_overrides() {
    let mut f = Fixture::new(&[(2.0, false)]);
    let clip = f.append("m1", 0, 24);
    f.ok(json!({
        "method": "effects.add",
        "params": {"clips": clip, "kind": "color_space_transform"}
    }));
    let cst = |f: &Fixture| {
        let e = &f
            .editor
            .project()
            .clip(&f.sheet(), clip)
            .unwrap()
            .clip
            .picture
            .as_ref()
            .unwrap()
            .effects[0];
        let EffectKind::ColorSpaceTransform(t) = &e.kind else {
            panic!("not cst");
        };
        (t.forward(), t.inverse())
    };
    assert_eq!(cst(&f), (false, false));
    f.ok(json!({
        "method": "effects.set",
        "params": {"clip": clip, "effect": 0, "input_gamma": "sony_s_log3"}
    }));
    assert_eq!(cst(&f), (true, false));
    f.ok(json!({
        "method": "effects.set",
        "params": {"clip": clip, "effect": 0, "input_gamma": "gamma24", "output_gamma": "rec2100_st2084_scene"}
    }));
    assert_eq!(cst(&f), (false, true));
    f.ok(json!({
        "method": "effects.set",
        "params": {"clip": clip, "effect": 0, "output_gamma": "rec2100_st2084"}
    }));
    assert_eq!(cst(&f), (false, false));
    f.ok(json!({
        "method": "effects.set",
        "params": {"clip": clip, "effect": 0, "input_gamma": "sony_s_log3", "forward_ootf": false}
    }));
    assert_eq!(cst(&f), (false, false));
}
