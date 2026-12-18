use crate::test_support::{self, Fixture};
use serde_json::json;
use vidcut_project::model::{PictureTransition, Transition, TransitionKind};
use vidcut_project::transitions::prune;

#[test]
fn a_dissolve_needing_media_past_a_fast_clips_end_is_dropped() {
    let mut f = Fixture::new(&[(4.6, true), (4.0, true)]);
    let c1 = f.append("m1", 0, 100);
    f.ok(json!({"method": "edit.change_speed", "params": {"clips": c1, "speed": 2.0}}));
    let c2 = f.append("m2", 10, 60);
    let mut p = f.editor.project().clone();
    let id = p.alloc_transition_id();
    let p_sheet = p.open_sheet();
    test_support::track_mut(&mut p, &p_sheet, "V1")
        .unwrap()
        .transitions
        .push(Transition {
            id,
            from: Some(c1),
            to: Some(c2),
            before: 0,
            after: 12,
            kind: TransitionKind::Picture(PictureTransition::Dissolve),
            name: PictureTransition::Dissolve.title().into(),
            kept_otio: None,
        });
    assert_eq!(prune(&mut p, &p_sheet), 1);
}
