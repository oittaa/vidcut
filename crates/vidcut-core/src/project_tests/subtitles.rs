use crate::test_support::Fixture;
use serde_json::json;
use std::path::Path;
use vidcut_edit::ops::subtitles::import;
use vidcut_interop::subtitles::parse;

#[test]
fn importing_srtx_sets_each_cues_speaker() {
    let raw = "1\n00:00:01,000 --> 00:00:02,000\nNikki\nHello there\n";
    let (read, _, _) = parse(raw.as_bytes(), Path::new("talk.srtx")).unwrap();
    let mut p = Fixture::new(&[]).editor.project().clone();
    let p_sheet = &p.open_sheet();
    import(&mut p, p_sheet, read, None, None, None, None).unwrap();
    assert_eq!(
        p.subtitles(&p.open_sheet())[0].cues[0].speaker.as_deref(),
        Some("Nikki")
    );
    assert_eq!(p.subtitles(&p.open_sheet())[0].cues[0].text, "Hello there");
}

#[test]
fn exporting_to_an_srtx_path_without_format_is_refused() {
    let mut f = Fixture::new(&[]);
    f.ok(json!({
        "method": "subtitles.add",
        "params": {"text": "Hi", "at": "0f", "duration": "25f"}
    }));
    let e = f.err(json!({
        "method": "subtitles.export",
        "params": {"out": "out.srtx"}
    }));
    assert_eq!(
        e.message,
        "out.srtx: name a format (srt, vtt, ttml) or use one of their extensions"
    );
}
