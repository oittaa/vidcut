use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{Ease, EffectType, EffectValue, Handle, LowerThirdLine};
use crate::time::TimeSpec;

use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyframesPick {
    pub clips: OneOrMany<ClipRef>,
    #[serde(default)]
    pub param: KeyParam,
    #[serde(default)]
    pub frames: Option<OneOrMany<i64>>,
    #[serde(default)]
    pub at: Option<OneOrMany<TimeSpec>>,
}

/// What Clear Track Automation gives the controls that had points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutomationClear {
    /// Their defaults: the fader at 0 dB, the pan at the middle, the mute
    /// off.
    Reset,
    /// Their values at the time `at` while the Automation button is on.
    /// While it is off, the values that they have.
    Hold,
}

/// The control that the row of an audio track shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutomationRow {
    /// The clips only.
    None,
    /// The fader.
    Fader,
    /// The pan.
    Pan,
    /// The mute.
    Mute,
}

impl AutomationRow {
    pub fn param(self) -> Option<crate::automation::Param> {
        use crate::automation::Param;
        match self {
            AutomationRow::None => None,
            AutomationRow::Fader => Some(Param::Fader),
            AutomationRow::Pan => Some(Param::Pan),
            AutomationRow::Mute => Some(Param::Mute),
        }
    }
}

/// The text under each picture of the Thumbnail timeline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipLabel {
    /// The codec of the clip's video. A clip with no media shows its name.
    #[default]
    Codec,
    /// The name of the clip.
    Name,
    /// The version of its grade in use, with `(L)` for a local version.
    Version,
}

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

    pub const STYLED: [(KeyParam, EffectValue); 13] = [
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

/// A step between keyframes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepType {
    /// The earlier value holds up to the frame before the later keyframe.
    In,
    /// The later value starts on the frame after the earlier keyframe.
    Out,
    /// No step: the curve between the keyframes.
    None,
}

impl StepType {
    pub fn step(self) -> Option<crate::model::KeyStep> {
        match self {
            Self::In => Some(crate::model::KeyStep::In),
            Self::Out => Some(crate::model::KeyStep::Out),
            Self::None => None,
        }
    }
}

/// How picked keyframes repeat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoopType {
    /// No repeat.
    None,
    /// Each repeat starts again from the first keyframe. The frame of the
    /// last keyframe shows the value of the first.
    Loop,
    /// The curve plays forward to the last keyframe, then back to the
    /// first.
    PingPong,
    /// Each repeat starts again from the first keyframe, and it adds the
    /// last keyframe's value less the first keyframe's value.
    Relative,
}

impl LoopType {
    pub fn repeat(self) -> Option<crate::model::KeyRepeat> {
        match self {
            Self::None => None,
            Self::Loop => Some(crate::model::KeyRepeat::Loop),
            Self::PingPong => Some(crate::model::KeyRepeat::PingPong),
            Self::Relative => Some(crate::model::KeyRepeat::Relative),
        }
    }
}

/// A stretch of keyframes: `about` stays, and each distance from it
/// grows by the factor `by`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyScale {
    /// A timeline frame for `time`, a value for `value`.
    pub about: f64,
    /// More than 0.
    pub by: f64,
}

/// A skew of keyframes inside a Shape Box: maps points in `[from_t, from_v]`
/// bilinearly into the quadrilateral given by `corners`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeySkew {
    /// Timeline frames `[left, right]` of the box before the skew.
    pub from_t: [f64; 2],
    /// Values `[bottom, top]` of the box before the skew.
    pub from_v: [f64; 2],
    /// Corners `[top_left, top_right, bottom_left, bottom_right]` after the
    /// skew, each `[time, value]`.
    pub corners: [[f64; 2]; 4],
}

/// The keyframes of one value to copy or cut.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyPicks {
    pub param: KeyParam,
    /// The source frames of the keyframes. Without them, every keyframe of
    /// the value.
    #[serde(default)]
    pub frames: Option<OneOrMany<i64>>,
}

/// The settings of a corrector: what `grade.copy` returns and
/// `grade.paste` takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CopiedNode {
    /// Its values before its first keyframe.
    pub values: crate::model::Corrector,
    /// Its keyframes, each on its frame from the start of the clip. Left
    /// out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<crate::model::GradeKey>,
    /// Left out when it has none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub on: bool,
    /// As `animated` of a grade node. Left out when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub animated: bool,
    /// As `key` of a grade node. Left out at its usual value.
    #[serde(default, skip_serializing_if = "crate::model::KeyOutput::is_usual")]
    pub key: crate::model::KeyOutput,
    /// As `key_input` of a grade node. Left out at its usual value.
    #[serde(default, skip_serializing_if = "crate::model::KeyInput::is_usual")]
    pub key_input: crate::model::KeyInput,
    /// As `qualifier` of a grade node. Left out at its usual value.
    #[serde(default, skip_serializing_if = "crate::model::Qualifier::is_usual")]
    pub qualifier: crate::model::Qualifier,
    /// As `windows` of a grade node. Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<crate::model::GradeWindow>,
    /// The effect in the corrector, with its keyframes shifted from the clip's
    /// start. Left out when the node has no effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<crate::model::Effect>,
    /// The shared node that the node is a copy of. A paste makes the
    /// target node a copy of it too. Left out when the node is not a copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<u64>,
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

impl KeyValue {
    pub fn pair(self) -> [f64; 2] {
        match self {
            KeyValue::Scalar(n) => [n, n],
            KeyValue::Pair(v) => v,
        }
    }

    pub fn scalar(self) -> Option<f64> {
        match self {
            KeyValue::Scalar(n) => Some(n),
            KeyValue::Pair(_) => None,
        }
    }
}

/// Which parameter tracks show in the Keyframes tab or the keyframe tray.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyframeFilter {
    /// Every parameter track of the clip.
    #[default]
    All,
    /// Only the tracks that have keyframes.
    Keyed,
    /// Every non-audio parameter track.
    Video,
    /// Only the parameters chosen in `params`.
    Selected,
}
