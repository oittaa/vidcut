use eframe::egui::{self, Color32, Pos2, RichText, Stroke, pos2};
use egui_phosphor::regular::DIAMOND;
use vidcut_project::keyframes::PictureValue;
use vidcut_project::model::{Clip, ClipScaling, KeyParam, Keyframe, Media, Project, Speed, Timed};
use vidcut_project::place::{crop_unit, mapped};

use crate::controls::theme;

pub(crate) fn picture_key(v: PictureValue) -> KeyParam {
    match v {
        PictureValue::Position => KeyParam::Position,
        PictureValue::Zoom => KeyParam::Zoom,
        PictureValue::Rotation => KeyParam::Rotation,
        PictureValue::Anchor => KeyParam::Anchor,
        PictureValue::Pitch => KeyParam::Pitch,
        PictureValue::Yaw => KeyParam::Yaw,
        PictureValue::CropLeft => KeyParam::CropLeft,
        PictureValue::CropRight => KeyParam::CropRight,
        PictureValue::CropTop => KeyParam::CropTop,
        PictureValue::CropBottom => KeyParam::CropBottom,
        PictureValue::CropSoftness => KeyParam::CropSoftness,
        PictureValue::Distortion => KeyParam::Distortion,
        PictureValue::Opacity => KeyParam::Opacity,
        PictureValue::PositionX => KeyParam::PositionX,
        PictureValue::PositionY => KeyParam::PositionY,
        PictureValue::ZoomX => KeyParam::ZoomX,
        PictureValue::ZoomY => KeyParam::ZoomY,
    }
}

pub(crate) fn key_diamond(on: bool) -> egui::Button<'static> {
    tinted_diamond(on, theme::KEY_ON)
}

pub(crate) fn tinted_diamond(on: bool, color: Color32) -> egui::Button<'static> {
    let icon = RichText::new(DIAMOND);
    let icon = if on { icon.color(color) } else { icon };
    egui::Button::selectable(on, icon).frame(false)
}

pub(crate) fn diamond(painter: &egui::Painter, at: Pos2, r: f32, color: Color32) {
    painter.add(egui::Shape::convex_polygon(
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shape {
    pub(crate) frame: [f64; 2],
    pub(crate) mapped: [f64; 2],
    pub(crate) crop: [f64; 2],
}

pub(crate) fn plain_shape(p: &Project) -> Shape {
    let frame = [f64::from(p.width().max(1)), f64::from(p.height().max(1))];
    Shape {
        frame,
        mapped: frame,
        crop: frame,
    }
}

pub(crate) fn shape(p: &Project, c: &Clip) -> Shape {
    let (w, h) = (p.width().max(1), p.height().max(1));
    let frame = [f64::from(w), f64::from(h)];
    let (mapped_size, crop) = p
        .clip_media(c)
        .and_then(|m| m.info.video.as_ref())
        .filter(|v| v.width > 0 && v.height > 0)
        .map_or((frame, frame), |v| {
            let sar = (v.sar[0], v.sar[1]);
            let scaling = c
                .picture
                .as_ref()
                .map_or(ClipScaling::Project, |q| q.scaling);
            let to = scaling.or(p.scaling());
            let [_, _, fw, fh] = mapped(to, (v.width, v.height), sar, v.rotation, (w, h));
            let size = [fw.max(1.0), fh.max(1.0)];
            (size, crop_unit(size, sar, v.rotation))
        });
    Shape {
        frame,
        mapped: mapped_size,
        crop,
    }
}

pub(crate) fn takes_speed(p: Option<&Project>, c: &Clip) -> bool {
    c.takes_speed() && !p.and_then(|p| p.clip_media(c)).is_some_and(Media::is_still)
}

pub(crate) fn speed_keys(c: &Clip) -> Vec<Keyframe> {
    c.speed.as_ref().map(Speed::keyframes).unwrap_or_default()
}

pub(crate) fn speed_key_at(c: Timed<&Clip>, play: i64) -> bool {
    let u = c.content_at(play);
    speed_keys(&c).iter().any(|k| k.frame == u)
}

pub(crate) fn add_speed_key_why(clips: &[Timed<&Clip>], play: i64) -> Option<&'static str> {
    let under: Vec<&Timed<&Clip>> = clips
        .iter()
        .filter(|c| (c.start..c.end()).contains(&play))
        .collect();
    if under.is_empty() {
        return Some("Move the playhead over the clip");
    }
    if under.iter().all(|c| c.start == play) {
        return Some("Move the playhead past the clip's first frame");
    }
    if under
        .iter()
        .all(|c| c.start == play || speed_key_at(**c, play))
    {
        return Some("Already a speed keyframe here. Move the playhead.");
    }
    None
}
