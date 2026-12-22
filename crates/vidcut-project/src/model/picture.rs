use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::*;

/// Where a clip's picture goes over the frame, and the effects on it:
/// footage, a still, an image sequence, a compound clip or a generator,
/// which has no effects. A field left out is at its usual value; at all of
/// them the picture goes into the frame by the scaling of the timeline. The
/// tracks below show wherever it doesn't cover the frame: in the bars around
/// a picture of another size, around it, where it is cropped and through its
/// soft edges and its opacity.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Picture {
    /// Where the middle of the whole picture goes before the zoom and the
    /// rotation, `[x, y]`, each from -3.5 to 4.5. `[0.5, 0.5]` is the middle
    /// of the frame. Each 1 from there moves the picture by its own width or
    /// height as its scaling maps it, before the zoom, with Y down. Thus a
    /// narrower picture moves less. With an anchor away from the middle, the
    /// zoom and the rotation then move the middle about the anchor. Usual:
    /// `[0.5, 0.5]`. An axis with keyframes plays them in its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 2]>,
    /// Position X keyframes (decision D75). X plays its own keyframes, and
    /// Y plays `position_y_keys`. Without keyframes, an axis keeps its value
    /// of `position`. Left out when X has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_keys: Vec<Keyframe>,
    /// Position Y keyframes, on frames of their own. Left out when Y has no
    /// keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub position_y_keys: Vec<Keyframe>,
    /// How much larger it is drawn across and down, about its anchor, `[x,
    /// y]`, each from 0 to 100. At 0, it does not show. Usual: `[1, 1]`.
    /// An axis with keyframes plays them in its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<[f64; 2]>,
    /// Zoom X keyframes (decision D75). X plays its own keyframes, and Y
    /// plays `zoom_y_keys`. Without keyframes, an axis keeps its value of
    /// `zoom`. Left out when X has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zoom_keys: Vec<Keyframe>,
    /// Zoom Y keyframes, on frames of their own. Left out when Y has no
    /// keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zoom_y_keys: Vec<Keyframe>,
    /// The Zoom link: `false` when it is off. Off, Zoom X and Zoom Y change
    /// apart in the Inspector. It changes no zoom. Left out when on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom_link: Option<bool>,
    /// Degrees it is turned counterclockwise about its anchor, from -100000
    /// to 100000. Usual: 0. With `rotation_keys`, the angle at a frame is
    /// that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<f64>,
    /// Rotation keyframes, in degrees (decision D75). Left out when the
    /// rotation has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotation_keys: Vec<Keyframe>,
    /// The point of the picture that the zoom and the rotation work about,
    /// `[x, y]` as fractions of the picture from its top left, as it shows
    /// after the flips, each from -3.5 to 4.5. A Dynamic Zoom does not move
    /// it. Usual: `[0.5, 0.5]`, the middle. With `anchor_keys`, the anchor
    /// point at a frame is that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<[f64; 2]>,
    /// Anchor point X keyframes (decision D92), one for X and Y: Y has a
    /// keyframe on each of their frames, in `anchor_y_keys`. Left out when
    /// the anchor point has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anchor_keys: Vec<Keyframe>,
    /// Anchor point Y keyframes, on the frames of `anchor_keys`. Left out
    /// with those keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anchor_y_keys: Vec<Keyframe>,
    /// Pitch about the middle of the picture, in its own axes, before the
    /// zoom and the rotation, from -1.5 to 1.5. Positive puts the top
    /// farther away. Usual: 0. With `pitch_keys`, the pitch at a frame is
    /// that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch: Option<f64>,
    /// Pitch keyframes, from -1.5 to 1.5 (decision D93). Left out when the
    /// pitch has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pitch_keys: Vec<Keyframe>,
    /// Yaw about the middle of the picture, in its own axes, before the
    /// zoom and the rotation, from -1.5 to 1.5. Positive puts the left
    /// closer. Usual: 0. With `yaw_keys`, the yaw at a frame is that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yaw: Option<f64>,
    /// Yaw keyframes, from -1.5 to 1.5 (decision D93). Left out when the
    /// yaw has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub yaw_keys: Vec<Keyframe>,
    /// Mirrored left to right.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_horizontal: bool,
    /// Mirrored top to bottom.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_vertical: bool,
    /// Turned off, the position, zoom, rotation, anchor, pitch, yaw and
    /// flips stay on the clip and do nothing. Usual: on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub transform_off: bool,
    /// What is cut off each side, as fractions of the source picture; the
    /// rest stays where it was. A side with keyframes takes its curve at
    /// the frame (`crop_left_keys` and the three beside it).
    #[serde(default, skip_serializing_if = "Crop::is_none")]
    pub crop: Crop,
    /// Crop Left keyframes, as fractions of the width (decision D75).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crop_left_keys: Vec<Keyframe>,
    /// Crop Right keyframes, as fractions of the width.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crop_right_keys: Vec<Keyframe>,
    /// Crop Top keyframes, as fractions of the height.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crop_top_keys: Vec<Keyframe>,
    /// Crop Bottom keyframes, as fractions of the height.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crop_bottom_keys: Vec<Keyframe>,
    /// How soft the edges of the crop are, from -100 to 100. Above 0, each
    /// cropped edge fades out over what it cuts off. Below 0, all four edges
    /// fade in over the picture, cropped or not. The fade is |softness| / 400
    /// of the width that its scaling gives the picture, before the zoom.
    /// Usual: 0. With `crop_softness_keys`, the softness at a frame is that
    /// curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_softness: Option<f64>,
    /// Crop Softness keyframes, from -100 to 100 (decision D75).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crop_softness_keys: Vec<Keyframe>,
    /// Turned off, the crop and its softness stay on the clip and do
    /// nothing. Usual: on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub crop_off: bool,
    /// Radial lens distortion correction, from -1 to 1. Negative corrects
    /// pincushion distortion; positive corrects barrel distortion. Usual: 0.
    /// With `distortion_keys`, the distortion at a frame is that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distortion: Option<f64>,
    /// Lens Correction distortion keyframes, from -1 to 1. Left out when the
    /// distortion has no keyframes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub distortion_keys: Vec<Keyframe>,
    /// Turned off, the lens distortion stays on the clip and does nothing.
    /// Usual: on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lens_correction_off: bool,
    /// How the picture goes into the frame before its crop and its
    /// transform: its size and its place about the middle of the frame.
    /// Left out at `project`, the scaling of the timeline.
    #[serde(default, skip_serializing_if = "ClipScaling::is_project")]
    pub scaling: ClipScaling,
    /// The resize filter for this clip's scaled picture. Left out at
    /// `project`, the filter of the timeline.
    #[serde(default, skip_serializing_if = "ClipResizeFilter::is_project")]
    pub resize_filter: ClipResizeFilter,
    /// A slow push or pull and pan across the clip, from a start box to an
    /// end box. Usual: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic_zoom: Option<DynamicZoom>,
    /// How it mixes with the tracks below. Usual: `normal`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composite_mode: Option<CompositeMode>,
    /// How much of it shows over the tracks below, from 0 (none) to 1 (all
    /// of it): the mix of its composite mode, faded over them. Usual: 1.
    /// With `opacity_keys`, the opacity at a frame is that curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// Opacity keyframes, from 0 to 1 (decision D75).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opacity_keys: Vec<Keyframe>,
    /// The effects on the picture, in the order they work. Left out when it
    /// has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    /// The nodes that work on the clip's own picture, before its crop, its
    /// transform and its effects. Left out, the picture comes as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composition: Option<Composition>,
    /// The grade of its colors, after its effects and before its composite
    /// mode and its opacity. Left out at its usual value: one corrector at
    /// its usual values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<Grade>,
    /// The values of its stabilization and the correction that
    /// `picture.stabilize` made. The correction moves the cropped picture,
    /// before its transform and its Dynamic Zoom. Left out at the usual
    /// values with no correction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stabilization: Option<Stabilization>,
    /// The frame rate that its composition, its stabilization and the mattes
    /// of its grade count their frames at, on a compound clip or an
    /// adjustment clip that came from a timeline of another rate. A clip of
    /// a file counts the frames of the file. Left out at the rate of the
    /// timeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<Rational>,
    /// The Input Sizing of the Color page: a transform of the picture
    /// after its transform and its stabilization, before its effects and
    /// its grade. Left out at the usual values with no keyframes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_sizing: Option<InputSizing>,
    /// The Pre-Clip grade of the color group of the clip, before its
    /// effects. Only a render plan has it, from the group: a clip leaves it
    /// out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_clip_grade: Option<Grade>,
    /// A tracked motion path on another clip that this clip's picture or title
    /// follows. Left out when it follows none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<PathFollow>,
}

/// The stabilization of a clip's picture.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stabilization {
    #[serde(flatten)]
    pub values: Stabilizing,
    /// Turned off, the correction stays on the clip and does nothing.
    /// Usual: on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// The correction that `picture.stabilize` made, with the values that
    /// it used. A change of a value changes nothing until
    /// `picture.stabilize` runs again. Left out before it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<Stabilized>,
}

/// The values that set how `picture.stabilize` steadies a picture. Each is
/// left out at its usual value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stabilizing {
    /// The motion that the analysis finds and takes out. Usual:
    /// `perspective`.
    #[serde(default, skip_serializing_if = "StabilizeMode::is_usual")]
    pub mode: StabilizeMode,
    /// On, the picture holds the view of the first frame. The cropping
    /// ratio, the smoothing and the strength do nothing. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub camera_lock: bool,
    /// On, the picture is zoomed so that no edge shows in the frame. Usual:
    /// on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub zoom: bool,
    /// The share of the width and the height of the picture that stays in
    /// the frame at the most, from 0.25 to 1. Lower values allow more
    /// correction and more zoom. At 1 there is no correction. Usual: 0.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cropping_ratio: Option<f64>,
    /// How smooth the camera path becomes, from 0.25 to 1. Higher values
    /// take out slower motion too. Usual: 0.25.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<f64>,
    /// How much of the correction the picture gets, from -1 to 1. At 0 it
    /// gets none. Below 0 the motion grows. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
}

impl Default for Stabilizing {
    fn default() -> Self {
        Self {
            mode: StabilizeMode::default(),
            camera_lock: false,
            zoom: true,
            cropping_ratio: None,
            smooth: None,
            strength: None,
        }
    }
}

impl Stabilizing {
    pub const CROPPING_RATIO: (f64, f64) = (0.25, 1.0);
    pub const SMOOTH: (f64, f64) = (0.25, 1.0);
    pub const STRENGTH: (f64, f64) = (-1.0, 1.0);
    pub const USUAL_CROPPING_RATIO: f64 = 0.5;
    pub const USUAL_SMOOTH: f64 = 0.25;
    pub const USUAL_STRENGTH: f64 = 1.0;

    pub fn cropping_ratio(&self) -> f64 {
        self.cropping_ratio.unwrap_or(Self::USUAL_CROPPING_RATIO)
    }

    pub fn smooth(&self) -> f64 {
        self.smooth.unwrap_or(Self::USUAL_SMOOTH)
    }

    pub fn strength(&self) -> f64 {
        self.strength.unwrap_or(Self::USUAL_STRENGTH)
    }

    pub fn normal(self) -> Self {
        Self {
            cropping_ratio: self
                .cropping_ratio
                .filter(|v| *v != Self::USUAL_CROPPING_RATIO),
            smooth: self.smooth.filter(|v| *v != Self::USUAL_SMOOTH),
            strength: self.strength.filter(|v| *v != Self::USUAL_STRENGTH),
            ..self
        }
    }

    pub(crate) fn is_usual(&self) -> bool {
        self.normal() == Self::default()
    }
}

/// The motion that a stabilization finds and takes out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StabilizeMode {
    /// Moves, turns, zooms and the perspective of the camera.
    #[default]
    Perspective,
    /// Moves, turns and zooms of the camera.
    Similarity,
    /// Moves of the camera across and up and down.
    Translation,
}

impl StabilizeMode {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Perspective => "perspective",
            Self::Similarity => "similarity",
            Self::Translation => "translation",
        }
    }
}

impl StabilizeMode {
    pub const ALL: [Self; 3] = [Self::Perspective, Self::Similarity, Self::Translation];

    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Perspective => "perspective",
            Self::Similarity => "similarity",
            Self::Translation => "translation",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Perspective => "Perspective",
            Self::Similarity => "Similarity",
            Self::Translation => "Translation",
        }
    }
}

/// The correction of each frame of the source that a stabilization made.
/// The source is the file of a clip, or the content of a compound clip.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct Stabilized {
    /// The values that made it.
    #[serde(flatten)]
    pub with: Stabilizing,
    /// The frame of the source of the first correction. The frames before it
    /// take the first correction, and the frames after the last take the
    /// last.
    pub first: i64,
    /// One correction for each frame, from `first`: the map from a point
    /// of the corrected picture to the point of the picture that shows
    /// there, `[a, b, c, d, e, f, g, h]` of the matrix `[[a, b, c], [d, e,
    /// f], [g, h, 1]]`, in fractions of the picture from its top left.
    pub frames: Arc<Vec<[f32; 8]>>,
}

impl PartialEq for Stabilized {
    fn eq(&self, other: &Self) -> bool {
        self.with == other.with
            && self.first == other.first
            && (Arc::ptr_eq(&self.frames, &other.frames) || self.frames == other.frames)
    }
}

impl std::fmt::Debug for Stabilized {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let numbers = self.frames.iter().flatten().map(|&v| f64::from(v));
        f.debug_struct("Stabilized")
            .field("with", &self.with)
            .field("first", &self.first)
            .field("frames", &self.frames.len())
            .field("digest", &crate::motion::numbers_digest(numbers))
            .finish()
    }
}

impl Stabilized {
    pub fn at(&self, frame: i64) -> Option<[f32; 8]> {
        let last = self.frames.len().checked_sub(1)?;
        let i = (frame - self.first).clamp(0, last as i64) as usize;
        self.frames.get(i).copied()
    }
}

impl Stabilization {
    pub fn is_usual(&self) -> bool {
        self.values.is_usual() && !self.off && self.made.is_none()
    }

    pub fn working(&self) -> Option<&Stabilized> {
        self.made.as_ref().filter(|_| !self.off)
    }

    pub fn ready(&self) -> bool {
        self.made
            .as_ref()
            .is_some_and(|m| m.with.normal() == self.values.normal())
    }
}

/// The Input Sizing of a clip's picture: its values and its keyframes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InputSizing {
    /// The values before the first keyframe, and with no keyframes.
    #[serde(flatten)]
    pub values: Sizing,
    /// The keyframes of the Sizing track, sorted, one on a frame at most.
    /// Each holds every value. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<SizingKey>,
}

/// The values of an Input Sizing. Each is left out at its usual value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sizing {
    /// How far the picture moves to the right, in widths of the frame,
    /// after the zoom, the rotation and the flips. Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f64,
    /// How far the picture moves up, in heights of the frame, after the
    /// zoom, the rotation and the flips. Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tilt: f64,
    /// How much larger the picture is drawn about the middle of the frame,
    /// from 0.25 to 4. Usual: 1.
    #[serde(default = "Sizing::unit", skip_serializing_if = "Sizing::is_unit")]
    pub zoom: f64,
    /// Degrees the picture turns clockwise about the middle of the frame.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotate: f64,
    /// How much wider the picture is drawn, from 0.25 to 4. Usual: 1.
    #[serde(default = "Sizing::unit", skip_serializing_if = "Sizing::is_unit")]
    pub width: f64,
    /// How much taller the picture is drawn, from 0.25 to 4. Usual: 1.
    #[serde(default = "Sizing::unit", skip_serializing_if = "Sizing::is_unit")]
    pub height: f64,
    /// Forward and backward lean about the horizontal middle, from -1.5 to
    /// 1.5. Positive pitch puts the top farther away. Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pitch: f64,
    /// Side-to-side lean about the vertical middle, from -1.5 to 1.5.
    /// Positive yaw puts the left closer. Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub yaw: f64,
    /// The picture is mirrored left to right. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_horizontal: bool,
    /// The picture is turned upside down. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_vertical: bool,
}

impl Default for Sizing {
    fn default() -> Self {
        Self {
            pan: 0.0,
            tilt: 0.0,
            zoom: 1.0,
            rotate: 0.0,
            width: 1.0,
            height: 1.0,
            pitch: 0.0,
            yaw: 0.0,
            flip_horizontal: false,
            flip_vertical: false,
        }
    }
}

impl Sizing {
    pub const SCALE: (f64, f64) = (0.25, 4.0);
    pub const REACH: f64 = 4.0;

    fn unit() -> f64 {
        1.0
    }

    fn is_unit(v: &f64) -> bool {
        *v == 1.0
    }

    pub(crate) fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    fn largest_scale(&self) -> f64 {
        self.zoom * self.width.max(self.height)
    }
}

/// A keyframe of the Input Sizing: every value on one frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SizingKey {
    /// The source frame, counted as the `frame` of a `Keyframe` is.
    pub frame: i64,
    pub kind: GradeKeyKind,
    /// How the blend to the next keyframe starts, from 0 to 10, as the
    /// `start` of a grade keyframe.
    pub start: u8,
    /// How the blend to the next keyframe ends, from 0 to 10, as the `end`
    /// of a grade keyframe.
    pub end: u8,
    /// The values on this frame. The numbers blend into those of the next
    /// keyframe. The flips change on the frame of the next keyframe.
    #[serde(default, skip_serializing_if = "Sizing::is_usual")]
    pub values: Sizing,
}

impl InputSizing {
    pub fn is_usual(&self) -> bool {
        self.values.is_usual() && self.keys.is_empty()
    }

    pub(crate) fn changes(&self) -> bool {
        !self.values.is_usual() || self.keys.iter().any(|k| !k.values.is_usual())
    }

    pub fn largest_scale(&self) -> f64 {
        (self.keys.iter().map(|k| &k.values))
            .chain(std::iter::once(&self.values))
            .fold(0.0_f64, |m, v| m.max(v.largest_scale()))
    }
}

/// Dynamic Zoom: the part of the picture that fills its place goes from
/// the `start` box on the clip's first frame to the `end` box a frame
/// after its last, along the `ease`. The picture is drawn larger about the
/// box's middle, which goes to the picture's middle, after the flips and
/// before the zoom, rotation and position. Turned on, it is a pull out: a
/// start box 0.8 of the picture and an end box all of it, both in the
/// middle, `linear`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DynamicZoom {
    pub start: ZoomBox,
    pub end: ZoomBox,
    /// How it speeds up and slows down. Usual: `linear`.
    #[serde(default, skip_serializing_if = "Ease::is_linear")]
    pub ease: Ease,
}

/// A box of a Dynamic Zoom, the picture's shape.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ZoomBox {
    /// Its middle, `[x, y]` as fractions of the picture from its top left,
    /// as it shows after the flips, each from -100 to 100: `[0.5, 0.5]` is
    /// the picture's middle.
    pub center: [f64; 2],
    /// Its width and height as a fraction of the picture's, from 1/100 to
    /// 100.
    pub size: f64,
}

/// How a Dynamic Zoom goes from its start box to its end box, with `t` the
/// share of the clip played, from 0 to 1. On a keyframe, the handles it
/// gets: flat, a third of the way to the keyframe before (In) or after
/// (Out).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ease {
    /// At one speed: `t`. On a keyframe: no handles.
    #[default]
    Linear,
    /// Slow at first: `t²`. On a keyframe: an In handle.
    EaseIn,
    /// Slow at the end: `1 − (1 − t)²`. On a keyframe: an Out handle.
    EaseOut,
    /// Slow at both ends: `3t² − 2t³`. On a keyframe: both handles.
    EaseInOut,
}

impl Ease {
    pub const ALL: [Ease; 4] = [Ease::Linear, Ease::EaseIn, Ease::EaseOut, Ease::EaseInOut];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::EaseIn => "ease_in",
            Self::EaseOut => "ease_out",
            Self::EaseInOut => "ease_in_out",
        }
    }

    pub fn is_linear(&self) -> bool {
        *self == Self::Linear
    }

    pub fn backward(self) -> Self {
        match self {
            Self::EaseIn => Self::EaseOut,
            Self::EaseOut => Self::EaseIn,
            other => other,
        }
    }

    pub fn of(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::EaseIn => t * t,
            Self::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            Self::EaseInOut => t * t * (3.0 - 2.0 * t),
        }
    }
}

impl Default for DynamicZoom {
    fn default() -> Self {
        Self {
            start: ZoomBox {
                center: Picture::MIDDLE,
                size: 0.8,
            },
            end: ZoomBox {
                center: Picture::MIDDLE,
                size: 1.0,
            },
            ease: Ease::Linear,
        }
    }
}

impl DynamicZoom {
    pub const REACH: f64 = 100.0;
    pub const SIZE: (f64, f64) = (0.01, 100.0);

    pub fn at(&self, t: f64) -> ZoomBox {
        let e = self.ease.of(t);
        let (a, b) = (self.start, self.end);
        let mix = |x: f64, y: f64| x + (y - x) * e;
        ZoomBox {
            center: [mix(a.center[0], b.center[0]), mix(a.center[1], b.center[1])],
            size: mix(a.size, b.size),
        }
    }

    pub fn swapped(&self) -> Self {
        Self {
            start: self.end,
            end: self.start,
            ease: self.ease,
        }
    }

    pub fn closest(&self) -> f64 {
        self.start.size.min(self.end.size)
    }
}

/// What is cut off each side of a picture, as fractions of its width
/// (`left`, `right`) and height (`top`, `bottom`), each from 0 to 1. When
/// two opposite sides meet, it does not show. Usual: 0.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Crop {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub left: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub right: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub top: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub bottom: f64,
}

impl Crop {
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }

    pub fn sides(&self) -> [f64; 4] {
        [self.left, self.right, self.top, self.bottom]
    }
}

/// How a layer or effect blends with what lies beneath it, in R'G'B',
/// with `a` the source color and `b` the color below. Usual: `normal`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    /// `a`.
    #[default]
    Normal,
    /// `a + b`.
    Add,
    /// `b − a`.
    Subtract,
    /// `|a − b|`.
    Difference,
    /// `a × b`.
    Multiply,
    /// `1 − (1 − a)(1 − b)`.
    Screen,
    /// `2ab` where `b` is up to 0.5, else `1 − 2(1 − a)(1 − b)`.
    Overlay,
    /// `2ab` where `a` is up to 0.5, else `1 − 2(1 − a)(1 − b)`.
    Hardlight,
    /// `b − (1 − 2a)b(1 − b)` where `a` is up to 0.5, else `b + (2a − 1)(d
    /// − b)`, with `d` = `√b`, or `((16b − 12)b + 4)b` where `b` is up to
    /// 0.25.
    Softlight,
    /// The lower of `a` and `b`.
    Darken,
    /// The higher of `a` and `b`.
    Lighten,
    /// `b / (1 − a)`; 1 where `a` is 1 or more.
    ColorDodge,
    /// `1 − (1 − b) / a`; 0 where `a` is 0 or less.
    ColorBurn,
    /// `a + b − 2ab`.
    Exclusion,
    /// The hue of `a`, with the colorfulness and the luma (BT.709) of `b`.
    Hue,
    /// The colorfulness of `a`, with the hue and the luma (BT.709) of `b`.
    Saturation,
    /// The chroma of `a`, with the luma (BT.601) of `b`.
    Color,
    /// The luma (BT.601) of `a`, with the chroma of `b`.
    Luminosity,
    /// `b / (a + 0.000001)`.
    Divide,
    /// `a + b`, as `add`.
    LinearDodge,
    /// `a + b − 1`, from 0.
    LinearBurn,
    /// `b + 2a − 1`.
    LinearLight,
    /// `color_burn` by `2a` where `a` is up to 0.5, else `color_dodge` by
    /// `2a − 1`.
    VividLight,
    /// The lower of `b` and `2a` where `a` is below 0.5, else the higher of
    /// `b` and `2a − 1`.
    PinLight,
    /// 1 where `a + b` is 1 or more, else 0.
    HardMix,
    /// `a` where the sum of its channels is at least that of `b`, else `b`.
    LighterColor,
    /// `a` where the sum of its channels is at most that of `b`, else `b`.
    DarkerColor,
}

impl BlendMode {
    pub const ALL: [BlendMode; 27] = [
        Self::Normal,
        Self::Add,
        Self::Subtract,
        Self::Difference,
        Self::Multiply,
        Self::Screen,
        Self::Overlay,
        Self::Hardlight,
        Self::Softlight,
        Self::Darken,
        Self::Lighten,
        Self::ColorDodge,
        Self::ColorBurn,
        Self::Exclusion,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
        Self::Divide,
        Self::LinearDodge,
        Self::LinearBurn,
        Self::LinearLight,
        Self::VividLight,
        Self::PinLight,
        Self::HardMix,
        Self::LighterColor,
        Self::DarkerColor,
    ];

    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0) as u32
    }

    pub(crate) fn is_normal(&self) -> bool {
        *self == Self::Normal
    }
}

impl From<BlendMode> for CompositeMode {
    fn from(mode: BlendMode) -> Self {
        match mode {
            BlendMode::Normal => Self::Normal,
            BlendMode::Add => Self::Add,
            BlendMode::Subtract => Self::Subtract,
            BlendMode::Difference => Self::Difference,
            BlendMode::Multiply => Self::Multiply,
            BlendMode::Screen => Self::Screen,
            BlendMode::Overlay => Self::Overlay,
            BlendMode::Hardlight => Self::Hardlight,
            BlendMode::Softlight => Self::Softlight,
            BlendMode::Darken => Self::Darken,
            BlendMode::Lighten => Self::Lighten,
            BlendMode::ColorDodge => Self::ColorDodge,
            BlendMode::ColorBurn => Self::ColorBurn,
            BlendMode::Exclusion => Self::Exclusion,
            BlendMode::Hue => Self::Hue,
            BlendMode::Saturation => Self::Saturation,
            BlendMode::Color => Self::Color,
            BlendMode::Luminosity => Self::Luminosity,
            BlendMode::Divide => Self::Divide,
            BlendMode::LinearDodge => Self::LinearDodge,
            BlendMode::LinearBurn => Self::LinearBurn,
            BlendMode::LinearLight => Self::LinearLight,
            BlendMode::VividLight => Self::VividLight,
            BlendMode::PinLight => Self::PinLight,
            BlendMode::HardMix => Self::HardMix,
            BlendMode::LighterColor => Self::LighterColor,
            BlendMode::DarkerColor => Self::DarkerColor,
        }
    }
}

/// How a picture mixes with the tracks below it, on each channel of their
/// code values from 0 (black) to 1 (white): `a` is the picture, `b` is
/// what is below it. Results above 1 and below 0 are kept for the opacity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CompositeMode {
    /// `a`.
    #[default]
    Normal,
    /// `a + b`.
    Add,
    /// `b − a`.
    Subtract,
    /// `|a − b|`.
    Difference,
    /// `a × b`.
    Multiply,
    /// `1 − (1 − a)(1 − b)`.
    Screen,
    /// `2ab` where `b` is up to 0.5, else `1 − 2(1 − a)(1 − b)`.
    Overlay,
    /// `2ab` where `a` is up to 0.5, else `1 − 2(1 − a)(1 − b)`.
    Hardlight,
    /// `b − (1 − 2a)b(1 − b)` where `a` is up to 0.5, else `b + (2a − 1)(d
    /// − b)`, with `d` = `√b`, or `((16b − 12)b + 4)b` where `b` is up to
    /// 0.25.
    Softlight,
    /// The lower of `a` and `b`.
    Darken,
    /// The higher of `a` and `b`.
    Lighten,
    /// `b / (1 − a)`; 1 where `a` is 1 or more.
    ColorDodge,
    /// `1 − (1 − b) / a`; 0 where `a` is 0 or less.
    ColorBurn,
    /// `a + b − 2ab`.
    Exclusion,
    /// The hue of `a`, with the colorfulness and the luma (BT.709) of `b`.
    Hue,
    /// The colorfulness of `a`, with the hue and the luma (BT.709) of `b`.
    Saturation,
    /// The chroma of `a`, with the luma (BT.601) of `b`.
    Color,
    /// The luma (BT.601) of `a`, with the chroma of `b`.
    Luminosity,
    /// `b / (a + 0.000001)`.
    Divide,
    /// `a + b`, as `add`.
    LinearDodge,
    /// `a + b − 1`, from 0.
    LinearBurn,
    /// `b + 2a − 1`.
    LinearLight,
    /// `color_burn` by `2a` where `a` is up to 0.5, else `color_dodge` by
    /// `2a − 1`.
    VividLight,
    /// The lower of `b` and `2a` where `a` is below 0.5, else the higher of
    /// `b` and `2a − 1`.
    PinLight,
    /// 1 where `a + b` is 1 or more, else 0.
    HardMix,
    /// `a` where the sum of its channels is at least that of `b`, else `b`.
    LighterColor,
    /// `a` where the sum of its channels is at most that of `b`, else `b`.
    DarkerColor,
    /// Takes its transparency from the mask clip or clips directly below it.
    Foreground,
    /// Supplies its alpha channel as a mask to a `foreground` clip above it.
    Alpha,
    /// Supplies its inverted alpha channel as a mask to a `foreground` clip
    /// above it.
    InvertedAlpha,
    /// Supplies its BT.709 luma as a mask to a `foreground` clip above it.
    Lum,
    /// Supplies its inverted BT.709 luma as a mask to a `foreground` clip above
    /// it.
    InvertedLum,
}

impl CompositeMode {
    pub const ALL: [CompositeMode; 32] = [
        Self::Normal,
        Self::Add,
        Self::Subtract,
        Self::Difference,
        Self::Multiply,
        Self::Screen,
        Self::Overlay,
        Self::Hardlight,
        Self::Softlight,
        Self::Darken,
        Self::Lighten,
        Self::ColorDodge,
        Self::ColorBurn,
        Self::Exclusion,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
        Self::Divide,
        Self::LinearDodge,
        Self::LinearBurn,
        Self::LinearLight,
        Self::VividLight,
        Self::PinLight,
        Self::HardMix,
        Self::LighterColor,
        Self::DarkerColor,
        Self::Foreground,
        Self::Alpha,
        Self::InvertedAlpha,
        Self::Lum,
        Self::InvertedLum,
    ];

    pub const FOREGROUND: u32 = 27;

    pub fn code(self) -> u32 {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0) as u32
    }

    pub fn of_code(code: u32) -> Option<Self> {
        Self::ALL.get(usize::try_from(code).ok()?).copied()
    }

    pub fn is_normal(&self) -> bool {
        *self == Self::Normal
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Add => "add",
            Self::Subtract => "subtract",
            Self::Difference => "difference",
            Self::Multiply => "multiply",
            Self::Screen => "screen",
            Self::Overlay => "overlay",
            Self::Hardlight => "hardlight",
            Self::Softlight => "softlight",
            Self::Darken => "darken",
            Self::Lighten => "lighten",
            Self::ColorDodge => "color_dodge",
            Self::ColorBurn => "color_burn",
            Self::Exclusion => "exclusion",
            Self::Hue => "hue",
            Self::Saturation => "saturation",
            Self::Color => "color",
            Self::Luminosity => "luminosity",
            Self::Divide => "divide",
            Self::LinearDodge => "linear_dodge",
            Self::LinearBurn => "linear_burn",
            Self::LinearLight => "linear_light",
            Self::VividLight => "vivid_light",
            Self::PinLight => "pin_light",
            Self::HardMix => "hard_mix",
            Self::LighterColor => "lighter_color",
            Self::DarkerColor => "darker_color",
            Self::Foreground => "foreground",
            Self::Alpha => "alpha",
            Self::InvertedAlpha => "inverted_alpha",
            Self::Lum => "lum",
            Self::InvertedLum => "inverted_lum",
        }
    }

    pub fn is_mask(self) -> bool {
        matches!(
            self,
            Self::Alpha | Self::InvertedAlpha | Self::Lum | Self::InvertedLum
        )
    }

    pub fn is_matte(self) -> bool {
        self == Self::Foreground || self.is_mask()
    }
}

/// Which of a picture's tools: `transform` (its position, zoom, rotation,
/// anchor, pitch, yaw and flips), `crop` (its sides and softness),
/// `lens_correction` (its distortion and keyframes), `dynamic_zoom`,
/// `composite` (its composite mode and opacity) or `stabilization` (its
/// values and its correction).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PictureTool {
    Transform,
    Crop,
    #[serde(rename = "lens_correction")]
    LensCorrection,
    #[serde(rename = "dynamic_zoom")]
    DynamicZoom,
    Composite,
    Composition,
    Stabilization,
}

impl Grade {
    pub fn on_timeline(&mut self, timeline: TimelineSpace) {
        for node in &mut self.nodes {
            if let Some(effect) = node.effect.as_mut()
                && let EffectKind::ColorSpaceTransform(t) = &mut effect.kind
            {
                *t = t.on_timeline(timeline);
            }
            if let Some(inner) = node.tool.compound_mut() {
                inner.on_timeline(timeline);
            }
        }
        for layer in &mut self.layers {
            layer.on_timeline(timeline);
        }
    }
}

impl Picture {
    pub fn on_timeline(&mut self, timeline: TimelineSpace) {
        let nodes = (self.composition.iter_mut())
            .flat_map(|c| &mut c.nodes)
            .filter_map(|n| match &mut n.tool {
                Tool::Effect(kind) => Some(kind),
                _ => None,
            });
        for kind in self.effects.iter_mut().map(|e| &mut e.kind).chain(nodes) {
            if let EffectKind::ColorSpaceTransform(t) = kind {
                *t = t.on_timeline(timeline);
            }
        }
        if let Some(g) = self.grade.as_mut() {
            g.on_timeline(timeline);
        }
        if let Some(g) = self.pre_clip_grade.as_mut() {
            g.on_timeline(timeline);
        }
    }

    pub const MIDDLE: [f64; 2] = [0.5, 0.5];
    pub const REACH: f64 = 4.0;
    pub const ZOOM: (f64, f64) = (0.0, 100.0);
    pub const TURNS: f64 = 100_000.0;
    pub const LEAN: f64 = 1.5;
    pub const SOFT: f64 = 100.0;
    pub const DISTORTION: f64 = 1.0;

    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn place(&self) -> [f64; 2] {
        self.position.unwrap_or(Self::MIDDLE)
    }

    pub fn scale(&self) -> [f64; 2] {
        self.zoom.unwrap_or([1.0, 1.0])
    }

    pub fn turn(&self) -> f64 {
        self.rotation.unwrap_or(0.0)
    }

    pub fn pivot(&self) -> [f64; 2] {
        self.anchor.unwrap_or(Self::MIDDLE)
    }

    pub fn pitch(&self) -> f64 {
        self.pitch.unwrap_or(0.0)
    }

    pub fn yaw(&self) -> f64 {
        self.yaw.unwrap_or(0.0)
    }

    pub fn softness(&self) -> f64 {
        self.crop_softness.unwrap_or(0.0)
    }

    pub fn distortion(&self) -> f64 {
        self.distortion.unwrap_or(0.0)
    }

    pub fn opaque(&self) -> f64 {
        self.opacity.unwrap_or(1.0)
    }

    pub fn mode(&self) -> CompositeMode {
        self.composite_mode.unwrap_or_default()
    }
}

pub fn cleared(old: &Picture, tool: PictureTool) -> Picture {
    let old = old.clone();
    match tool {
        PictureTool::Transform => Picture {
            transform_off: old.transform_off,
            crop_off: old.crop_off,
            crop: old.crop,
            crop_left_keys: old.crop_left_keys,
            crop_right_keys: old.crop_right_keys,
            crop_top_keys: old.crop_top_keys,
            crop_bottom_keys: old.crop_bottom_keys,
            crop_softness: old.crop_softness,
            crop_softness_keys: old.crop_softness_keys,
            distortion: old.distortion,
            distortion_keys: old.distortion_keys,
            lens_correction_off: old.lens_correction_off,
            dynamic_zoom: old.dynamic_zoom,
            composite_mode: old.composite_mode,
            opacity: old.opacity,
            opacity_keys: old.opacity_keys,
            effects: old.effects,
            composition: old.composition,
            grade: old.grade,
            scaling: old.scaling,
            resize_filter: old.resize_filter,
            stabilization: old.stabilization,
            rate: old.rate,
            input_sizing: old.input_sizing,
            follow: old.follow,
            ..Picture::default()
        },
        PictureTool::Crop => {
            let mut kept = Picture {
                crop: Crop::default(),
                crop_softness: None,
                ..old
            };
            kept.clear_crop_keys();
            kept
        }
        PictureTool::LensCorrection => Picture {
            distortion: None,
            distortion_keys: Vec::new(),
            ..old
        },
        PictureTool::Composition => Picture {
            composition: None,
            ..old
        },
        PictureTool::DynamicZoom => Picture {
            dynamic_zoom: None,
            ..old
        },
        PictureTool::Composite => Picture {
            composite_mode: None,
            opacity: None,
            opacity_keys: Vec::new(),
            ..old
        },
        PictureTool::Stabilization => Picture {
            stabilization: None,
            ..old
        },
    }
}

pub fn working(p: Picture) -> Picture {
    let mut p = p;
    if p.crop_off {
        p = cleared(&p, PictureTool::Crop);
    }
    if p.transform_off {
        p = cleared(&p, PictureTool::Transform);
    }
    if p.lens_correction_off {
        p = cleared(&p, PictureTool::LensCorrection);
    }
    p.transform_off = false;
    p.crop_off = false;
    p.lens_correction_off = false;
    p.stabilization = p
        .stabilization
        .and_then(|s| s.working().cloned())
        .map(|made| Stabilization {
            made: Some(made),
            ..Stabilization::default()
        });
    p
}
