use crate::test_support::Fixture;
use std::collections::HashMap;
use vidcut_project::lookup::linked::offset;
use vidcut_project::model::{ClipId, Project, TrackKind};

fn linked_project() -> Project {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(serde_json::json!({
        "method": "edit.append",
        "params": { "media": "m1" }
    }));
    let mut p = f.editor.project().clone();
    let mut a = p.tracks(&p.open_sheet()).at(0).clips.at(0).cloned();
    a.id = ClipId::new(2);
    a.video = false;
    a.link = Some(1);
    p.tracks_mut(&p.open_sheet()).clip_mut(0, 0).audio = None;
    p.tracks_mut(&p.open_sheet()).clip_mut(0, 0).link = Some(1);
    p.tracks_mut(&p.open_sheet()).clips_mut(1).push(a);
    p
}

fn offsets(p: &Project) -> HashMap<ClipId, i64> {
    let clips = p.tracks(&p.open_sheet()).iter().flat_map(|t| t.clips);
    clips
        .filter_map(|c| Some((c.id, offset(p, &p.open_sheet(), c)?)))
        .collect()
}

#[test]
fn offsets_is_empty_when_linked_clips_are_in_sync() {
    let p = linked_project();
    assert!(offsets(&p).is_empty());
}

#[test]
fn offsets_reports_opposite_lags_for_slipped_linked_pair() {
    let mut p = linked_project();
    p.tracks_mut(&p.open_sheet()).clip_mut(1, 0).start += 12;
    assert_eq!(
        offsets(&p),
        HashMap::from([(ClipId::new(1), -12), (ClipId::new(2), 12)])
    );
}

#[test]
fn offsets_ignores_unlinked_clips() {
    let mut p = linked_project();
    p.tracks_mut(&p.open_sheet()).clip_mut(1, 0).start += 12;
    p.tracks_mut(&p.open_sheet()).clip_mut(0, 0).link = None;
    p.tracks_mut(&p.open_sheet()).clip_mut(1, 0).link = None;
    assert!(offsets(&p).is_empty());
}

#[test]
fn offsets_picks_first_out_of_sync_audio_partner_in_track_order() {
    let mut p = linked_project();
    let mut a2 = p.tracks(&p.open_sheet()).at(1).clips.at(0).cloned();
    a2.id = ClipId::new(3);
    a2.start += 7;
    let id = p.tracks_mut(&p.open_sheet()).new_id();
    p.tracks_mut(&p.open_sheet())
        .push(vidcut_project::model::Track {
            clips: vec![a2].into(),
            ..vidcut_project::model::Track::new(id, TrackKind::Audio)
        });
    assert_eq!(
        offsets(&p),
        HashMap::from([(ClipId::new(1), -7), (ClipId::new(3), 7)])
    );
}
