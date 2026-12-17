use crate::test_support::Fixture;
use vidcut_project::lookup::beside::{Toward, clip_at_playhead, clip_beside};
use vidcut_project::model::{Clip, ClipId, NextIds, Track, TrackKind};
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
    let mut ids = NextIds::first();
    let mut make = |kind: TrackKind, from: &Clip, spans: &[(i64, i64)]| {
        let mut t = Track::new(ids.alloc_track(), kind);
        let clips = spans.iter().map(|&(s, e)| vidcut_project::model::Timed {
            start: s,
            clip: Clip {
                id: ids.alloc_clip(),
                duration: e - s,
                ..from.clone()
            },
        });
        t.clips = SharedVec::from_vec(clips.collect());
        t
    };
    let v1 = [(0, 40), (140, 190), (190, 240)];
    let t_v1 = make(TrackKind::Video, &v, &v1);
    let t_v2 = make(TrackKind::Video, &v, &[(30, 70), (196, 240)]);
    let t_a1 = make(TrackKind::Audio, &a, &v1);
    let (v1_mid, v1_end) = (t_v1.clips[1].id, t_v1.clips[2].id);
    let v2_end = t_v2.clips[1].id;
    let a1_end = t_a1.clips[2].id;
    *p.tracks_mut(&p.open_sheet()) = vidcut_project::model::Tracks::from(vec![t_v1, t_v2, t_a1]);
    let next = |id: ClipId| clip_beside(&p, &p.open_sheet(), &[id], 0, Toward::Next, true, false);
    assert_eq!(next(v1_mid), Some(v1_end));
    assert_eq!(next(v1_end), Some(a1_end));
    assert_eq!(next(a1_end), Some(v2_end));
    assert_eq!(next(v2_end), None);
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
    let mut ids = NextIds::first();
    let mut make = |kind: TrackKind, from: &Clip, spans: &[(i64, i64)]| {
        let mut t = Track::new(ids.alloc_track(), kind);
        let clips = spans.iter().map(|&(s, e)| vidcut_project::model::Timed {
            start: s,
            clip: Clip {
                id: ids.alloc_clip(),
                duration: e - s,
                ..from.clone()
            },
        });
        t.clips = SharedVec::from_vec(clips.collect());
        t
    };
    let t_v1 = make(TrackKind::Video, &v, &[(0, 40)]);
    let t_v2 = make(TrackKind::Video, &v, &[(10, 30)]);
    let t_a1 = make(TrackKind::Audio, &a, &[(0, 40)]);
    let (c_v1, c_v2, c_a1) = (t_v1.clips[0].id, t_v2.clips[0].id, t_a1.clips[0].id);
    *p.tracks_mut(&p.open_sheet()) = vidcut_project::model::Tracks::from(vec![t_v1, t_v2, t_a1]);
    assert_eq!(clip_at_playhead(&p, &p.open_sheet(), 15), Some(c_v2));
    assert_eq!(clip_at_playhead(&p, &p.open_sheet(), 5), Some(c_v1));
    assert_eq!(clip_at_playhead(&p, &p.open_sheet(), 50), None);
    p.tracks_mut(&p.open_sheet()).head_mut(1).auto_select = false;
    assert_eq!(clip_at_playhead(&p, &p.open_sheet(), 15), Some(c_v1));
    p.tracks_mut(&p.open_sheet()).head_mut(0).locked = true;
    assert_eq!(clip_at_playhead(&p, &p.open_sheet(), 15), Some(c_a1));
}
