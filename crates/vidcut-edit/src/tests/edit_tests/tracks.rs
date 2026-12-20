use vidcut_edit::ops::{TrackProps, set_track};
use vidcut_edit::ops::{buses, inserts};
use vidcut_interop::otio;
use vidcut_project::model::{BusOrTrack, EffectsOrder, FIRST_BUS, InsertEffect};

#[test]
fn effects_order_trim_polarity_and_bus_inserts_round_trip_otio() {
    let mut f = crate::test_support::Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 50);
    let mut p = f.editor.project().clone();
    let a1_id = crate::test_support::track_id(&p, &p.open_sheet(), "A1").unwrap();
    let p_sheet = &p.open_sheet();
    set_track(
        &mut p,
        p_sheet,
        a1_id,
        &TrackProps {
            effects_order: Some(EffectsOrder::EqDyFx),
            trim_db: Some(-6.0),
            polarity: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    let p_sheet = &p.open_sheet();
    let b1_id = FIRST_BUS;
    inserts::add(
        &mut p,
        p_sheet,
        BusOrTrack::Bus(b1_id),
        InsertEffect::Reverb,
        None,
    )
    .unwrap();
    let p_sheet = &p.open_sheet();
    buses::set(
        &mut p,
        p_sheet,
        b1_id,
        &buses::BusProps {
            effects_order: Some(EffectsOrder::DyFxEq),
            effects_in: Some(false),
            ..Default::default()
        },
        &[],
    )
    .unwrap();
    let doc = otio::export(&p, &p.open_sheet(), "test", None, otio::Locations::Absolute).unwrap();
    let imported = otio::import(&doc, None).unwrap();
    let a1 = imported.tracks.iter().find(|t| t.id == "A1").unwrap();
    assert_eq!(a1.effects_order, EffectsOrder::EqDyFx);
    assert_eq!(a1.trim_db, -6.0);
    assert!(a1.polarity);
    let buses = imported.strips.0.unwrap();
    let b1 = &buses[0];
    assert_eq!(b1.effects_order, EffectsOrder::DyFxEq);
    assert!(!b1.effects_in);
    assert_eq!(b1.inserts.len(), 1);
}
