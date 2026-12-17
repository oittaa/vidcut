use std::ops::Range;

use vidcut_project::model::Marker;
use vidcut_project::pace::{TIME_EPS, at_rate};
use vidcut_project::time::Rational;

pub(crate) fn in_whole_file(per: Rational, frames: i64, k: &Marker) -> Range<i64> {
    let shows = |t: i64| (at_rate(t as f64, per) + TIME_EPS).floor() as i64;
    let first = |frame: i64| {
        let mut t = (frame as f64 / per.as_f64()).floor() as i64;
        while shows(t) >= frame {
            t -= 1;
        }
        while shows(t) < frame {
            t += 1;
        }
        t
    };
    let (a, b) = (first(k.at), first(k.at + k.duration.max(1)));
    let nearer = a == b && k.at - shows(a - 1) <= shows(a) - k.at;
    let start = (a - i64::from(nearer)).min(frames - 1);
    start..b.min(frames).max(start + 1)
}
