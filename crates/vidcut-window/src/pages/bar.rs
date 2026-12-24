#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Item {
    Media,
    Library,
    Index,
    Keyframes,
    QuickExport,
    NoPreview,
    Jobs,
    Transcription,
    Mixer,
    Meters,
    Loudness,
    Inspector,
    Help,
    Palette,
    Layout,
    LayoutLock,
    FullScreen,
}

pub(crate) const LEFT: [Item; 5] = [
    Item::Media,
    Item::Library,
    Item::Index,
    Item::Keyframes,
    Item::QuickExport,
];

pub(crate) const RIGHT: [Item; 12] = [
    Item::NoPreview,
    Item::Jobs,
    Item::Transcription,
    Item::Mixer,
    Item::Meters,
    Item::Loudness,
    Item::Inspector,
    Item::Palette,
    Item::Help,
    Item::Layout,
    Item::LayoutLock,
    Item::FullScreen,
];

pub(crate) const SECOND: [Item; 5] = [
    Item::Media,
    Item::Keyframes,
    Item::Mixer,
    Item::Index,
    Item::Library,
];

pub(crate) const SECOND_VIEWERS: [Item; 5] = [
    Item::Index,
    Item::Mixer,
    Item::Media,
    Item::Keyframes,
    Item::Library,
];

pub(crate) const LEAVING: [Item; 17] = [
    Item::FullScreen,
    Item::Help,
    Item::Palette,
    Item::Layout,
    Item::LayoutLock,
    Item::Inspector,
    Item::Loudness,
    Item::Meters,
    Item::Mixer,
    Item::Keyframes,
    Item::Index,
    Item::Library,
    Item::Media,
    Item::Transcription,
    Item::QuickExport,
    Item::Jobs,
    Item::NoPreview,
];
