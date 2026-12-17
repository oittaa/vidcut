use crate::test_support::{self, Fixture};
use serde_json::json;
use std::sync::Arc;
use vidcut_plan::render::ducking::{Measured, any, hear};
use vidcut_plan::render::flatten;
use vidcut_project::analysis::VoiceActivity;
use vidcut_project::model::{Compressor, Duck, Sidechain, TrackDynamics};

#[test]
fn hear_and_any_cover_bus_sidechain_ducking() {
    let mut f = Fixture::new(&[(2.0, true), (2.0, true)]);
    f.append("m1", 0, 48);
    f.append_on("m2", "A2", 0, 48);
    let base = vidcut_project::dynamics::first::<String>();
    f.ok(json!({
        "method": "bus.set",
        "params": {"bus": "B1", "dynamics": TrackDynamics {
            on: true,
            compressor: Compressor { on: true, ..base.compressor },
            sidechain: Sidechain { on: true, source: Some("A1".into()) },
            ..base
        }}
    }));
    let mut p = f.editor.project().clone();
    let sheet = p.open_sheet();
    let a2 = test_support::track_id(&p, &sheet, "A2").unwrap();
    let a1 = test_support::track_mut(&mut p, &sheet, "A1").unwrap();
    a1.duck = Some(Duck::new(vec![a2]));
    a1.muted = true;
    let mut plan = flatten(&p, &sheet, 0, 48).unwrap();
    assert!(plan.ducking.is_empty());
    assert!(any(&plan));
    let speech = Arc::new(VoiceActivity {
        rate: 16_000,
        frame: 512,
        start: 0.0,
        speech: vec![1.0; 100],
    });
    let missing = hear(&mut plan, &p, &mut |_, _, _| {
        Ok(Some(Measured::Speech(Arc::clone(&speech))))
    })
    .unwrap();
    assert!(missing.is_empty());
    let key = plan.buses[0].key.as_ref().unwrap();
    assert_eq!(key.ducking.len(), 1);
    assert!(!key.ducking[0].dip.active.is_empty());
}
