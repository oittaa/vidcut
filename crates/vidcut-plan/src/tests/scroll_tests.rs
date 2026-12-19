use vidcut_plan::render::Run;
use vidcut_project::model::Title;

#[test]
fn a_scroll_travels_one_line_past_the_whole_lines_that_fit_and_its_own_lines() {
    assert_eq!(Title::scroll_travel(1080.0, 171.0, 3.0 * 171.0), 1710.0);
}

#[test]
fn a_scroll_counts_only_the_whole_lines_that_fit() {
    assert_eq!(Title::scroll_travel(2160.0, 309.0, 3.0 * 309.0), 3090.0);
}

#[test]
fn a_line_that_fits_exactly_counts() {
    assert_eq!(Title::scroll_travel(1080.0, 108.0, 108.0), 1296.0);
}

#[test]
fn the_first_frame_of_a_scroll_is_one_step_up() {
    let run = Run {
        at: 0,
        of: 120,
        held: false,
    };
    assert_eq!(run.top(0, 1080.0, (-40.0, 1710.0)), 1025.75);
}

#[test]
fn the_last_frame_of_a_scroll_is_its_whole_travel_up() {
    let run = Run {
        at: 119,
        of: 120,
        held: false,
    };
    assert_eq!(run.top(0, 1080.0, (-40.0, 1710.0)), -670.0);
}

#[test]
fn scroll_drawn_scales_point_size_by_four_thirds_rounded() {
    assert_eq!(Title::scroll_drawn(60.0, 1.0, true), 80.0);
    assert_eq!(Title::scroll_drawn(100.0, 1.0, true), 133.0);
    assert_eq!(Title::scroll_drawn(101.0, 1.0, true), 135.0);
    assert_eq!(Title::scroll_drawn(108.0, 1.0, true), 144.0);
    assert_eq!(Title::scroll_drawn(100.0, 1.0, false), 100.0);
}

#[test]
fn scroll_metrics_em_matches_pixel_mode_for_same_raw_size() {
    for raw in [60.0, 100.0, 108.0] {
        let px_drawn = Title::scroll_drawn(raw, 1.0, false);
        let pt_drawn = Title::scroll_drawn(raw, 1.0, true);
        assert_eq!(
            Title::scroll_metrics_em(pt_drawn, 1.0, true),
            Title::scroll_metrics_em(px_drawn, 1.0, false),
        );
    }
}

#[test]
fn checked_title_rejects_size_in_points_on_text_title() {
    let mut t = Title::new("Hello");
    t.style.size_in_points = true;
    assert!(vidcut_project::lookup::titles::checked(&t).is_err());
}

#[test]
fn otio_scroll_in_points_round_trips_raw_size_and_unit() {
    use vidcut_interop::otio::{Locations, export, import};
    use vidcut_project::model::{Project, Settings, TitleKind, TitleStyle};

    let mut p = Project::new(Settings::default());
    let tl = p.new_timeline("T1".into(), String::new());
    p.add_timeline(tl);
    let mut t = Title::new("Line 1\nLine 2\nLine 3");
    t.kind = TitleKind::Scroll;
    t.style = TitleStyle {
        font: Some("Arial".into()),
        size: Some(100.0 / 1080.0),
        size_in_points: true,
        ..TitleStyle::default()
    };
    let p_sheet = &p.open_sheet();
    vidcut_edit::ops::titles::add(
        &mut p,
        p_sheet,
        Some(vidcut_project::model::TrackSlot::MAIN),
        0,
        120,
        &t,
        None,
        false,
    )
    .unwrap();
    let exported = export(&p, &p.open_sheet(), "T1", None, Locations::Absolute).unwrap();
    let imported = import(&exported, None).unwrap();
    let clip = imported.clips[0].clip.title().unwrap();
    assert!(clip.style.size_in_points);
    assert_eq!((clip.style.size.unwrap() * 1080.0).round(), 100.0);
}

#[test]
fn otio_scroll_without_vidcut_metadata_reads_point_size_and_unit() {
    use serde_json::Value;
    use vidcut_interop::otio::{Locations, export, import};
    use vidcut_project::model::{Project, Settings, TitleKind, TitleStyle};

    fn strip_vidcut(v: &mut Value) {
        match v {
            Value::Object(map) => {
                map.remove("vidcut");
                for child in map.values_mut() {
                    strip_vidcut(child);
                }
            }
            Value::Array(items) => {
                for child in items {
                    strip_vidcut(child);
                }
            }
            _ => {}
        }
    }

    for in_points in [true, false] {
        let mut p = Project::new(Settings::default());
        let tl = p.new_timeline("T1".into(), String::new());
        p.add_timeline(tl);
        let mut t = Title::new("Line 1\nLine 2\nLine 3");
        t.kind = TitleKind::Scroll;
        t.style = TitleStyle {
            font: Some("Arial".into()),
            size: Some(100.0 / 1080.0),
            size_in_points: in_points,
            ..TitleStyle::default()
        };
        let p_sheet = &p.open_sheet();
        vidcut_edit::ops::titles::add(
            &mut p,
            p_sheet,
            Some(vidcut_project::model::TrackSlot::MAIN),
            0,
            120,
            &t,
            None,
            false,
        )
        .unwrap();
        let mut exported = export(&p, &p.open_sheet(), "T1", None, Locations::Absolute).unwrap();
        strip_vidcut(&mut exported);
        let imported = import(&exported, None).unwrap();
        let clip = imported.clips[0].clip.title().unwrap();
        assert_eq!(clip.style.size_in_points, in_points);
        assert_eq!((clip.style.size.unwrap() * 1080.0).round(), 100.0);
    }
}
