use crate::model::{ClipId, Grade, MediaId, SheetId, TrackId};

#[derive(Debug, Clone, PartialEq)]
pub enum PlanSpec {
    Flatten {
        sheet: SheetId,
        from: i64,
        to: i64,
        hear_ducking: bool,
    },
    FlattenVideo {
        sheet: SheetId,
        from: i64,
        to: i64,
    },
    OwnPicture {
        sheet: SheetId,
        clip: ClipId,
    },
    NodeInput {
        sheet: SheetId,
        clip: ClipId,
        node: String,
    },
    LensSource {
        sheet: SheetId,
        clip: ClipId,
    },
    SoundAlone {
        sheet: SheetId,
        clip: ClipId,
    },
    Solo {
        sheet: SheetId,
        clip: ClipId,
        pre: Option<Grade>,
        grade: Option<Grade>,
        effects: Option<usize>,
        from: i64,
        to: i64,
    },
    MediaSound {
        media: MediaId,
        stream: u32,
        channels: u16,
    },
    TranscriptMix {
        sheet: SheetId,
        from: i64,
        to: i64,
        tracks: Vec<TrackId>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SilentTarget {
    Media(MediaId),
    Clip(ClipId),
}
