use super::{FRAME_PAD_MAX, ImageSequence, Kept, Settings, padded_frame};
use crate::time::TimeSpec;

#[test]
fn kept_data_is_written_as_the_json_it_holds() {
    let kept = Kept::from(serde_json::json!({"OTIO_SCHEMA": "Transition.1"}));
    assert_eq!(
        serde_json::to_string(&kept).unwrap(),
        r#"{"OTIO_SCHEMA":"Transition.1"}"#
    );
}

#[test]
fn a_huge_frame_pad_stays_within_the_cap() {
    assert_eq!(padded_frame(7, FRAME_PAD_MAX + 1_000).len(), FRAME_PAD_MAX);
    let s = ImageSequence {
        pattern: "%0999999999d.png".into(),
        first: 1,
        count: 1,
    };
    assert_eq!(s.name(1).len(), FRAME_PAD_MAX + ".png".len());
    assert_eq!(s.parts().1, FRAME_PAD_MAX);
}

#[test]
fn turning_drop_frame_off_keeps_the_start_label() {
    let mut was = Settings::with_format(Some("29.97"), None).unwrap();
    was.set_drop_frame(true).unwrap();
    let start = was
        .start_frames(&TimeSpec::parse("01:00:00;00").unwrap())
        .unwrap();
    assert_eq!(start, 107_892);
    let mut now = was.clone();
    now.set_drop_frame(false).unwrap();
    assert_eq!(now.relabel(start, &was), 108_000);
}

#[test]
fn blend_mode_rejects_foreground() {
    assert!(serde_json::from_str::<super::BlendMode>("\"foreground\"").is_err());
}
