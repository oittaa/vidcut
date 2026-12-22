use vidcut_edit::ops::subtitles::import;
use vidcut_project::model::Project;
use vidcut_project::subtitles::Read;

const ZERO: &str = "1\n00:00:01,000 --> 00:00:02,000\nZ1\n\n2\n00:00:03,000 --> 00:00:04,000\nZ2\n\n3\n00:00:05,000 --> 00:00:06,000\nZ3\n";

const TC: &str = "1\n01:00:01,000 --> 01:00:02,000\nT1\n\n2\n01:00:03,000 --> 01:00:04,000\nT2\n\n3\n01:00:05,000 --> 01:00:06,000\nT3\n";

const MIXED: &str = "1\n00:59:58,000 --> 00:59:59,000\nM1\n\n2\n01:00:03,000 --> 01:00:04,000\nM2\n\n3\n01:00:05,000 --> 01:00:06,000\nM3\n";

fn read(text: &str) -> Read {
    vidcut_interop::subtitles::parse(text.as_bytes(), std::path::Path::new("t.srt"))
        .unwrap()
        .0
}

fn project(start_tc: i64) -> Project {
    let mut p = crate::test_support::Fixture::new(&[])
        .editor
        .project()
        .clone();
    p.timeline_mut().unwrap().sheet.start_tc = start_tc;
    p
}

fn spans(p: &Project) -> Vec<(i64, i64)> {
    p.subtitles(&p.open_sheet())[0]
        .cues
        .iter()
        .map(|c| (c.start, c.end()))
        .collect()
}

#[test]
fn a_file_timed_from_zero_puts_nothing_on_a_timeline_at_one_hour() {
    let mut p = project(90000);
    let p_sheet = &p.open_sheet();
    let got = import(&mut p, p_sheet, read(ZERO), None, None, None, None).unwrap();
    assert_eq!(
        (got.cues, got.track, p.subtitles(&p.open_sheet()).len()),
        (0, None, 0)
    );
}

#[test]
fn cues_go_at_their_timecode_on_a_timeline_at_zero() {
    let mut p = project(0);
    let p_sheet = &p.open_sheet();
    import(&mut p, p_sheet, read(TC), None, None, None, None).unwrap();
    assert_eq!(spans(&p), [(90025, 90050), (90075, 90100), (90125, 90150)]);
}

#[test]
fn a_cue_before_the_timeline_start_is_left_out() {
    let mut p = project(90000);
    let p_sheet = &p.open_sheet();
    let got = import(&mut p, p_sheet, read(MIXED), None, None, None, None).unwrap();
    assert_eq!(
        (spans(&p), got.before_start),
        (vec![(75, 100), (125, 150)], 1)
    );
}

#[test]
fn the_end_of_an_insert_is_the_end_of_the_last_cue() {
    let mut p = project(90000);
    let p_sheet = &p.open_sheet();
    let got = import(&mut p, p_sheet, read(TC), None, None, None, None).unwrap();
    assert_eq!(got.end, Some(150));
}

#[test]
fn a_new_track_has_no_name_of_its_own() {
    let mut p = project(0);
    let p_sheet = &p.open_sheet();
    import(&mut p, p_sheet, read(ZERO), None, None, None, None).unwrap();
    assert_eq!(p.subtitles(&p.open_sheet())[0].name, None);
}

#[test]
fn cues_put_on_a_track_overwrite_the_cues_there() {
    let mut p = project(0);
    let base = "1\n00:00:01,600 --> 00:00:02,800\nB\n";
    let p_sheet = &p.open_sheet();
    import(&mut p, p_sheet, read(base), None, None, None, None).unwrap();
    let p_sheet = &p.open_sheet();
    import(
        &mut p,
        p_sheet,
        read(ZERO),
        Some(vidcut_project::model::SubtitleSlot::of_index(0)),
        Some(0),
        None,
        None,
    )
    .unwrap();
    assert_eq!(spans(&p), [(0, 25), (40, 50), (50, 75), (100, 125)]);
}

fn fixture_with_clip(frames: i64) -> crate::test_support::Fixture {
    let mut f = crate::test_support::Fixture::new(&[(4.0, true)]);
    f.append("m1", 0, frames);
    f
}

#[test]
fn trailing_shown_cue_extends_timeline_end() {
    let mut p = fixture_with_clip(48).editor.project().clone();
    let p_sheet = &p.open_sheet();
    vidcut_edit::ops::subtitles::add_track(&mut p, p_sheet, None).unwrap();
    let p_sheet = &p.open_sheet();
    vidcut_edit::ops::subtitles::add_cue(
        &mut p,
        p_sheet,
        0,
        168,
        Some(240),
        None,
        "After",
        None,
        vec![],
    )
    .unwrap();
    assert_eq!(p.end(&p.open_sheet()), 240);
}

#[test]
fn trailing_hidden_cue_still_extends_timeline_end() {
    let mut p = fixture_with_clip(48).editor.project().clone();
    let p_sheet = &p.open_sheet();
    vidcut_edit::ops::subtitles::add_track(&mut p, p_sheet, None).unwrap();
    let p_sheet = &p.open_sheet();
    vidcut_edit::ops::subtitles::add_cue(
        &mut p,
        p_sheet,
        0,
        168,
        Some(240),
        None,
        "After",
        None,
        vec![],
    )
    .unwrap();
    p.subtitles_mut(&p.open_sheet()).unwrap()[0].shown = false;
    assert_eq!(p.end(&p.open_sheet()), 240);
}

#[test]
fn subtitle_only_timeline_flattens_black_video_to_cue_end() {
    let mut p = project(0);
    let p_sheet = &p.open_sheet();
    vidcut_edit::ops::subtitles::add_track(&mut p, p_sheet, None).unwrap();
    let p_sheet = &p.open_sheet();
    vidcut_edit::ops::subtitles::add_cue(
        &mut p,
        p_sheet,
        0,
        48,
        Some(120),
        None,
        "Solo",
        None,
        vec![],
    )
    .unwrap();
    assert_eq!(p.end(&p.open_sheet()), 120);
    let plan =
        vidcut_plan::render::flatten(&p, &p.open_sheet(), 0, p.end(&p.open_sheet())).unwrap();
    assert_eq!(plan.frames, 120);
    assert_eq!(
        plan.video,
        vec![vidcut_plan::render::VideoPiece::Black { frames: 120 }]
    );
    assert!(plan.audio.is_empty());
}

#[test]
fn timeline_list_counts_trailing_subtitle_cues_on_open_and_closed_timelines() {
    use serde_json::json;
    let mut f = fixture_with_clip(48);
    f.ok(json!({
        "method": "subtitles.add",
        "params": {"at": "168f", "end": "240f", "text": "Late"}
    }));
    f.ok(json!({
        "method": "track.set",
        "params": {"track": "S1", "shown": false}
    }));
    f.ok(json!({
        "method": "timeline.new",
        "params": {"name": "Timeline 2"}
    }));
    f.ok(json!({
        "method": "subtitles.add",
        "params": {"at": "48f", "end": "96f", "text": "Second"}
    }));
    let p = f.editor.project();
    assert_eq!(
        p.end(&vidcut_project::model::SheetId::Timeline(p.timelines[0].id)),
        240
    );
    assert_eq!(
        p.end(&vidcut_project::model::SheetId::Timeline(p.timelines[1].id)),
        96
    );
}

#[test]
fn undoing_trailing_subtitle_restores_timeline_end() {
    use serde_json::json;
    let mut f = fixture_with_clip(48);
    assert_eq!(f.editor.project().end(&f.sheet()), 48);
    f.ok(json!({
        "method": "subtitles.add",
        "params": {"at": "168f", "end": "240f", "text": "Late"}
    }));
    assert_eq!(f.editor.project().end(&f.sheet()), 240);
    f.ok(json!({"method": "history.undo", "params": {}}));
    assert_eq!(f.editor.project().end(&f.sheet()), 48);
    f.ok(json!({"method": "history.redo", "params": {}}));
    assert_eq!(f.editor.project().end(&f.sheet()), 240);
}

#[test]
fn render_queue_entire_timeline_range_includes_hidden_trailing_cue() {
    use serde_json::json;
    use vidcut_project::export::ExportParams;
    use vidcut_project::time::{RangeEnd, RangeSpec, TimeSpec};
    let mut p = fixture_with_clip(48).editor.project().clone();
    let p_sheet = &p.open_sheet();
    vidcut_edit::ops::subtitles::add_track(&mut p, p_sheet, None).unwrap();
    let p_sheet = &p.open_sheet();
    vidcut_edit::ops::subtitles::add_cue(
        &mut p,
        p_sheet,
        0,
        168,
        Some(240),
        None,
        "After",
        None,
        vec![],
    )
    .unwrap();
    p.subtitles_mut(&p.open_sheet()).unwrap()[0].shown = false;
    let export: ExportParams = serde_json::from_value(json!({"output": "out.mp4"})).unwrap();
    let id = vidcut_edit::ops::render::add(&mut p, export, 0).unwrap();
    assert_eq!(id.to_string(), "r1");
    assert_eq!(
        p.queue[0].export.range,
        Some(RangeSpec {
            start: TimeSpec::Frames(0),
            end: RangeEnd::At(TimeSpec::Frames(240)),
        })
    );
}

#[test]
fn otio_export_succeeds_for_subtitle_only_timeline() {
    let mut p = project(0);
    let p_sheet = &p.open_sheet();
    vidcut_edit::ops::subtitles::add_track(&mut p, p_sheet, None).unwrap();
    let p_sheet = &p.open_sheet();
    vidcut_edit::ops::subtitles::add_cue(
        &mut p,
        p_sheet,
        0,
        48,
        Some(120),
        None,
        "Solo",
        None,
        vec![],
    )
    .unwrap();
    let doc = vidcut_interop::otio::export(
        &p,
        &p.open_sheet(),
        "SubOnly",
        None,
        vidcut_interop::otio::Locations::Absolute,
    )
    .unwrap();
    assert_eq!(doc["name"], "SubOnly");
}
