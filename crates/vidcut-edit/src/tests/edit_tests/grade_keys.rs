use crate::test_support::Fixture;
use vidcut_edit::ops::grade_keys::*;
use vidcut_edit::ops::keyframes::Pick;
use vidcut_project::effect_keys::Keyed as _;
use vidcut_project::lookup::grade::GradeOf;
use vidcut_project::model::GradeKeyKind;
use vidcut_project::model::Project;
use vidcut_project::model::{EffectType, EffectValue, Grade, Picture};

#[test]
fn grade_key_ops_include_node_effect_keyframes_and_align_y() {
    let mut f = Fixture::new(&[(6.0, false)]);
    let cid = f.append("m1", 0, 100);
    let mut p = f.editor.project().clone();
    let mut g = Grade::usual(p.frame_size());
    let mut fx = EffectType::Vignette.made();
    fx.put_point(EffectValue::Center, 10, [0.2, 0.3]);
    fx.put_point(EffectValue::Center, 20, [0.8, 0.7]);
    g.nodes[0].effect = Some(fx);
    let (ti, ci) = p.find_clip(&p.open_sheet(), cid).unwrap();
    p.tracks_mut(&p.open_sheet()).clip_mut(ti, ci).picture = Some(
        Picture {
            grade: Some(g),
            ..Picture::default()
        }
        .into(),
    );
    let of = GradeOf::Clip(cid, 1);
    let at_pick = |frame: i64| Pick {
        at: Some(vec![frame]),
        ..Pick::default()
    };
    let node = |p: &Project| {
        p.clip(&p.open_sheet(), cid)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .grade
            .as_ref()
            .unwrap()
            .nodes[0]
            .clone()
    };
    assert_eq!(node(&p).marks(), vec![(10, true), (20, true)]);
    assert_eq!(node(&p).keys_on(10), vec![(GradeKeyKind::Dynamic, 0, 0)]);

    let change = KindChange {
        kind: Some(GradeKeyKind::Static),
        start: None,
        end: None,
    };
    let p_sheet = &p.open_sheet();
    set(&mut p, p_sheet, &of, (Some(1), None), &at_pick(10), &change).unwrap();
    assert_eq!(node(&p).marks(), vec![(10, false), (20, true)]);
    assert_eq!(node(&p).keys_on(10), vec![(GradeKeyKind::Static, 0, 0)]);

    let p_sheet = &p.open_sheet();
    shift(
        &mut p,
        p_sheet,
        &of,
        (Some(1), None),
        &at_pick(10),
        (None, Some(25)),
    )
    .unwrap();
    let ch = &node(&p).effect.unwrap().keys[0];
    let frames: Vec<i64> = ch.keys.iter().map(|k| k.frame).collect();
    let xs: Vec<f64> = ch.keys.iter().map(|k| k.value).collect();
    assert_eq!(frames, vec![20, 25]);
    assert_eq!(xs, vec![0.8, 0.2]);
    assert_eq!(ch.y, vec![0.7, 0.3]);

    let p_sheet = &p.open_sheet();
    remove(&mut p, p_sheet, &of, (Some(1), None), &at_pick(20)).unwrap();
    let ch = &node(&p).effect.unwrap().keys[0];
    assert_eq!(ch.keys.len(), 1);
    assert_eq!(ch.keys[0].frame, 25);
    assert_eq!(ch.keys[0].value, 0.2);
    assert_eq!(ch.y, vec![0.3]);
}
