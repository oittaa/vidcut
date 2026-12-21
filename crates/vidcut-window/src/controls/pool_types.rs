use eframe::egui::Key;
use vidcut_project::model::{MediaId, TimelineId};

#[derive(Clone)]
pub(crate) enum PoolHover {
    Media(MediaId, i64),
    Timeline(TimelineId, i64),
}

pub(crate) const NUMBER_KEYS: [Key; 9] = [
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
    Key::Num9,
];
