use crate::test_support::Fixture;
use serde_json::json;
use vidcut_edit::editor::import::{MediaIds, at_project_rate, frames_kept, media_key};
use vidcut_interop::otio;
use vidcut_project::time::Rational;

#[test]
fn to_rate_scales_track_automation_when_not_kept() {
    let mut f = Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, 50);
    f.ok(json!({"method": "vca.assign", "params": {"strip": "A1", "vca": "VCA1"}}));
    f.ok(json!({"method": "automation.button", "params": {"on": true}}));
    f.ok(json!({"method": "automation.add", "params": {
        "track": "A1", "param": "fader", "at": "10f", "value": -3.0
    }}));
    f.ok(json!({"method": "automation.add", "params": {
        "track": "VCA1", "param": "fader", "at": "10f", "value": -6.0
    }}));
    f.ok(json!({"method": "automation.add", "params": {
        "track": "VCA1", "param": "mute", "at": "20f", "value": 1.0
    }}));
    let doc = otio::export(
        f.editor.project(),
        &f.sheet(),
        "t",
        None,
        otio::Locations::Absolute,
    )
    .unwrap();
    let mut p = f.editor.project().clone();
    p.set_open_fps(Rational::new(50, 1).unwrap());
    let mut kept = otio::import(&doc, None).unwrap();
    let m1 = p.media.iter().next().unwrap().id;
    let ids: MediaIds = kept.clips.iter().map(|c| (media_key(c), m1)).collect();
    frames_kept(&p, &mut kept, &ids);
    let a1_kept = kept.tracks.iter().find(|t| t.id == "A1").unwrap();
    assert_eq!(a1_kept.automation.fader[0].frame, 10);
    let vca = &kept.project.as_ref().unwrap().vcas()[0].automation;
    assert_eq!((vca.fader[0].frame, vca.mute[0].frame), (10, 20));

    let mut scaled = otio::import(&doc, None).unwrap();
    at_project_rate(&p, &mut scaled, &ids);
    let a1_scaled = scaled.tracks.iter().find(|t| t.id == "A1").unwrap();
    assert_eq!(a1_scaled.automation.fader[0].frame, 20);
}
