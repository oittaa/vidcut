use vidcut_project::model::ClipId;
use vidcut_project::time::{Rational, format_timecode};

#[derive(Debug)]
pub(crate) enum Making {
    Clips(Vec<ClipId>),
    Marks,
    Pool,
}

#[derive(Debug)]
pub(crate) struct NewCompound {
    pub(crate) making: Making,
    pub(crate) name: String,
    pub(crate) start_tc: String,
    pub(crate) fps: Rational,
    pub(crate) drop: bool,
    pub(crate) focus: bool,
}

impl NewCompound {
    fn of(making: Making, fps: Rational, drop: bool) -> Self {
        Self {
            making,
            name: String::new(),
            start_tc: format_timecode(0, fps, 0, drop),
            fps,
            drop,
            focus: true,
        }
    }

    pub(crate) fn new(clips: Vec<ClipId>, fps: Rational, drop: bool) -> Self {
        Self::of(Making::Clips(clips), fps, drop)
    }

    pub(crate) fn of_marks(fps: Rational, drop: bool) -> Self {
        Self::of(Making::Marks, fps, drop)
    }

    pub(crate) fn in_pool(fps: Rational, drop: bool) -> Self {
        Self::of(Making::Pool, fps, drop)
    }
}
