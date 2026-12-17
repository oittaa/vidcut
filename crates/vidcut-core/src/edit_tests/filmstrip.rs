use crate::test_support::{Fixture, track};
use vidcut_edit::ops::filmstrip::*;
use vidcut_project::lookup::filmstrip::extends;
use vidcut_project::lookup::filmstrip::strip;
use vidcut_project::model::{Clip, ClipId, Timed};

fn two_clips() -> Fixture {
    let mut f = Fixture::new(&[(10.0, true), (4.0, true)]);
    f.append("m1", 0, 50);
    f.append("m2", 10, 60);
    f
}

fn clip(f: &Fixture, id: ClipId) -> Timed<&Clip> {
    f.editor.project().clip(&f.sheet(), id).unwrap()
}

#[test]
fn an_outgoing_strip_numbers_its_last_frame_zero_and_dims_the_frames_past_it() {
    let f = two_clips();
    let c1 = f.v1()[0].0;
    let numbers: Vec<(i64, Option<i64>, bool)> =
        strip(f.editor.project(), clip(&f, c1), true, -1..=1)
            .into_iter()
            .map(|s| (s.number, s.source, s.inside))
            .collect();
    assert_eq!(
        numbers,
        [
            (-1, Some(48), true),
            (0, Some(49), true),
            (1, Some(50), false)
        ]
    );
}

#[test]
fn an_incoming_strip_has_no_frame_before_its_media() {
    let mut f = Fixture::new(&[(10.0, true)]);
    let c1 = f.append("m1", 0, 50);
    let numbers: Vec<(i64, Option<i64>, bool)> =
        strip(f.editor.project(), clip(&f, c1), false, -1..=0)
            .into_iter()
            .map(|s| (s.number, s.source, s.inside))
            .collect();
    assert_eq!(numbers, [(-1, None, false), (0, Some(0), true)]);
}

#[test]
fn a_cut_extends_on_the_side_whose_clip_has_media_past_it() {
    let f = two_clips();
    let p = f.editor.project();
    assert_eq!(
        extends(p, track(p, &p.open_sheet(), "V1").unwrap(), 50),
        (true, true)
    );
}

#[test]
fn a_clip_ending_on_its_medias_last_frame_cannot_extend_its_out() {
    let mut f = Fixture::new(&[(2.0, true)]);
    f.append("m1", 0, 50);
    let p = f.editor.project();
    assert_eq!(
        extends(p, track(p, &p.open_sheet(), "V1").unwrap(), 50),
        (false, false)
    );
}

#[test]
fn a_roll_reaches_as_far_as_both_clips_media_allow() {
    let f = two_clips();
    let c1 = f.v1()[0].0;
    let p = f.editor.project();
    assert_eq!(roll_reach(p, &p.open_sheet(), c1, false), (-10, 49));
}
