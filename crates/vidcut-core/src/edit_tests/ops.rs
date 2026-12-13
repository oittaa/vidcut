use crate::test_support::Fixture;
use serde_json::json;

#[test]
fn delete_ranges_tracks_coalesces_and_ripples_right_to_left() {
    let mut f = Fixture::new(&[(10.0, false)]);
    f.append("m1", 0, 200);
    f.ok(json!({
        "method": "edit.delete_ranges",
        "params": {"ranges": ["120f..150f", "20f..40f", "30f..50f"], "across": true}
    }));
    let clips: Vec<(i64, i64, i64)> = f.v1().into_iter().map(|(_, s, d, si)| (s, d, si)).collect();
    assert_eq!(clips, vec![(0, 20, 0), (20, 70, 50), (90, 50, 150)]);
    f.ok(json!({"method": "history.undo"}));
    let restored: Vec<(i64, i64, i64)> =
        f.v1().into_iter().map(|(_, s, d, si)| (s, d, si)).collect();
    assert_eq!(restored, vec![(0, 200, 0)]);
}

#[test]
fn copy_ranges_on_slices_clips_across_disjoint_ranges() {
    let mut f = Fixture::new(&[(10.0, false)]);
    f.append("m1", 0, 200);
    let res = f.ok(json!({
        "method": "edit.copy_ranges",
        "params": {"ranges": ["20f..50f", "120f..150f"]}
    }));
    let got: Vec<(i64, i64, i64)> = res.result["clips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["start"].as_i64().unwrap(),
                c["duration"].as_i64().unwrap(),
                c["source_in"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(got, vec![(20, 30, 20), (120, 30, 120)]);
    f.err(json!({
        "method": "edit.copy_ranges",
        "params": {"ranges": ["220f..250f"]}
    }));
}

#[test]
fn edit_cut_ranges_copies_deletes_and_undoes_in_one_step() {
    let mut f = Fixture::new(&[(10.0, false)]);
    f.append("m1", 0, 200);
    let res = f.ok(json!({
        "method": "edit.cut",
        "params": {"ranges": ["20f..50f", "120f..150f"], "across": true}
    }));
    assert_eq!(res.result["clips"].as_array().unwrap().len(), 2);
    let clips: Vec<(i64, i64, i64)> = f.v1().into_iter().map(|(_, s, d, si)| (s, d, si)).collect();
    assert_eq!(clips, vec![(0, 20, 0), (20, 70, 50), (90, 50, 150)]);
    f.ok(json!({"method": "history.undo"}));
    let restored: Vec<(i64, i64, i64)> =
        f.v1().into_iter().map(|(_, s, d, si)| (s, d, si)).collect();
    assert_eq!(restored, vec![(0, 200, 0)]);
}
