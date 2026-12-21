use std::time::Instant;
use vidcut_project::lookup::grade::GradeOf;
use vidcut_project::model::Grade;

use super::model::{Graded, LANDING, key_at};

pub(crate) fn graded_is_stale(
    h: &Graded,
    of: &GradeOf,
    stored: &Grade,
    node: Option<u32>,
    frame: i64,
    now: Instant,
) -> bool {
    h.of != *of
        || Some(h.node) != node
        || key_at(stored, h.node, h.frame) != key_at(stored, h.node, frame)
        || h.sent
            .is_some_and(|t| h.grade == *stored || now.saturating_duration_since(t) > LANDING)
}

impl crate::pages::effects_page::EffectsPage {
    pub(crate) fn held_grade(&self, of: &GradeOf, n: u32) -> Option<&Grade> {
        (self.graded().as_ref())
            .filter(|h| h.of == *of && h.node == n)
            .map(|h| &h.grade)
    }

    pub(crate) fn grade_unsent(&self) -> bool {
        (self.graded().as_ref()).is_some_and(|h| h.sent.is_none())
    }
}
