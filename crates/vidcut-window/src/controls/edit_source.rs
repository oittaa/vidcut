use vidcut_commands::SourceParams;
use vidcut_project::time::TimeSpec;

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
