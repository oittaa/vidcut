use serde::Deserialize;
use serde_json::json;

use crate::test_support::{Fixture, row};
use vidcut_project::model::ClipId;

fn fixture() -> Fixture {
    Fixture::new(&[(10.0, true), (4.0, true), (8.0, false)])
}

fn three_clips() -> Fixture {
    let mut f = fixture();
    f.append("m1", 0, 100);
    f.append("m2", 10, 60);
    f.append("m1", 100, 150);
    f
}

fn req(method: &str, params: serde_json::Value) -> serde_json::Value {
    json!({ "method": method, "params": params })
}

fn put(f: &mut Fixture, media: &str, a: i64, b: i64, at: i64, track: &str) -> ClipId {
    let r = f.ok(req(
        "edit.overwrite",
        json!({"media": media, "range": format!("{a}f..{b}f"), "at": at, "track": track}),
    ));
    ClipId::deserialize(&r.result["clip"]).unwrap()
}

#[test]
fn deleting_a_range_takes_it_out_of_every_track() {
    let mut f = three_clips();
    let (c1, c3, c5) = {
        let v1 = f.v1();
        (v1[0].0, v1[1].0, v1[2].0)
    };
    let c7 = put(&mut f, "m3", 0, 40, 40, "V2");
    let c8 = put(&mut f, "m3", 0, 20, 170, "V2");
    let mut ids = f.editor.project().next_id.clone();
    let (_, c10, _, c12) = (
        ids.alloc_clip(),
        ids.alloc_clip(),
        ids.alloc_clip(),
        ids.alloc_clip(),
    );
    f.ok(req("edit.delete_range", json!({"range": "50f..70f"})));
    assert_eq!(
        f.v1(),
        vec![
            row(c1, 0, 50, 0),
            row(c10, 50, 30, 70),
            row(c3, 80, 50, 10),
            row(c5, 130, 50, 100)
        ]
    );
    assert_eq!(
        f.track("V2"),
        vec![
            row(c7, 40, 10, 0),
            row(c12, 50, 10, 30),
            row(c8, 150, 20, 0)
        ]
    );
}

#[test]
fn deleting_a_v1_clip_keeps_the_clips_over_its_gap() {
    let mut f = three_clips();
    let (c1, c3, c5) = {
        let v1 = f.v1();
        (v1[0].0, v1[1].0, v1[2].0)
    };
    let c7 = put(&mut f, "m3", 0, 20, 110, "V2");
    let c8 = put(&mut f, "m3", 30, 50, 150, "V2");
    f.ok(req("edit.delete", json!({"clips": c3})));
    assert_eq!(f.v1(), vec![row(c1, 0, 100, 0), row(c5, 130, 50, 100)]);
    assert_eq!(
        f.track("V2"),
        vec![row(c7, 110, 20, 0), row(c8, 130, 20, 30)]
    );
}
