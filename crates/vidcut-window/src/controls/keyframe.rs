use eframe::egui::{self, Color32, Pos2, RichText, Shape, Stroke, pos2};
use egui_phosphor::regular::DIAMOND;

use crate::controls::theme;

pub(crate) fn key_diamond(on: bool) -> egui::Button<'static> {
    tinted_diamond(on, theme::KEY_ON)
}

pub(crate) fn tinted_diamond(on: bool, color: Color32) -> egui::Button<'static> {
    let icon = RichText::new(DIAMOND);
    let icon = if on { icon.color(color) } else { icon };
    egui::Button::selectable(on, icon).frame(false)
}

pub(crate) fn diamond(painter: &egui::Painter, at: Pos2, r: f32, color: Color32) {
    painter.add(Shape::convex_polygon(
        vec![
            pos2(at.x, at.y - r),
            pos2(at.x + r, at.y),
            pos2(at.x, at.y + r),
            pos2(at.x - r, at.y),
        ],
        color,
        Stroke::NONE,
    ));
}

pub(crate) fn dot(painter: &egui::Painter, at: Pos2, r: f32, color: Color32) {
    painter.circle_filled(at, r, color);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum KeyCmd {
    Add,
    Delete,
    DeleteAll,
}

impl KeyCmd {
    pub(crate) const ALL: [KeyCmd; 3] = [KeyCmd::Add, KeyCmd::Delete, KeyCmd::DeleteAll];

    pub(crate) fn label(self) -> &'static str {
        match self {
            KeyCmd::Add => "Add Keyframe",
            KeyCmd::Delete => "Delete Keyframe",
            KeyCmd::DeleteAll => "Delete All Keyframes",
        }
    }

    pub(crate) fn action(self) -> Option<vidcut_settings::shortcuts::Action> {
        match self {
            KeyCmd::Add => Some(vidcut_settings::shortcuts::Action::AddKeyframe),
            KeyCmd::Delete => Some(vidcut_settings::shortcuts::Action::DeleteKeyframe),
            KeyCmd::DeleteAll => None,
        }
    }
}
