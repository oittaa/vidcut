use crate::model::{Insert, TrackView};

pub const INSERTS_MOST: usize = 6;

pub fn strip_problem(inserts: &[Insert]) -> Option<String> {
    if inserts.len() > INSERTS_MOST {
        return Some(format!(
            "{} inserts, more than {INSERTS_MOST}",
            inserts.len()
        ));
    }
    inserts.iter().find_map(Insert::problem)
}

pub fn problem(t: TrackView<'_>) -> Option<String> {
    strip_problem(&t.inserts)
}
