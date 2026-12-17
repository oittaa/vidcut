use crate::render::Placed;
use vidcut_project::model::*;

use super::super::tracker::cornered;
use super::super::transform::LEAN_OUTSET;
use super::super::*;
use vidcut_project::place::*;

fn quad_tracker(op: TrackerOperation, mapping: MappingType) -> Tracker {
    let at = |x: f64, y: f64| Pattern {
        center: Some([x, y]),
        ..Pattern::new("P".into())
    };
    Tracker {
        operation: Some(op),
        mapping_type: Some(mapping),
        ..Tracker::of(vec![
            at(0.125, 0.875),
            at(0.875, 0.875),
            at(0.125, 0.625),
            at(0.625, 0.375),
        ])
    }
}

fn sent(l: Option<Lookup>, [x, y]: [f64; 2]) -> [f64; 2] {
    let Some(Lookup::Plane(m)) = l else {
        panic!("no plane lookup: {l:?}");
    };
    let w = m[2][0] * x + m[2][1] * y + m[2][2];
    let at = |r: [f64; 3]| ((r[0] * x + r[1] * y + r[2]) / w * 1e9).round() / 1e9;
    [at(m[0]), at(m[1])]
}

#[test]
fn corner_positioning_puts_each_corner_of_the_foreground_on_its_pattern() {
    let t = quad_tracker(
        TrackerOperation::CornerPositioning,
        MappingType::Perspective,
    );
    let l = cornered(&t, (80.0, 80.0), 0.0);
    let corners = [[10.5, 9.5], [70.5, 9.5], [50.5, 49.5], [10.5, 29.5]];
    let got = corners.map(|p| sent(l, p));
    assert_eq!(got, [[0.5, -0.5], [80.5, -0.5], [80.5, 79.5], [0.5, 79.5]]);
}

#[test]
fn corner_positioning_puts_the_middle_of_the_foreground_where_the_diagonals_cross() {
    let t = quad_tracker(
        TrackerOperation::CornerPositioning,
        MappingType::Perspective,
    );
    let l = cornered(&t, (80.0, 80.0), 0.0);
    assert_eq!(sent(l, [25.5, 24.5]), [40.5, 39.5]);
}

#[test]
fn perspective_positioning_takes_the_middle_of_the_frame_where_the_diagonals_cross() {
    let op = TrackerOperation::PerspectivePositioning;
    let t = quad_tracker(op, MappingType::Perspective);
    let l = cornered(&t, (80.0, 80.0), 0.0);
    assert_eq!(sent(l, [40.5, 39.5]), [25.5, 24.5]);
}

#[test]
fn bilinear_perspective_positioning_spreads_the_frame_over_the_four_patterns() {
    let op = TrackerOperation::PerspectivePositioning;
    let t = quad_tracker(op, MappingType::Bilinear);
    let l = cornered(&t, (80.0, 80.0), 0.0);
    let spread = Lookup::Bilinear {
        corners: [[10.5, 9.5], [70.5, 9.5], [50.5, 49.5], [10.5, 29.5]],
        affine: [0.0125, 0.0, -0.00625, 0.0, 0.0125, 0.00625],
        inverse: false,
    };
    assert_eq!(l, Some(spread));
}

#[test]
fn bilinear_corner_positioning_finds_the_foreground_from_the_four_patterns() {
    let t = quad_tracker(TrackerOperation::CornerPositioning, MappingType::Bilinear);
    let l = cornered(&t, (80.0, 80.0), 0.0);
    let found = Lookup::Bilinear {
        corners: [[10.5, 9.5], [70.5, 9.5], [50.5, 49.5], [10.5, 29.5]],
        affine: [80.0, 0.0, 0.5, 0.0, 80.0, -0.5],
        inverse: true,
    };
    assert_eq!(l, Some(found));
}

#[test]
fn a_corner_without_its_pattern_gives_no_lookup() {
    let mut t = quad_tracker(
        TrackerOperation::CornerPositioning,
        MappingType::Perspective,
    );
    t.corners = Some([1, 2, 3, 5]);
    assert_eq!(cornered(&t, (80.0, 80.0), 0.0), None);
}

fn landing(picture: Picture, uv: [f64; 2]) -> [f64; 2] {
    let placed = Placed {
        clip: Some(vidcut_project::model::NextIds::first().alloc_clip()),
        transition: None,
        picture,
        mapped: None,
        run: None,
        source: 0,
        frame: 0,
        start: 0,
        ready: true,
        ramp: None,
        crossing: false,
        moving: None,
        clock: Default::default(),
        adjustment: false,
        overlay: None,
        mattes: Vec::new(),
        follow: None,
        effect_follows: Vec::new(),
    };
    let frame = (1920.0, 1080.0);
    let level = Placing::whole(&[placed], frame).level;
    level.forward(uv).map(|v| (v * 1e6).round() / 1e6)
}

fn turned_level(picture: Picture) -> Level {
    let placed = Placed {
        clip: Some(vidcut_project::model::NextIds::first().alloc_clip()),
        transition: None,
        picture: Picture {
            rotation: Some(0.016),
            ..picture
        },
        mapped: None,
        run: None,
        source: 0,
        frame: 0,
        start: 0,
        ready: true,
        ramp: None,
        crossing: false,
        moving: None,
        clock: Default::default(),
        adjustment: false,
        overlay: None,
        mattes: Vec::new(),
        follow: None,
        effect_follows: Vec::new(),
    };
    Placing::whole(&[placed], (1280.0, 720.0)).level
}

#[test]
fn a_turn_under_the_limit_shows_no_bar() {
    let level = turned_level(Picture::default());
    assert_eq!(level.edge, [-1.0, -1.0, 2.0, 2.0]);
}

#[test]
fn a_crop_that_cuts_no_pixel_stops_the_limit() {
    let mut picture = Picture::default();
    picture.crop.right = 0.5 / 1280.0;
    assert_eq!(turned_level(picture).edge, [0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn softness_above_zero_keeps_the_limit() {
    let level = turned_level(Picture {
        crop_softness: Some(2.0),
        ..Picture::default()
    });
    assert_eq!(
        (level.edge, level.soft),
        ([-1.0, -1.0, 2.0, 2.0], Soft::default())
    );
}

#[test]
fn softness_below_zero_stops_the_limit() {
    let level = turned_level(Picture {
        crop_softness: Some(-0.5),
        ..Picture::default()
    });
    assert_eq!(level.edge, [0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn the_crop_unit_of_pixels_of_9_to_8_has_no_aspect_ratio() {
    assert_eq!(crop_unit([1012.5, 720.0], (9, 8), 0), [900.0, 720.0]);
}

#[test]
fn pixels_of_9_to_8_fit_the_display_size_with_no_rounding() {
    let place = fitted((1000, 800), (9, 8), 0, (1280, 720));
    assert_eq!(place, [133.75, 0.0, 1012.5, 720.0]);
}

#[test]
fn a_file_turned_90_fits_its_upright_size_with_no_rounding() {
    let place = fitted((1280, 720), (1, 1), 90, (1920, 1080));
    assert_eq!(place, [656.25, 0.0, 607.5, 1080.0]);
}

#[test]
fn a_zoom_works_about_the_anchor() {
    let p = Picture {
        anchor: Some([0.75, 0.5]),
        zoom: Some([2.0, 2.0]),
        ..Picture::default()
    };
    assert_eq!(landing(p, [0.5, 0.5]), [480.0, 540.0]);
}

#[test]
fn a_rotation_works_about_the_anchor() {
    let p = Picture {
        anchor: Some([0.75, 0.5]),
        rotation: Some(90.0),
        ..Picture::default()
    };
    assert_eq!(landing(p, [0.5, 0.5]), [1440.0, 1020.0]);
}

#[test]
fn the_anchor_stays_where_the_position_puts_it() {
    let p = Picture {
        anchor: Some([0.75, 0.5]),
        zoom: Some([2.0, 2.0]),
        rotation: Some(90.0),
        ..Picture::default()
    };
    assert_eq!(landing(p, [0.75, 0.5]), [1440.0, 540.0]);
}

#[test]
fn the_anchor_is_a_point_of_the_flipped_picture() {
    let p = Picture {
        anchor: Some([0.75, 0.5]),
        zoom: Some([2.0, 2.0]),
        flip_horizontal: true,
        ..Picture::default()
    };
    assert_eq!(landing(p, [0.25, 0.5]), [1440.0, 540.0]);
}

#[test]
fn a_yaw_of_one_half_lands_the_top_left_corner() {
    let p = Picture {
        yaw: Some(0.5),
        ..Picture::default()
    };
    assert_eq!(landing(p, [0.0, 0.0]), [-960.0, -540.0]);
}

#[test]
fn a_pitch_of_one_half_lands_the_bottom_right_corner() {
    let p = Picture {
        pitch: Some(0.5),
        ..Picture::default()
    };
    assert_eq!(landing(p, [1.0, 1.0]), [2880.0, 1620.0]);
}

#[test]
fn a_position_moves_the_picture_by_its_mapped_size() {
    let p = Picture {
        position: Some([0.5 + 100.0 / 1920.0, 0.5 - 50.0 / 1080.0]),
        zoom: Some([1.5, 1.5]),
        ..Picture::default()
    };
    let moved = |s: Scaling| {
        let [x, y] = anchored(&p, mapped(s, (2560, 1080), (1, 1), 0, (1920, 1080)));
        [x - 960.0, 540.0 - y].map(|v| (v * 100.0).round() / 100.0)
    };
    let maps = [Scaling::Fill, Scaling::Fit, Scaling::Stretch, Scaling::Crop];
    assert_eq!(
        maps.map(moved),
        [[133.33, 50.0], [100.0, 37.5], [100.0, 50.0], [133.33, 50.0]]
    );
}

#[test]
fn position_x_200_moves_a_four_by_three_picture_150_pixels() {
    let p = Picture {
        position: Some([0.5 + 200.0 / 1920.0, 0.5]),
        ..Picture::default()
    };
    let [x, _] = anchored(
        &p,
        mapped(Scaling::Fit, (1440, 1080), (1, 1), 0, (1920, 1080)),
    );
    assert_eq!(((x - 960.0) * 100.0).round() / 100.0, 150.0);
}

#[test]
fn sized_back_pitch_and_yaw_match_projective_homography() {
    let s = vidcut_project::model::Sizing {
        pitch: 0.5,
        yaw: 0.3,
        ..Default::default()
    };
    let m = sized_back(&s, (1920.0, 1080.0));
    let [xs, ys] = apply(&m, [1440.0, 810.0]);
    assert!((xs - 1_396.363_636).abs() < 1e-5, "xs={xs}");
    assert!((ys - 785.454_545).abs() < 1e-5, "ys={ys}");
    let s_pitch = vidcut_project::model::Sizing {
        pitch: 1.5,
        ..Default::default()
    };
    let m_pitch = sized_back(&s_pitch, (1920.0, 1080.0));
    assert!((m_pitch[7] - 1.5 / 540.0 / (1.0 - 1.5)).abs() < 1e-9);
    let [px, py] = apply(&m_pitch, [1440.0, 810.0]);
    assert!((px - 1_234.285_714).abs() < 1e-5, "px={px}");
    assert!((py - 694.285_714).abs() < 1e-5, "py={py}");
}

#[test]
fn sized_back_follows_flip_pitch_yaw_zoom_rotate_pan_order() {
    let s = vidcut_project::model::Sizing {
        pan: 120.0 / 1920.0,
        tilt: -60.0 / 1080.0,
        zoom: 2.0,
        width: 1.0,
        height: 0.5,
        rotate: 30.0,
        pitch: 0.5,
        yaw: 0.3,
        flip_horizontal: true,
        flip_vertical: false,
    };
    let m = sized_back(&s, (1920.0, 1080.0));
    for (dst, want) in [
        ([1080.0, 600.0], [960.0, 540.0]),
        ([1440.0, 810.0], [737.511_190, 541.991_588]),
        ([600.0, 300.0], [1_224.330_038, 521.489_053]),
    ] {
        let got = apply(&m, dst);
        assert!(
            (got[0] - want[0]).abs() < 1e-5 && (got[1] - want[1]).abs() < 1e-5,
            "dst={dst:?} got={got:?} want={want:?}"
        );
    }
}

#[test]
fn input_sizing_pitch_sets_lean_outset() {
    let p = Picture {
        input_sizing: Some(InputSizing {
            values: vidcut_project::model::Sizing {
                pitch: 0.5,
                ..Default::default()
            },
            keys: Vec::new(),
        }),
        ..Default::default()
    };
    let placed = crate::render::Placed {
        clip: Some(vidcut_project::model::NextIds::first().alloc_clip()),
        transition: None,
        picture: p,
        mapped: None,
        run: None,
        source: 0,
        frame: 0,
        start: 0,
        ready: false,
        ramp: None,
        crossing: false,
        moving: None,
        clock: vidcut_project::pace::FileClock::default(),
        adjustment: false,
        overlay: None,
        mattes: Vec::new(),
        follow: None,
        effect_follows: Vec::new(),
    };
    let placing = Placing::new(
        &[placed],
        (1920.0, 1080.0),
        [0.0, 0.0, 1920.0, 1080.0],
        (1920.0, 1080.0),
    );
    assert_eq!(placing.level.outset, LEAN_OUTSET);
}

#[test]
fn input_sizing_pitch_keeps_exact_edge_bounds_in_placing() {
    let make = |pitch: f64| {
        let p = Picture {
            input_sizing: Some(InputSizing {
                values: vidcut_project::model::Sizing {
                    pitch,
                    ..Default::default()
                },
                keys: Vec::new(),
            }),
            ..Default::default()
        };
        let placed = crate::render::Placed {
            clip: Some(vidcut_project::model::NextIds::first().alloc_clip()),
            transition: None,
            picture: p,
            mapped: None,
            run: None,
            source: 0,
            frame: 0,
            start: 0,
            ready: false,
            ramp: None,
            crossing: false,
            moving: None,
            clock: vidcut_project::pace::FileClock::default(),
            adjustment: false,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        };
        Placing::new(
            &[placed],
            (1920.0, 1080.0),
            [0.0, 0.0, 1920.0, 1080.0],
            (1920.0, 1080.0),
        )
    };
    assert_eq!(make(0.0).level.edge, [-1.0, -1.0, 2.0, 2.0]);
    assert_eq!(make(0.5).level.edge, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(make(1e-6).level.edge, [0.0, 0.0, 1.0, 1.0]);
}
