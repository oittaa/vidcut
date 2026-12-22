use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Ease, EffectType, EffectValue, Handle, LowerThirdLine};

/// One value of one effect of a clip. `effect` counts from 0, in the order
/// of the clip's effects (`picture.get`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub struct EffectParam {
    pub effect: usize,
    pub value: EffectValue,
}

/// The value that keyframes set (decisions D75 and D81).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum KeyParam {
    /// The volume of a clip's sound, in dB.
    #[default]
    Volume,
    /// The pan of a clip's sound, from -100 to 100. A value past an end is
    /// set to that end.
    Pan,
    /// Position X and Y: on a clip, as `position` of `picture.set`; on a
    /// title, as fractions of the frame. On a clip, X and Y each play
    /// keyframes of their own, and a keyframe here is a frame of either.
    /// On a title, one keyframe holds both.
    Position,
    /// Zoom X and Y. One number in `value` sets both. On a clip, X and Y
    /// each play keyframes of their own, and a keyframe here is a frame of
    /// either. On a title, one keyframe holds both.
    Zoom,
    /// Position X alone, on a clip or a subtitle. Its keyframes are apart
    /// from those of Y. `keyframes.list` shows a clip's position in this
    /// form.
    PositionX,
    /// Position Y alone, as `position_x`.
    PositionY,
    /// Zoom X alone, on a clip or a subtitle. Its keyframes are apart from
    /// those of Y. `keyframes.list` shows a clip's zoom in this form.
    ZoomX,
    /// Zoom Y alone, as `zoom_x`.
    ZoomY,
    /// Rotation in degrees.
    Rotation,
    /// The anchor point X and Y, one keyframe for both, as fractions of
    /// the picture.
    Anchor,
    /// Pitch, from -1.5 to 1.5.
    Pitch,
    /// Yaw, from -1.5 to 1.5.
    Yaw,
    /// Crop Left, as a fraction of the width.
    CropLeft,
    /// Crop Right, as a fraction of the width.
    CropRight,
    /// Crop Top, as a fraction of the height.
    CropTop,
    /// Crop Bottom, as a fraction of the height.
    CropBottom,
    /// Crop Softness, from -100 to 100.
    CropSoftness,
    /// Lens Correction distortion, from -1 to 1.
    Distortion,
    /// Opacity, from 0 to 1.
    Opacity,
    /// The speed of a clip (decision D48). A speed keyframe cuts the speed
    /// section under it in two, at its speed. Its removal makes the two
    /// sections one, at the speed between the keyframes on each side, and
    /// the clip keeps its length. It takes no `value` or handles:
    /// `speed.set` sets the speed of a section. `keyframes.set` gives it
    /// `linear` or `ease_in_out`, as `speed.ease` does. It does not move or
    /// copy.
    /// `keyframes.add` skips a clip that cannot take one at `at`, and
    /// fails only when no clip can.
    Speed,
    /// The source frame played at each timeline frame of a retimed clip.
    /// Shares its speed keyframes with `speed`: adding, removing or easing
    /// a keyframe acts on the clip's speed points.
    RetimeFrame,
    /// The position of a title's text, x and y, one keyframe for both. On a
    /// lower third: both lines together, or the lower line when the lines
    /// are apart.
    TextPosition,
    /// The zoom of a title's text, x and y, one keyframe for both. On a
    /// lower third: as `text_position`.
    TextZoom,
    /// The rotation of a title's text in degrees. On a lower third: as
    /// `text_position`.
    TextRotation,
    /// The position of the upper line of a lower third. The lines go apart.
    UpperPosition,
    /// The zoom of the upper line of a lower third. The lines go apart.
    UpperZoom,
    /// The rotation of the upper line of a lower third. The lines go apart.
    UpperRotation,
    /// The position of the lower line of a lower third. The lines go apart.
    LowerPosition,
    /// The zoom of the lower line of a lower third. The lines go apart.
    LowerZoom,
    /// The rotation of the lower line of a lower third. The lines go apart.
    LowerRotation,
    /// The Center X of a Four Color Gradient, from -1 to 1. A number past an
    /// end takes that end.
    CenterX,
    /// The Center Y of a Four Color Gradient, from -1 to 1. A number past an
    /// end takes that end.
    CenterY,
    /// The offset of a title's shadow, x and y, one keyframe for both, as
    /// fractions of the picture, right and down, from -4 to 4. The title needs
    /// a `shadow`.
    ShadowOffset,
    /// The blur of a title's shadow, a whole number from 1 to 100. The title
    /// needs a `shadow`.
    ShadowBlur,
    /// The opacity of a title's shadow, from 0 to 1 in steps of 0.01. The
    /// title needs a `shadow`.
    ShadowOpacity,
    /// The outline width of a title's background, whole pixels of the
    /// timeline from 0 to 30. The title needs a `shape`.
    BackgroundOutlineWidth,
    /// The width of a title's background, as a fraction of the picture width,
    /// from 0 to 2. The title needs a `shape`.
    BackgroundWidth,
    /// The height of a title's background, as a fraction of the picture
    /// height, from 0 to 2. The title needs a `shape`.
    BackgroundHeight,
    /// The corner radius of a title's background, as a fraction of the
    /// picture height, from 0 to 1. The title needs a `shape`.
    BackgroundCornerRadius,
    /// The center of a title's background, x and y, one keyframe for both, as
    /// fractions of the picture from the title's position, right and down,
    /// from -4 to 4. The title needs a `shape`.
    BackgroundCenter,
    /// The opacity of a title's background, from 0 to 1 in steps of 0.01. The
    /// title needs a `background`.
    BackgroundOpacity,
    /// The text size of a title, as a fraction of the picture height, from
    /// 1/1080 to 4096/1080. On a lower third, it is the size of both lines.
    TextSize,
    /// The tracking of a title, from -4096 to 4096, as `tracking` in `style`.
    /// A scroll has none.
    TextTracking,
    /// The line spacing of a title, in pixels of the timeline from -4096 to
    /// 4096. A scroll has none.
    TextLineSpacing,
    /// The outline width of a title's text, in pixels of the timeline from 0
    /// to 16.
    TextOutlineSize,
    /// A value of an effect, as `{"effect": 0, "value": "strength"}`. Its
    /// numbers are those of `effects.set`. One number of a color has a value
    /// of its own, for example `color_red`. A `position` or a `center` is one
    /// value with x and y, one keyframe for both, as `[0.5, 0.5]`.
    /// `keyframes.list` names it in the same form.
    #[serde(untagged)]
    Effect(EffectParam),
}

impl KeyParam {
    pub const ALL: [KeyParam; 42] = [
        KeyParam::Volume,
        KeyParam::Pan,
        KeyParam::ZoomX,
        KeyParam::ZoomY,
        KeyParam::PositionX,
        KeyParam::PositionY,
        KeyParam::Rotation,
        KeyParam::Anchor,
        KeyParam::Pitch,
        KeyParam::Yaw,
        KeyParam::CropLeft,
        KeyParam::CropRight,
        KeyParam::CropTop,
        KeyParam::CropBottom,
        KeyParam::CropSoftness,
        KeyParam::Distortion,
        KeyParam::Opacity,
        KeyParam::Speed,
        KeyParam::TextPosition,
        KeyParam::TextZoom,
        KeyParam::TextRotation,
        KeyParam::UpperPosition,
        KeyParam::UpperZoom,
        KeyParam::UpperRotation,
        KeyParam::LowerPosition,
        KeyParam::LowerZoom,
        KeyParam::LowerRotation,
        KeyParam::CenterX,
        KeyParam::CenterY,
        KeyParam::ShadowOffset,
        KeyParam::ShadowBlur,
        KeyParam::ShadowOpacity,
        KeyParam::BackgroundOutlineWidth,
        KeyParam::BackgroundWidth,
        KeyParam::BackgroundHeight,
        KeyParam::BackgroundCornerRadius,
        KeyParam::BackgroundCenter,
        KeyParam::BackgroundOpacity,
        KeyParam::TextSize,
        KeyParam::TextTracking,
        KeyParam::TextLineSpacing,
        KeyParam::TextOutlineSize,
    ];

    const STYLED: [(KeyParam, EffectValue); 13] = [
        (KeyParam::ShadowOffset, EffectValue::ShadowOffset),
        (KeyParam::ShadowBlur, EffectValue::ShadowBlur),
        (KeyParam::ShadowOpacity, EffectValue::ShadowOpacity),
        (
            KeyParam::BackgroundOutlineWidth,
            EffectValue::BackgroundOutlineWidth,
        ),
        (KeyParam::BackgroundWidth, EffectValue::BackgroundWidth),
        (KeyParam::BackgroundHeight, EffectValue::BackgroundHeight),
        (
            KeyParam::BackgroundCornerRadius,
            EffectValue::BackgroundCornerRadius,
        ),
        (KeyParam::BackgroundCenter, EffectValue::BackgroundCenter),
        (KeyParam::BackgroundOpacity, EffectValue::BackgroundOpacity),
        (KeyParam::TextSize, EffectValue::TextSize),
        (KeyParam::TextTracking, EffectValue::TextTracking),
        (KeyParam::TextLineSpacing, EffectValue::TextLineSpacing),
        (KeyParam::TextOutlineSize, EffectValue::TextOutlineSize),
    ];

    pub fn style_value(self) -> Option<EffectValue> {
        Self::STYLED
            .into_iter()
            .find_map(|(param, v)| (param == self).then_some(v))
    }

    pub fn is_speed(self) -> bool {
        matches!(self, Self::Speed | Self::RetimeFrame)
    }

    pub fn id(self) -> String {
        match self {
            Self::Volume => "volume".into(),
            Self::Pan => "pan".into(),
            Self::Position => "position".into(),
            Self::Zoom => "zoom".into(),
            Self::PositionX => "position_x".into(),
            Self::PositionY => "position_y".into(),
            Self::ZoomX => "zoom_x".into(),
            Self::ZoomY => "zoom_y".into(),
            Self::Rotation => "rotation".into(),
            Self::Anchor => "anchor".into(),
            Self::Pitch => "pitch".into(),
            Self::Yaw => "yaw".into(),
            Self::CropLeft => "crop_left".into(),
            Self::CropRight => "crop_right".into(),
            Self::CropTop => "crop_top".into(),
            Self::CropBottom => "crop_bottom".into(),
            Self::CropSoftness => "crop_softness".into(),
            Self::Distortion => "distortion".into(),
            Self::Opacity => "opacity".into(),
            Self::Speed => "speed".into(),
            Self::RetimeFrame => "retime_frame".into(),
            Self::TextPosition => "text_position".into(),
            Self::TextZoom => "text_zoom".into(),
            Self::TextRotation => "text_rotation".into(),
            Self::UpperPosition => "upper_position".into(),
            Self::UpperZoom => "upper_zoom".into(),
            Self::UpperRotation => "upper_rotation".into(),
            Self::LowerPosition => "lower_position".into(),
            Self::LowerZoom => "lower_zoom".into(),
            Self::LowerRotation => "lower_rotation".into(),
            Self::CenterX => "center_x".into(),
            Self::CenterY => "center_y".into(),
            Self::ShadowOffset => "shadow_offset".into(),
            Self::ShadowBlur => "shadow_blur".into(),
            Self::ShadowOpacity => "shadow_opacity".into(),
            Self::BackgroundOutlineWidth => "background_outline_width".into(),
            Self::BackgroundWidth => "background_width".into(),
            Self::BackgroundHeight => "background_height".into(),
            Self::BackgroundCornerRadius => "background_corner_radius".into(),
            Self::BackgroundCenter => "background_center".into(),
            Self::BackgroundOpacity => "background_opacity".into(),
            Self::TextSize => "text_size".into(),
            Self::TextTracking => "text_tracking".into(),
            Self::TextLineSpacing => "text_line_spacing".into(),
            Self::TextOutlineSize => "text_outline_size".into(),
            Self::Effect(e) => e.value.name(),
        }
    }

    pub fn of_style(v: EffectValue) -> Option<KeyParam> {
        Self::STYLED
            .into_iter()
            .find_map(|(param, value)| (value == v).then_some(param))
    }

    pub fn on_line(self) -> (KeyParam, Option<LowerThirdLine>) {
        match self {
            KeyParam::UpperPosition => (KeyParam::TextPosition, Some(LowerThirdLine::Upper)),
            KeyParam::UpperZoom => (KeyParam::TextZoom, Some(LowerThirdLine::Upper)),
            KeyParam::UpperRotation => (KeyParam::TextRotation, Some(LowerThirdLine::Upper)),
            KeyParam::LowerPosition => (KeyParam::TextPosition, Some(LowerThirdLine::Lower)),
            KeyParam::LowerZoom => (KeyParam::TextZoom, Some(LowerThirdLine::Lower)),
            KeyParam::LowerRotation => (KeyParam::TextRotation, Some(LowerThirdLine::Lower)),
            whole => (whole, None),
        }
    }

    pub fn for_line(self, line: LowerThirdLine) -> KeyParam {
        match (self, line) {
            (KeyParam::TextPosition, LowerThirdLine::Upper) => KeyParam::UpperPosition,
            (KeyParam::TextZoom, LowerThirdLine::Upper) => KeyParam::UpperZoom,
            (KeyParam::TextRotation, LowerThirdLine::Upper) => KeyParam::UpperRotation,
            (KeyParam::TextPosition, LowerThirdLine::Lower) => KeyParam::LowerPosition,
            (KeyParam::TextZoom, LowerThirdLine::Lower) => KeyParam::LowerZoom,
            (KeyParam::TextRotation, LowerThirdLine::Lower) => KeyParam::LowerRotation,
            (whole, _) => whole,
        }
    }

    pub fn of_text(v: crate::keyframes::PictureValue) -> Option<KeyParam> {
        match v {
            crate::keyframes::PictureValue::Position => Some(KeyParam::TextPosition),
            crate::keyframes::PictureValue::Zoom => Some(KeyParam::TextZoom),
            crate::keyframes::PictureValue::Rotation => Some(KeyParam::TextRotation),
            _ => None,
        }
    }

    pub fn on_text(self) -> bool {
        matches!(
            self.on_line().0,
            KeyParam::TextPosition | KeyParam::TextZoom | KeyParam::TextRotation
        )
    }
}

/// A keyframe value: one number, or x and y for position, zoom, the anchor
/// point and an effect's `position` or `center`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum KeyValue {
    /// One number.
    Scalar(f64),
    /// X then Y.
    Pair([f64; 2]),
}

/// A copied keyframe: what `keyframes.copy` returns and `keyframes.paste`
/// takes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CopiedKey {
    pub param: KeyParam,
    /// The kind of the effect, on a keyframe of an effect value. A paste puts
    /// the keyframe only on an effect of this kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<EffectType>,
    /// Timeline frames after the first copied keyframe.
    pub offset: i64,
    /// A number, or x and y for position, zoom, the anchor point and an
    /// effect's `position` or `center`.
    pub value: KeyValue,
    /// The ease. A paste sets its handles again for the new neighbors.
    /// Without it, the paste keeps the handles as they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<Ease>,
    /// The In handle, when the keyframe has one.
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub in_handle: Option<Handle>,
    /// The Out handle, when the keyframe has one.
    #[serde(rename = "out", default, skip_serializing_if = "Option::is_none")]
    pub out_handle: Option<Handle>,
    /// On `text_position`: the handle toward the keyframe before it, a
    /// point in the picture. A paste on a title keeps it as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_point: Option<[f64; 2]>,
    /// On `text_position`: the handle toward the keyframe after it, a
    /// point in the picture. A paste on a title keeps it as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_point: Option<[f64; 2]>,
}
