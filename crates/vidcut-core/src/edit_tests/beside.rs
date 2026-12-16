use crate::test_support::Fixture;
use vidcut_project::lookup::beside::{Toward, clip_at_playhead, clip_beside};
use vidcut_project::model::{Clip, ClipId, Track, TrackId, TrackKind};
use vidcut_project::shared::SharedVec;

#[test]
fn at_the_end_of_its_track_the_next_clip_is_the_one_that_starts_next() {
    let mut f = Fixture::new(&[(20.0, true)]);
    f.append("m1", 0, 10);
    let mut p = f.editor.project().clone();
    let of = |k: TrackKind| {
        p.tracks(&p.open_sheet())
            .iter()
            .find(|t| t.kind == k)
            .unwrap()
            .clips[0]
            .clone()
    };
    let (v, a) = (of(TrackKind::Video), of(TrackKind::Audio));
    let make = |first: u64, kind: TrackKind, from: &Clip, spans: &[(i64, i64)]| {
        let mut t = Track::new(TrackId::new(first), kind);
        let clips = spans.iter().map(|&(s, e)| vidcut_project::model::Timed {
            start: s,
            clip: Clip {
                id: ClipId::new(first + s as u64),
                duration: e - s,
                ..from.clone()
            },
        });
        t.clips = SharedVec::from_vec(clips.collect());
        t
    };
    let v1 = [(0, 40), (140, 190), (190, 240)];
    *p.tracks_mut(&p.open_sheet()) = vidcut_project::model::Tracks::from(vec![
        make(1000, TrackKind::Video, &v, &v1),
        make(2000, TrackKind::Video, &v, &[(30, 70), (196, 240)]),
        make(3000, TrackKind::Audio, &a, &v1),
    ]);
    let next = |id: u64| {
        clip_beside(
            &p,
            &p.open_sheet(),
            &[ClipId::new(id)],
            0,
            Toward::Next,
            true,
            false,
        )
    };
    assert_eq!(next(1140), Some(ClipId::new(1190)));
    assert_eq!(next(1190), Some(ClipId::new(3190)));
    assert_eq!(next(3190), Some(ClipId::new(2196)));
    assert_eq!(next(2196), None);
}

#[test]
fn clip_at_playhead_picks_highest_unlocked_auto_select_track() {
    let mut f = Fixture::new(&[(20.0, true)]);
    f.append("m1", 0, 10);
    let mut p = f.editor.project().clone();
    let of = |k: TrackKind| {
        p.tracks(&p.open_sheet())
            .iter()
            .find(|t| t.kind == k)
            .unwrap()
            .clips[0]
            .clone()
    };
    let (v, a) = (of(TrackKind::Video), of(TrackKind::Audio));
    let make = |first: u64, kind: TrackKind, from: &Clip, spans: &[(i64, i64)]| {
        let mut t = Track::new(TrackId::new(first), kind);
        let clips = spans.iter().map(|&(s, e)| vidcut_project::model::Timed {
            start: s,
            clip: Clip {
                id: ClipId::new(first + s as u64),
                duration: e - s,
                ..from.clone()
            },
        });
        t.clips = SharedVec::from_vec(clips.collect());
        t
    };
    *p.tracks_mut(&p.open_sheet()) = vidcut_project::model::Tracks::from(vec![
        make(1000, TrackKind::Video, &v, &[(0, 40)]),
        make(2000, TrackKind::Video, &v, &[(10, 30)]),
        make(3000, TrackKind::Audio, &a, &[(0, 40)]),
    ]);
    assert_eq!(
        clip_at_playhead(&p, &p.open_sheet(), 15),
        Some(ClipId::new(2010))
    );
    assert_eq!(
        clip_at_playhead(&p, &p.open_sheet(), 5),
        Some(ClipId::new(1000))
    );
    assert_eq!(clip_at_playhead(&p, &p.open_sheet(), 50), None);
    p.tracks_mut(&p.open_sheet()).head_mut(1).auto_select = false;
    assert_eq!(
        clip_at_playhead(&p, &p.open_sheet(), 15),
        Some(ClipId::new(1000))
    );
    p.tracks_mut(&p.open_sheet()).head_mut(0).locked = true;
    assert_eq!(
        clip_at_playhead(&p, &p.open_sheet(), 15),
        Some(ClipId::new(3000))
    );
}
