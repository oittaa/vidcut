use crate::test_support::Fixture;
use std::collections::HashMap;
use vidcut_edit::ops::linked::*;
use vidcut_project::model::Project;
use vidcut_project::model::TrackKind;

fn linked_project() -> Project {
    let mut f = Fixture::new(&[(10.0, true)]);
    f.ok(serde_json::json!({
        "method": "edit.append",
        "params": { "media": "m1" }
    }));
    let mut p = f.editor.project().clone();
    let mut a = p.tracks.at(0).clips[0].clone();
    a.id = "c2".into();
    a.video = false;
    a.link = Some(1);
    p.tracks.clip_mut(0, 0).audio = None;
    p.tracks.clip_mut(0, 0).link = Some(1);
    p.tracks.clips_mut(1).push(a);
    p
}

fn offsets(p: &Project) -> HashMap<String, i64> {
    let clips = p.tracks.iter().flat_map(|t| t.clips);
    clips
        .filter_map(|c| Some((c.id.clone(), offset(p, c)?)))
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
    p.tracks.clip_mut(1, 0).start += 12;
    assert_eq!(
        offsets(&p),
        HashMap::from([("c1".into(), -12), ("c2".into(), 12)])
    );
}

#[test]
fn offsets_ignores_unlinked_clips() {
    let mut p = linked_project();
    p.tracks.clip_mut(1, 0).start += 12;
    p.tracks.clip_mut(0, 0).link = None;
    p.tracks.clip_mut(1, 0).link = None;
    assert!(offsets(&p).is_empty());
}

#[test]
fn offsets_picks_first_out_of_sync_audio_partner_in_track_order() {
    let mut p = linked_project();
    let mut a2 = p.tracks.at(1).clips[0].clone();
    a2.id = "c3".into();
    a2.start += 7;
    p.tracks.push(vidcut_project::model::Track {
        clips: vec![a2].into(),
        ..vidcut_project::model::Track::new("A2", TrackKind::Audio)
    });
    assert_eq!(
        offsets(&p),
        HashMap::from([("c1".into(), -7), ("c3".into(), 7)])
    );
}
