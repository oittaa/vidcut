use serde_json::{Value, json};

use crate::test_support::Fixture;
use vidcut_project::lookup::color_groups::proposed_name;
use vidcut_project::model::{ClipId, Grade, GradeTool};

fn req(f: &mut Fixture, method: &str, params: Value) -> Value {
    f.ok(json!({ "method": method, "params": params })).result
}

fn four_in_two_groups() -> (Fixture, Vec<ClipId>) {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c: Vec<ClipId> = (0..4)
        .map(|i| f.append("m1", i * 10, i * 10 + 10))
        .collect();
    req(&mut f, "color_group.add", json!({ "clips": [c[0], c[1]] }));
    req(&mut f, "color_group.add", json!({ "clips": [c[2], c[3]] }));
    (f, c)
}

fn groups_of(f: &Fixture, clips: &[ClipId]) -> Vec<Option<String>> {
    let p = f.editor.project();
    (clips.iter())
        .map(|&id| {
            p.clip(&p.open_sheet(), id)
                .unwrap()
                .color_group
                .map(|g| g.to_string())
        })
        .collect()
}

fn group_grade(f: &Fixture, pre: bool) -> Grade {
    let g = &f.editor.project().color_groups[0];
    let held = if pre { &g.pre } else { &g.post };
    held.as_ref().unwrap().raw().clone()
}

fn clip_grade(f: &Fixture, id: ClipId) -> Grade {
    let c = f.editor.project().clip(&f.sheet(), id).unwrap();
    c.picture.as_ref().unwrap().grade.clone().unwrap()
}

fn shared_in_post(f: &mut Fixture) -> (ClipId, ClipId) {
    let a = f.append("m1", 0, 100);
    let b = f.append("m1", 100, 200);
    req(f, "color_group.add", json!({ "clips": b }));
    req(f, "grade.set", json!({ "clips": a, "saturation": 60.0 }));
    let n = req(f, "grade.share", json!({ "clip": a, "node": 1 }))["shared"].clone();
    let add = json!({ "clip": b, "group": "post", "node": 1, "shared": n });
    assert_eq!(req(f, "grade.shared.add", add)["node"], 2);
    (a, b)
}

#[test]
fn collapse_takes_each_given_clip_out_of_its_own_group() {
    let (mut f, c) = four_in_two_groups();
    req(
        &mut f,
        "color_group.collapse",
        json!({ "clips": [c[0], c[2]] }),
    );
    assert_eq!(
        groups_of(&f, &c),
        [None, Some("cg1".into()), None, Some("cg2".into())]
    );
}

#[test]
fn remove_from_group_takes_each_given_clip_out_of_its_own_group() {
    let (mut f, c) = four_in_two_groups();
    req(
        &mut f,
        "color_group.unassign",
        json!({ "clips": [c[0], c[2], c[3]] }),
    );
    assert_eq!(groups_of(&f, &c), [None, Some("cg1".into()), None, None]);
}

#[test]
fn a_proposed_group_name_counts_on_from_the_newest_name() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c = f.append("m1", 0, 10);
    let newest = [
        "Look",
        "Sky Blue",
        "Sky Blue 1",
        "Day 3a",
        "S09",
        "T007",
        "U0099",
    ];
    let proposed: Vec<String> = (newest.iter())
        .map(|name| {
            req(
                &mut f,
                "color_group.add",
                json!({ "clips": c, "name": name }),
            );
            proposed_name(f.editor.project())
        })
        .collect();
    assert_eq!(
        proposed,
        [
            "Look 1",
            "Sky Blue 1",
            "Sky Blue 2",
            "Day 3a 1",
            "S10",
            "T8",
            "U100"
        ]
    );
}

#[test]
fn a_change_of_a_group_grade_with_auto_keyframe_makes_no_keyframe() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let c = f.append("m1", 0, 100);
    req(&mut f, "color_group.add", json!({ "clips": c }));
    req(
        &mut f,
        "grade.set",
        json!({ "clips": c, "group": "pre", "auto_key": true }),
    );
    let set = json!({ "clips": c, "group": "pre", "at": "40f", "contrast": 1.4 });
    req(&mut f, "grade.set", set);
    let g = group_grade(&f, true);
    let d = g.node(1).unwrap();
    assert_eq!((d.keys.len(), g.corrector(1).unwrap().contrast), (0, 1.4));
}

#[test]
fn a_keyed_still_gives_a_group_grade_the_value_of_its_grabbed_frame() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let a = f.append("m1", 0, 100);
    let b = f.append("m1", 100, 200);
    req(&mut f, "color_group.add", json!({ "clips": b }));
    for (at, contrast) in [("20f", 1.5), ("40f", 1.0)] {
        req(&mut f, "grade.keys.add", json!({ "clip": a, "at": at }));
        let set = json!({ "clips": a, "at": at, "contrast": contrast });
        req(&mut f, "grade.set", set);
    }
    let still = req(&mut f, "gallery.grab", json!({ "at": "30f" }))["still"].clone();
    let apply = json!({ "still": still, "clips": b, "grade": "pre_clip" });
    req(&mut f, "gallery.apply", apply);
    let g = group_grade(&f, true);
    let d = g.node(1).unwrap();
    assert_eq!((d.keys.len(), g.corrector(1).unwrap().contrast), (0, 1.25));
}

#[test]
fn a_shared_node_copy_in_a_group_grade_is_linked_both_ways() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let (a, b) = shared_in_post(&mut f);
    let first = group_grade(&f, false).corrector(2).unwrap().saturation;
    let to = json!({ "clips": b, "group": "post", "node": 2, "locked": false });
    req(&mut f, "grade.set", to);
    let to = json!({ "clips": b, "group": "post", "node": 2, "saturation": 40.0 });
    req(&mut f, "grade.set", to);
    let g = clip_grade(&f, a);
    let back = (
        g.node(1).unwrap().locked,
        g.corrector(1).unwrap().saturation,
    );
    assert_eq!((first, back), (60.0, (false, 40.0)));
}

#[test]
fn delete_shared_node_leaves_a_plain_corrector_in_the_group_grade() {
    let mut f = Fixture::new(&[(10.0, false)]);
    shared_in_post(&mut f);
    req(&mut f, "grade.shared.delete", json!({ "shared": 1 }));
    let g = group_grade(&f, false);
    let d = g.node(2).unwrap();
    let saturation = g.corrector(2).unwrap().saturation;
    assert_eq!((d.shared, d.locked, saturation), (None, false, 50.0));
}

#[test]
fn a_shared_node_with_a_group_copy_takes_no_keyframe() {
    let mut f = Fixture::new(&[(10.0, false)]);
    let (a, _) = shared_in_post(&mut f);
    req(
        &mut f,
        "grade.set",
        json!({ "clips": a, "node": 1, "locked": false }),
    );
    let add =
        json!({ "method": "grade.keys.add", "params": { "clip": a, "node": 1, "at": "10f" } });
    assert_eq!(
        f.err(add).message,
        "shared node 1 has a copy in a group grade: it has no keyframes"
    );
}

#[test]
fn an_old_group_copy_of_a_shared_node_is_a_violation() {
    let mut f = Fixture::new(&[(10.0, false)]);
    shared_in_post(&mut f);
    let mut p = f.editor.project().clone();
    let g = p.color_groups[0].post.as_mut().unwrap();
    if let GradeTool::Corrector(c) = &mut g.raw_mut().node_mut(2).unwrap().tool {
        c.saturation = 30.0;
    }
    assert_eq!(
        vidcut_edit::validate::violations(&p, &p.open_sheet()),
        ["color group cg1 has an old copy of shared node 1"]
    );
}
