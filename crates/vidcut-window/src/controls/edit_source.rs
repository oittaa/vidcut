use vidcut_commands::{Page, SourceParams};
use vidcut_project::model::{MediaId, TimelineId};
use vidcut_project::time::{RangeEnd, RangeSpec, TimeSpec};
use vidcut_settings::shortcuts::Action;

use crate::controls::edit_sel::compound_source;

pub(crate) struct EditSource {
    pub(crate) source: SourceParams,
    pub(crate) keep_marks: bool,
    pub(crate) source_at: Option<TimeSpec>,
}

impl From<SourceParams> for EditSource {
    fn from(source: SourceParams) -> Self {
        Self {
            source,
            keep_marks: false,
            source_at: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OverlayDrag {
    Media(MediaId, (i64, i64)),
    Compound { compound: TimelineId, nested: bool },
}

impl OverlayDrag {
    pub(crate) fn media(self) -> Option<(MediaId, (i64, i64))> {
        match self {
            Self::Media(media, range) => Some((media, range)),
            Self::Compound { .. } => None,
        }
    }

    pub(crate) fn source(self) -> SourceParams {
        match self {
            Self::Media(media, range) => SourceParams {
                media: Some(media),
                range: Some(RangeSpec {
                    start: TimeSpec::Frames(range.0),
                    end: RangeEnd::At(TimeSpec::Frames(range.1)),
                }),
                ..Default::default()
            },
            Self::Compound { compound, nested } => compound_source(compound, nested),
        }
    }
}

pub(crate) fn page_edits(page: Page, action: Action) -> bool {
    match action {
        Action::FitToFill | Action::ReplaceClip => page == Page::Edit,
        Action::RippleOverwrite | Action::PlaceOnTop => page != Page::Audio,
        _ => true,
    }
}
