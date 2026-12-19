use crate::test_support::{Fixture, track_mut};
use serde::Deserialize;
use serde_json::json;
use vidcut_edit::validate::violations;
use vidcut_project::model::ClipId;

#[test]
fn gains_out_of_range_make_a_project_inconsistent() {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.append("m1", 0, 25);
    let mut p = f.editor.project().clone();
    assert!(violations(&p, &p.open_sheet()).is_empty());
    p.tracks_mut(&p.open_sheet())
        .content_mut(1, 0)
        .audio
        .as_mut()
        .unwrap()
        .gain_db = 1000.0;
    let sheet = p.open_sheet();
    let a1 = track_mut(&mut p, &sheet, "A1").unwrap();
    a1.volume_db = f64::NAN;
    let v = violations(&p, &p.open_sheet()).join("; ");
    assert!(v.contains("gain 1000 dB outside -100..30 dB"), "{v}");
    assert!(v.contains("track A1 volume NaN dB"), "{v}");
}

#[test]
fn a_compound_clip_of_unknown_media_makes_a_project_inconsistent() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 50);
    f.ok(json!({"method": "edit.compound", "params": {"clips": [a]}}));
    let mut p = f.editor.project().clone();
    let cid = p.tracks(&p.open_sheet()).at(0).clips[0].compound().unwrap();
    let missing = p.alloc_media_id();
    let mut inner = p.compound_mut(cid).unwrap().sheet.tracks.clip_mut(0, 0);
    inner.source = vidcut_project::model::ClipSource::Media(missing);
    let want = format!("{cid}: {}: unknown media {missing}", inner.id);
    drop(inner);
    assert_eq!(violations(&p, &p.open_sheet()), vec![want]);
}

#[test]
fn a_pooled_compound_clip_in_an_unknown_bin_makes_a_project_inconsistent() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 60);
    f.ok(json!({"method": "media.compound", "params": {"range": "10f..40f"}}));
    let mut p = f.editor.project().clone();
    p.compounds[0].bin = "gone".into();
    let want = format!("{} is in unknown bin \"gone\"", p.compounds[0].id);
    assert_eq!(violations(&p, &p.open_sheet()), vec![want]);
}

#[test]
fn negative_compound_start_tc_is_reported() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 60);
    f.ok(json!({"method": "media.compound", "params": {"range": "10f..40f"}}));
    let mut p = f.editor.project().clone();
    p.compounds[0].sheet.start_tc = -1;
    assert_eq!(
        violations(&p, &p.open_sheet()),
        vec!["compound clip starts before 00:00:00:00".to_string()]
    );
}

#[test]
fn pooled_compound_drop_frame_at_non_drop_fps_is_reported() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 60);
    f.ok(json!({"method": "media.compound", "params": {"range": "10f..40f"}}));
    let mut p = f.editor.project().clone();
    p.compounds[0].sheet.drop_frame = true;
    assert!(
        violations(&p, &p.open_sheet())
            .iter()
            .any(|e| e.contains("counts drop-frame"))
    );
}

#[test]
fn unknown_compound_id_on_clip_is_reported() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 50);
    let mut p = f.editor.project().clone();
    let missing = p.alloc_compound_id();
    p.tracks_mut(&p.open_sheet()).clip_mut(0, 0).audio = None;
    p.tracks_mut(&p.open_sheet()).clip_mut(0, 0).source =
        vidcut_project::model::ClipSource::Timeline {
            id: missing,
            angle: None,
        };
    let want = format!("unknown compound {missing}");
    assert!(
        violations(&p, &p.open_sheet())
            .iter()
            .any(|e| e.contains(&want))
    );
}

#[test]
fn cyclic_compounds_are_reported() {
    let mut f = Fixture::new(&[(4.0, true)]);
    let a = f.append("m1", 0, 30);
    let inner = f.ok(json!({"method": "edit.compound", "params": {"clips": [a]}}));
    let inner_id = ClipId::deserialize(&inner.result["clips"][0]).unwrap();
    f.ok(json!({"method": "edit.compound", "params": {"clips": [inner_id]}}));
    let mut p = f.editor.project().clone();
    let outer_kid = p.compounds[1].id;
    let mut c = p.compounds[0].sheet.tracks.clip_mut(0, 0);
    c.audio = None;
    c.source = vidcut_project::model::ClipSource::Timeline {
        id: outer_kid,
        angle: None,
    };
    drop(c);
    assert!(
        violations(&p, &p.open_sheet())
            .iter()
            .any(|e| e.contains("holds itself"))
    );
}
