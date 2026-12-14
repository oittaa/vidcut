use crate::test_support::Fixture;
use vidcut_project::lookup::beside::{Toward, clip_at_playhead, clip_beside};
use vidcut_project::model::{Clip, Track, TrackKind};
use vidcut_project::shared::SharedVec;

#[test]
fn at_the_end_of_its_track_the_next_clip_is_the_one_that_starts_next() {
    let mut f = Fixture::new(&[(20.0, true)]);
    f.append("m1", 0, 10);
    let mut p = f.editor.project().clone();
    let of = |k: TrackKind| {
        p.tracks
            .iter()
            .find(|t| t.kind == k)
            .unwrap()
            .clips
            .at(0)
            .to_clip()
    };
    let (v, a) = (of(TrackKind::Video), of(TrackKind::Audio));
    let make = |name: &str, first: i64, kind: TrackKind, from: &Clip, spans: &[(i64, i64)]| {
        let mut t = Track::new(name, kind);
        let clips = spans.iter().map(|&(s, e)| Clip {
            id: format!("c{}", first + s),
            start: s,
            duration: e - s,
            ..from.clone()
        });
        t.clips = SharedVec::from_vec(clips.collect());
        t
    };
    let v1 = [(0, 40), (140, 190), (190, 240)];
    p.tracks = vidcut_project::model::Tracks::from(vec![
        make("V1", 1000, TrackKind::Video, &v, &v1),
        make("V2", 2000, TrackKind::Video, &v, &[(30, 70), (196, 240)]),
        make("A1", 3000, TrackKind::Audio, &a, &v1),
    ]);
    let next = |id: &str| clip_beside(&p, &[id.to_string()], 0, Toward::Next, true, false);
    assert_eq!(next("c1140").as_deref(), Some("c1190"));
    assert_eq!(next("c1190").as_deref(), Some("c3190"));
    assert_eq!(next("c3190").as_deref(), Some("c2196"));
    assert_eq!(next("c2196"), None);
}

#[test]
fn clip_at_playhead_picks_highest_unlocked_auto_select_track() {
    let mut f = Fixture::new(&[(20.0, true)]);
    f.append("m1", 0, 10);
    let mut p = f.editor.project().clone();
    let of = |k: TrackKind| {
        p.tracks
            .iter()
            .find(|t| t.kind == k)
            .unwrap()
            .clips
            .at(0)
            .to_clip()
    };
    let (v, a) = (of(TrackKind::Video), of(TrackKind::Audio));
    let make = |name: &str, kind: TrackKind, from: &Clip, spans: &[(i64, i64)]| {
        let mut t = Track::new(name, kind);
        let clips = spans.iter().map(|&(s, e)| Clip {
            id: format!("{name}@{s}"),
            start: s,
            duration: e - s,
            ..from.clone()
        });
        t.clips = SharedVec::from_vec(clips.collect());
        t
    };
    p.tracks = vidcut_project::model::Tracks::from(vec![
        make("V1", TrackKind::Video, &v, &[(0, 40)]),
        make("V2", TrackKind::Video, &v, &[(10, 30)]),
        make("A1", TrackKind::Audio, &a, &[(0, 40)]),
    ]);
    assert_eq!(clip_at_playhead(&p, 15).as_deref(), Some("V2@10"));
    assert_eq!(clip_at_playhead(&p, 5).as_deref(), Some("V1@0"));
    assert_eq!(clip_at_playhead(&p, 50), None);
    p.tracks.head_mut(1).auto_select = false;
    assert_eq!(clip_at_playhead(&p, 15).as_deref(), Some("V1@0"));
    p.tracks.head_mut(0).locked = true;
    assert_eq!(clip_at_playhead(&p, 15).as_deref(), Some("A1@0"));
}
