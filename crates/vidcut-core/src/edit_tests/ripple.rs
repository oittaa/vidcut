use crate::test_support::Fixture;
use vidcut_edit::ops::grade;
use vidcut_edit::ops::ripple::*;
use vidcut_project::effect_keys::Keyed;
use vidcut_project::lookup;
use vidcut_project::lookup::grade::GradeOf;
use vidcut_project::model::{EffectKind, EffectType, EffectValue};

#[test]
fn ripple_respects_effect_kind_and_replaces_effect_keys_atomically() {
    let mut f = Fixture::new(&[(4.0, false)]);
    let c1 = f.append("m1", 0, 24);
    let c2 = f.append("m1", 0, 24);
    let c3 = f.append("m1", 0, 24);
    let mut p = f.editor.project().clone();
    let g1 = GradeOf::Clip(c1, 1);
    let g2 = GradeOf::Clip(c2, 1);
    let g3 = GradeOf::Clip(c3, 1);
    let p_sheet = &p.open_sheet();
    grade::effect_add(&mut p, p_sheet, &g1, 1, EffectType::GaussianBlur).unwrap();
    let p_sheet = &p.open_sheet();
    grade::effect_add(&mut p, p_sheet, &g2, 1, EffectType::GaussianBlur).unwrap();
    let p_sheet = &p.open_sheet();
    grade::effect_add(&mut p, p_sheet, &g3, 1, EffectType::Vignette).unwrap();
    let before = lookup::grade::copy(&p, &p.open_sheet(), &g1, 1).unwrap();
    let mut blur_change = vidcut_commands::EffectChange::default();
    blur_change.values.strength = Some(0.8);
    let p_sheet = &p.open_sheet();
    grade::effect_set(
        &mut p,
        p_sheet,
        &g1,
        1,
        &blur_change,
        None,
        vidcut_project::model::TimelineSpace::Sdr,
    )
    .unwrap();
    let p_sheet = &p.open_sheet();
    ripple(&mut p, p_sheet, &g1, 1, &before, &[g2.clone(), g3.clone()]).unwrap();
    let e2 = lookup::grade::stored(&p, &p.open_sheet(), &g2)
        .unwrap()
        .node(1)
        .unwrap()
        .effect
        .as_ref()
        .unwrap()
        .clone();
    let e3 = lookup::grade::stored(&p, &p.open_sheet(), &g3)
        .unwrap()
        .node(1)
        .unwrap()
        .effect
        .as_ref()
        .unwrap()
        .clone();
    assert!(matches!(e2.kind, EffectKind::GaussianBlur(b) if b.strength == Some(0.8)));
    assert!(matches!(e3.kind, EffectKind::Vignette(_)));
    let before_swap = lookup::grade::copy(&p, &p.open_sheet(), &g1, 1).unwrap();
    let (ti, ci) = p.find_clip(&p.open_sheet(), c2).unwrap();
    p.tracks_mut(&p.open_sheet())
        .content_mut(ti, ci)
        .picture
        .as_mut()
        .unwrap()
        .grade
        .as_mut()
        .unwrap()
        .nodes[0]
        .effect
        .as_mut()
        .unwrap()
        .put_point(EffectValue::Strength, 5, [0.4, 0.0]);
    let p_sheet = &p.open_sheet();
    grade::effect_add(&mut p, p_sheet, &g1, 1, EffectType::Glow).unwrap();
    let p_sheet = &p.open_sheet();
    ripple(
        &mut p,
        p_sheet,
        &g1,
        1,
        &before_swap,
        std::slice::from_ref(&g2),
    )
    .unwrap();
    let e2_after = lookup::grade::stored(&p, &p.open_sheet(), &g2)
        .unwrap()
        .node(1)
        .unwrap()
        .effect
        .as_ref()
        .unwrap()
        .clone();
    assert!(matches!(e2_after.kind, EffectKind::Glow(_)));
    assert!(e2_after.keys.is_empty());
}
