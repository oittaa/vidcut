use crate::model::Title;
use crate::render::Run;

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
