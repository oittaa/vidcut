use crate::test_support::Fixture;
use serde_json::json;
use vidcut_project::model::{ClipId, Transition, TransitionId};
use vidcut_project::transitions::prune;

#[test]
fn a_dissolve_needing_media_past_a_fast_clips_end_is_dropped() {
    let mut f = Fixture::new(&[(4.6, true), (4.0, true)]);
    f.append("m1", 0, 100);
    f.ok(json!({"method": "edit.change_speed", "params": {"clips": "c1", "speed": 2.0}}));
    f.append("m2", 10, 60);
    let mut p = f.editor.project().clone();
    p.track_mut(&p.open_sheet(), "V1")
        .unwrap()
        .transitions
        .push(Transition {
            id: TransitionId::new(1),
            from: Some(ClipId::new(1)),
            to: Some(ClipId::new(2)),
            before: 0,
            after: 12,
            otio: json!({"OTIO_SCHEMA": "Transition.1", "transition_type": "SMPTE_Dissolve"})
                .into(),
        });
    let p_sheet = &p.open_sheet();
    assert_eq!(prune(&mut p, p_sheet), 1);
}
