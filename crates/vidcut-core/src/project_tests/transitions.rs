use crate::test_support::Fixture;
use serde_json::json;
use vidcut_project::model::Transition;
use vidcut_project::transitions::prune;

#[test]
fn a_dissolve_needing_media_past_a_fast_clips_end_is_dropped() {
    let mut f = Fixture::new(&[(4.6, true), (4.0, true)]);
    f.append("m1", 0, 100);
    f.ok(json!({"method": "edit.change_speed", "params": {"clips": "c1", "speed": 2.0}}));
    f.append("m2", 10, 60);
    let mut p = f.editor.project().clone();
    p.track_mut("V1").unwrap().transitions.push(Transition {
        id: "t1".into(),
        from: Some("c1".into()),
        to: Some("c2".into()),
        before: 0,
        after: 12,
        otio: json!({"OTIO_SCHEMA": "Transition.1", "transition_type": "SMPTE_Dissolve"}).into(),
    });
    assert_eq!(prune(&mut p), 1);
}
