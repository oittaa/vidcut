use std::path::{Path, PathBuf};
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::generators::{Axis, Pattern};
use crate::model::{
    AlphaMode, Chart, Clip, ClipCache, ClipRetime, ClipScaling, ColorSpace, CompositeMode,
    Generator, Grade, Gradient, Keyframe, MatteTiming, Media, MediaFile, MediaUpscale, Picture,
    PictureTransition, Project, PushPreset, Retime, Settings, SlidePreset, SmoothMode, Title,
    Upscale,
};
use crate::motion::FollowedPath;
use crate::otio::transitions;
use crate::time::Rational;

use super::expand::mode_at;
use super::pace::{Pace, grid_slack, shown_frame, source_frame};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum VideoPiece {
    Source {
        media: String,
        #[serde(flatten)]
        path: MediaFile,
        /// Raw timestamp (s) of the media's first video frame (`o`).
        origin: f64,
        /// First source position, in project frames from `origin`.
        source_frame: i64,
        /// The part of a project frame from `source_frame` to its exact first
        /// position, from 0 up to 1.
        #[serde(default, skip_serializing_if = "zero_f64")]
        phase: f64,
        /// Frames of its media in one project frame: the media's rate over
        /// the project's. Frame `k` shows the media frame that plays at its
        /// exact position.
        #[serde(default = "Rational::one", skip_serializing_if = "Rational::is_one")]
        per_frame: Rational,
        frames: i64,
        /// Pictures that aren't a video file's frames.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<Image>,
        /// How it walks its source: frame `k` shows [`VideoPiece::position`].
        #[serde(default, skip_serializing_if = "Pace::is_normal")]
        pace: Pace,
        /// How its pictures' colors are read: the media's `color_space`.
        #[serde(default, skip_serializing_if = "ColorSpace::is_tagged")]
        color_space: ColorSpace,
        /// How its pictures' alpha channel is read: the media's `alpha_mode`.
        #[serde(default, skip_serializing_if = "AlphaMode::is_straight")]
        alpha_mode: AlphaMode,
        /// How its pictures are enlarged: the media's `upscale`, with
        /// the upscaler that its setting gives on this computer.
        #[serde(default, skip_serializing_if = "Upscale::is_off")]
        upscale: Upscale,
        /// How it makes a frame between two source frames: its clip's
        /// `retime`, or the project's, as it runs on this computer. Nearest
        /// when each frame lands on a source frame.
        #[serde(default, skip_serializing_if = "Retime::is_nearest")]
        retime: Retime,
        /// Where its picture goes over the frame: its clip's picture, then
        /// that of each compound clip it plays inside, outward. Empty, it
        /// covers the whole frame, its bars black.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        placed: Vec<Placed>,
        /// Its clip's Render Cache.
        #[serde(default, skip_serializing_if = "ClipCache::is_auto")]
        cache: ClipCache,
        /// Its track is out of the render cache's User mode.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        excluded: bool,
        /// Its frames are made frames of a placed picture, from the render
        /// cache: colors over the whole frame. `placed` gives their edges
        /// and alpha.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        made: Option<CacheFrames>,
        /// The `.cube`, `.vlt`, `.clf` or `.xml` file that its pictures go
        /// through just after their conversion into the timeline color space:
        /// its media's input LUT, or the project's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_lut: Option<PathBuf>,
        /// Resolved Camera Raw decode settings for a RAW media source. Left
        /// out for non-RAW media.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        camera_raw: Option<Box<crate::camera_raw::ResolvedCameraRaw>>,
    },
    /// A black frame.
    Black { frames: i64 },
    /// A generator's picture, made at the plan's size.
    Generated {
        frames: i64,
        picture: Generated,
        /// Where its picture goes over the frame, as a source's. Empty, it
        /// covers the whole frame.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        placed: Vec<Placed>,
        /// Its track is out of the render cache's User mode.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        excluded: bool,
    },
    /// An adjustment clip: processes the composited picture strictly below it.
    Adjustment {
        frames: i64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        placed: Vec<Placed>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        excluded: bool,
    },
    /// A compound clip or timeline-graded nested timeline as one picture of the
    /// frame size. Frame `k` is frame `skip + k` of its `pieces`. Past their
    /// end, their last frame stays.
    Flat {
        frames: i64,
        pieces: Arc<[VideoPiece]>,
        skip: i64,
        /// The compound clips that it plays inside.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        placed: Vec<Placed>,
        /// Its track is out of the render cache's User mode.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        excluded: bool,
        /// The nested timeline's own timeline grade, run on `pieces` before
        /// `placed`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeline_grade: Option<Box<Grade>>,
        /// Timeline frame corresponding to frame 0 of `pieces`, for keyed
        /// `timeline_grade`.
        #[serde(default, skip_serializing_if = "zero_i64")]
        grade_from: i64,
        /// How `timeline_grade` walks frames of the nested timeline from
        /// `grade_from`. Left out at 1x forward.
        #[serde(default, skip_serializing_if = "Pace::is_normal")]
        grade_pace: Pace,
    },
    /// Pictures over each other: `under`, then each of `over` on top of it,
    /// at its level while a dissolve plays (decision D50), each as long as
    /// the piece. `under` is a source, a generator's picture or black; each
    /// of `over` a source, a generator's picture or black.
    Mix {
        under: Box<VideoPiece>,
        over: Vec<Over>,
    },
}

/// What a [`VideoPiece::Generated`] shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Generated {
    /// One color: `[r, g, b]`, each from 0 to 255.
    SolidColor { color: [u8; 3] },
    /// Four colors from the corners. `frame` is the source frame of the
    /// piece's first frame when the gradient has keyframes, and 0 when not.
    FourColorGradient { gradient: Gradient, frame: i64 },
    /// A picture that a rule draws from the size of the timeline.
    Chart { chart: Chart },
    /// The picture of a clip whose media is out of the pool: Media Offline
    /// on dark red, in a 16:9 box in the middle of a black frame.
    Offline,
    /// A title's text, drawn at the size of the timeline on a clear picture.
    Title(Box<ShownTitle>),
}

impl Generated {
    pub fn of(g: &Generator, frame: i64) -> Option<Self> {
        match g {
            Generator::SolidColor { color } => Some(Self::SolidColor { color: *color }),
            Generator::FourColorGradient(gradient) => Some(Self::FourColorGradient {
                gradient: gradient.clone(),
                frame: if gradient.is_keyed() { frame } else { 0 },
            }),
            other => other.chart().map(|chart| Self::Chart { chart }),
        }
    }

    pub fn is_keyed(&self) -> bool {
        match self {
            Self::FourColorGradient { gradient, .. } => gradient.is_keyed(),
            Self::Title(t) => t.title.is_keyed() || t.title.moves(),
            _ => false,
        }
    }

    pub fn after(&self, k: i64) -> Self {
        match self {
            still if !still.is_keyed() => still.clone(),
            Self::FourColorGradient { gradient, frame } => Self::FourColorGradient {
                gradient: gradient.clone(),
                frame: frame + k,
            },
            Self::Title(t) => Self::Title(Box::new(t.after(k))),
            other => other.clone(),
        }
    }

    pub fn held(&self) -> Self {
        match self {
            Self::FourColorGradient { gradient, frame } if gradient.is_keyed() => {
                let at = |axis| gradient.center_at(axis, *frame as f64);
                Self::FourColorGradient {
                    gradient: Gradient {
                        center_x: at(Axis::X),
                        center_x_keys: Vec::new(),
                        center_y: at(Axis::Y),
                        center_y_keys: Vec::new(),
                        ..gradient.clone()
                    },
                    frame: 0,
                }
            }
            Self::Title(t) if self.is_keyed() => Self::Title(Box::new(ShownTitle {
                run: Run {
                    held: true,
                    ..t.run
                },
                ..(**t).clone()
            })),
            other => other.clone(),
        }
    }

    pub fn at(&self, k: i64) -> Option<Pattern> {
        match self {
            Self::SolidColor { color } => Some(Pattern::SolidColor(*color)),
            Self::FourColorGradient { gradient, frame } => {
                Some(Pattern::of_gradient(gradient, (frame + k) as f64))
            }
            Self::Chart { chart } => Some(Pattern::Chart(*chart)),
            Self::Offline => Some(Pattern::Offline),
            Self::Title(_) => None,
        }
    }
}

/// The text of a title clip, with where the piece is in its clip. `run`
/// and `source_in` are 0 when the text has no keyframes and does not move.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ShownTitle {
    pub title: Title,
    /// The height of the timeline that holds the title. Sizes in pixels of
    /// the title are pixels of this timeline.
    pub height: u32,
    pub run: Run,
    /// The source frame of its clip's first frame, which its keyframes are
    /// counted from.
    pub source_in: i64,
}

/// Where a piece is in its clip, which a moving title and a Dynamic Zoom
/// are placed by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct Run {
    /// Frames of the clip before the piece's first.
    pub at: i64,
    /// The clip's length in frames, negative where it plays backward.
    pub of: i64,
    /// The clip stays on its frame `at`, as in a frozen compound clip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
}

impl Run {
    pub fn after(&self, k: i64) -> Self {
        Self {
            at: if self.held { self.at } else { self.at + k },
            ..*self
        }
    }

    pub fn top(&self, k: i64, picture: f64, (lift, travel): (f64, f64)) -> f64 {
        let t = ((self.at + k) as f64 + 1.0) / self.of.max(1) as f64;
        picture + lift - t * travel
    }

    pub fn share(&self) -> f64 {
        if self.of == 0 {
            0.0
        } else {
            self.at as f64 / self.of as f64
        }
    }
}

impl ShownTitle {
    pub fn after(&self, k: i64) -> Self {
        Self {
            title: self.title.clone(),
            height: self.height,
            run: self.run.after(k),
            source_in: self.source_in,
        }
    }

    pub fn frame(&self) -> f64 {
        (self.source_in + self.run.at) as f64
    }

    pub fn sampled(self) -> Self {
        Self {
            title: self.title.sampled(self.frame()),
            ..self
        }
    }
}

/// A picture over the others of a [`VideoPiece::Mix`]: at the level its
/// ramp gives each frame, or placed over the frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Over {
    pub piece: VideoPiece,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<Ramp>,
    /// The incoming side of a Smooth Cut. Each frame is made from the
    /// picture before it and this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<Smooth>,
}

/// How a Smooth Cut makes each frame from its two pictures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Smooth {
    /// The process that makes a frame between the two pictures.
    pub retime: Retime,
    /// How far the frame is from the outgoing picture to the incoming one,
    /// from 0 to 1, at frames from the start of the transition.
    pub keys: Vec<Keyframe>,
    /// The composite mode of the outgoing clip. It mixes the made frame with
    /// the layers below. Left out, the made frame covers them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<CompositeMode>,
    /// A side is a picture with alpha. The layers below show through the
    /// made frame.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clear: bool,
}

impl Smooth {
    pub(super) fn of(p: &Project, d: &transitions::Playing) -> Option<(Self, SmoothMode)> {
        let (kind, keys) = transitions::course_played(d.transition, d.frames.1 - d.frames.0)?;
        let PictureTransition::SmoothCut { mode, process, .. } = kind else {
            return None;
        };
        let retime = process.retime();
        let composite = d
            .before
            .map(|c| mode_at(p, c, c.end() - 1))
            .filter(|m| *m != CompositeMode::Normal && !m.is_matte());
        let smooth = Self {
            retime,
            keys,
            mode: composite,
            clear: false,
        };
        Some((smooth, mode))
    }

    pub fn lay(&self, placed: &mut Vec<Placed>) {
        if let Some(own) = placed.first_mut() {
            own.picture.composite_mode = self.mode.or(own.picture.composite_mode);
            return;
        }
        placed.extend((self.mode.is_some() || self.clear).then(|| Placed {
            clip: String::new(),
            picture: Picture {
                composite_mode: self.mode,
                ..Picture::default()
            },
            mapped: None,
            run: None,
            source: 0,
            frame: 0,
            start: 0,
            ready: true,
            ramp: None,
            crossing: false,
            moving: None,
            clock: Default::default(),
            adjustment: false,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        }));
    }

    pub fn at(&self, ramp: &Ramp, k: i64) -> f64 {
        let f = ramp.frame(k) as f64;
        let p = crate::keyframes::value_at(&self.keys, f).unwrap_or(0.0);
        (p + 0.5 / ramp.of.max(1) as f64).min(1.0)
    }
}

/// The size of a picture before it is placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Shape {
    /// Width and height, in pixels.
    pub size: (u32, u32),
    /// The shape of its pixels, width to height.
    pub sar: (i32, i32),
    /// Clockwise degrees that make it upright.
    pub rotation: u16,
}

/// The made frames of a placed picture in the render cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CacheFrames {
    /// The shape of its media.
    pub shape: Shape,
    /// The frames hold all the effects and the grade of its clip. Else
    /// they hold its effects up to the last checked effect.
    pub whole: bool,
}

/// A clip's picture as it goes over the frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Placed {
    pub clip: String,
    pub picture: Picture,
    /// How much larger the scaling of its clip makes its picture than the
    /// fit into the frame, `[x, y]` across and down, about the middle of
    /// the frame. Its picture's own `scaling` is left out. Left out at the
    /// fit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapped: Option<[f64; 2]>,
    /// Where the piece's first frame is in the clip, for a picture with a
    /// Dynamic Zoom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<Run>,
    /// The keyframe position of this picture: its source frame, or on a
    /// clip with a speed, its frame on the retimed source. Keyed values are
    /// read here. `after` moves it with the piece (decision D75).
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub source: i64,
    /// How many frames this picture is after the clip's first, for an effect
    /// that changes by itself from frame to frame. A cached piece has 0 here
    /// when no effect of its picture does.
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub frame: i64,
    /// Timeline start of the clip, until the first `after` places it.
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub start: i64,
    /// Set once `after` has placed this picture on a timeline frame.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ready: bool,
    /// The level or the move of a transition at an edge of this compound
    /// clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<Ramp>,
    /// This is no picture. It joins the two sides of a transition at an edge
    /// of a compound clip: they add up, then go over the layers below.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub crossing: bool,
    /// The Push or the Slide of this crossing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moving: Option<Move>,
    /// The way from its keyframe position to the frame of its file, for the
    /// keyframes of its composition. Left out on a clip without a speed
    /// whose file has the rate of the timeline.
    #[serde(default, skip_serializing_if = "FileClock::is_plain")]
    pub clock: FileClock,
    /// True when this placement belongs to an adjustment clip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adjustment: bool,
    /// The viewer shows the picture of this node of the grade, with the
    /// Mask Overlay, in place of the output of the grade. The number counts
    /// the nodes of all the node stack layers. Left out for the output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay: Option<u32>,
    /// The files of the matte nodes of its grade, one for each pool item.
    /// Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mattes: Vec<MatteFile>,
    /// Resolved motion path followed by this clip's picture or title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<FollowedPath>,
    /// Resolved motion paths followed by `picture.effects[i].mask`, paired
    /// with the effect index.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effect_follows: Vec<(usize, FollowedPath)>,
}

/// The file of the matte nodes of a grade that share a pool item and timing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MatteFile {
    /// The pool item, as the matte nodes name it.
    pub media: String,
    /// Frame timing (`offset`, `loop`, `freeze`) shared by the matte nodes
    /// reading this entry. Left out at its usual value.
    #[serde(default, skip_serializing_if = "MatteTiming::is_usual")]
    pub timing: MatteTiming,
    /// The pictures of the file, with no alpha, each fitted into the frame.
    /// At the rate of the file, frame `k` shows frame `k` of the file.
    pub pieces: Arc<[VideoPiece]>,
    /// The same pictures with the alpha of the file, or alpha 1 for a file
    /// with no alpha. Left out when each matte node of the item has `lum`
    /// on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<Arc<[VideoPiece]>>,
    /// The rate of the file.
    pub rate: Rational,
    /// The frames of the file.
    pub frames: i64,
}

impl MatteFile {
    pub fn pieces_mut(&mut self) -> impl Iterator<Item = &mut VideoPiece> {
        std::iter::once(&mut self.pieces)
            .chain(&mut self.alpha)
            .flat_map(|pieces| Arc::make_mut(pieces).iter_mut())
    }

    pub fn of(p: &Project, m: &Media, timing: MatteTiming, alpha: bool) -> Option<Self> {
        if m.removed || m.info.video.is_none() {
            return None;
        }
        let s = p.flat_settings();
        let frames = p.whole_clip_frames(m).max(1);
        let (path, origin) = origin_of(m);
        let piece = |alpha_mode| -> Arc<[VideoPiece]> {
            Arc::from(vec![VideoPiece::Source {
                media: m.id.clone(),
                path: path.clone(),
                origin,
                source_frame: 0,
                phase: 0.0,
                per_frame: Rational::one(),
                frames,
                image: image_of(m),
                pace: Pace::default(),
                color_space: m.color_space,
                alpha_mode,
                upscale: Upscale::default(),
                retime: Retime::Nearest,
                placed: Vec::new(),
                cache: ClipCache::Auto,
                excluded: false,
                made: None,
                input_lut: m.input_lut.clone().or_else(|| s.input_lut.clone()),
                camera_raw: raw_for(&s.camera_raw, None, m),
            }])
        };
        let mode = match crate::ops::grade_mattes::has_alpha(m) {
            true => m.alpha_mode,
            false => AlphaMode::None,
        };
        Some(Self {
            media: m.id.clone(),
            timing,
            pieces: piece(AlphaMode::None),
            alpha: alpha.then(|| piece(mode)),
            rate: m.rate(p.settings.fps),
            frames,
        })
    }

    pub fn frame_at(&self, source: i64) -> Option<i64> {
        self.timing.frame_at(source, self.frames)
    }
}

pub fn mattes_of(p: &Project, g: Option<&Grade>) -> Vec<MatteFile> {
    let Some(g) = g else {
        return Vec::new();
    };
    let mut ids: Vec<(&str, MatteTiming, bool)> = (g.every_node())
        .filter_map(|d| d.tool.matte())
        .map(|m| (m.media.as_str(), m.timing, !m.lum))
        .collect();
    ids.sort_unstable();
    ids.dedup_by(|b, a| match a.0 == b.0 && a.1 == b.1 {
        true => {
            a.2 |= b.2;
            true
        }
        false => false,
    });
    (ids.into_iter())
        .filter_map(|(id, timing, alpha)| MatteFile::of(p, p.media(id)?, timing, alpha))
        .collect()
}

pub(super) fn zero_i64(n: &i64) -> bool {
    *n == 0
}

pub(super) fn unscaled(picture: Picture) -> Picture {
    Picture {
        scaling: ClipScaling::Project,
        ..picture
    }
}

/// The way from a keyframe position of a clip to the frame of its file that
/// the clip shows there.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FileClock {
    /// How the clip walks its source from its first frame.
    pub pace: Pace,
    /// The source frame of the clip's first frame.
    pub from: i64,
    /// The clip's `phase`.
    #[serde(default, skip_serializing_if = "zero_f64")]
    pub phase: f64,
    /// The keyframe position of the clip's first frame.
    pub key: i64,
    /// The frame rate of the timeline and the frame rate of the file, when
    /// they are not the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rates: Option<[Rational; 2]>,
}

impl FileClock {
    pub fn of(p: &Project, c: &Clip) -> Self {
        let fps = p.fps();
        let file = p
            .media(&c.media)
            .map(|m| m.rate(p.settings.fps))
            .or_else(|| c.picture.as_ref()?.rate)
            .filter(|f| f.num() > 0 && *f != fps);
        Self {
            pace: c.pace(),
            from: c.source_in,
            phase: c.phase,
            key: c.content_at(c.start),
            rates: file.map(|f| [fps, f]),
        }
    }

    pub fn plain(c: &Clip) -> Self {
        Self {
            pace: c.pace(),
            from: c.source_in,
            phase: c.phase,
            key: c.content_at(c.start),
            rates: None,
        }
    }

    pub fn is_plain(&self) -> bool {
        self.rates.is_none()
            && self.pace == Pace::default()
            && self.from == self.key
            && self.phase == 0.0
    }

    pub fn rate(&self, fps: f64) -> f64 {
        self.rates.map_or(fps, |[_, file]| file.as_f64())
    }

    pub fn source(&self, key: i64) -> i64 {
        self.from + self.pace.offset(key - self.key)
    }

    pub fn file(&self, source: i64) -> i64 {
        self.shown(source as f64)
    }

    pub(super) fn shown(&self, source: f64) -> i64 {
        match self.rates {
            None => source_frame(source),
            Some([fps, file]) => shown_frame(file.over(fps), source),
        }
    }

    pub fn file_end(&self, end: i64) -> i64 {
        match self.rates {
            None => end,
            Some([fps, file]) => (end as f64 * file.over(fps).as_f64() - 1e-6).ceil() as i64,
        }
    }

    pub fn source_of(&self, file: f64) -> f64 {
        match self.rates {
            None => file,
            Some([fps, rate]) => file * fps.over(rate).as_f64(),
        }
    }

    pub fn frame(&self, key: i64) -> i64 {
        self.shown(self.from as f64 + self.phase + self.pace.exact(key - self.key))
    }
}

impl Placed {
    pub fn of(clip: &Clip, picture: Picture, run: Run) -> Self {
        let picture = unscaled(crate::ops::picture::working(picture));
        Self {
            clip: clip.id.clone(),
            run: picture.dynamic_zoom.map(|_| run),
            picture,
            mapped: None,
            source: clip.content_at(clip.start),
            frame: 0,
            start: clip.start,
            ready: false,
            ramp: None,
            crossing: false,
            moving: None,
            clock: FileClock::default(),
            adjustment: clip.adjustment,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        }
    }

    pub fn at(clip: &Clip, picture: Picture, run: Run, time: i64) -> Self {
        let picture = unscaled(crate::ops::picture::working(picture));
        let run = picture.dynamic_zoom.map(|_| run);
        Self {
            clip: clip.id.clone(),
            picture,
            mapped: None,
            run,
            source: clip.content_at(time),
            frame: time - clip.start,
            start: clip.start,
            ready: true,
            ramp: None,
            crossing: false,
            moving: None,
            clock: FileClock::default(),
            adjustment: clip.adjustment,
            overlay: None,
            mattes: Vec::new(),
            follow: None,
            effect_follows: Vec::new(),
        }
    }

    pub fn timeline_frame(&self) -> i64 {
        self.start + self.frame
    }

    pub fn follow_back(&self, frame: (f64, f64)) -> Option<[f64; 8]> {
        self.follow
            .as_ref()?
            .back_matrix(self.timeline_frame(), frame)
    }

    pub fn follow_scale_turn(&self) -> (f64, f64) {
        let Some(f) = &self.follow else {
            return (1.0, 0.0);
        };
        let t = self.timeline_frame();
        (f.scale_at(t), f.rotation_at(t))
    }

    pub fn effect_follow(&self, i: usize) -> Option<&FollowedPath> {
        self.effect_follows
            .iter()
            .find(|(k, _)| *k == i)
            .map(|(_, f)| f)
    }

    pub fn follows(&self) -> bool {
        let comp = self.picture.composition.as_ref();
        comp.is_some_and(|c| !c.followed().is_empty())
            || self.follow.is_some()
            || !self.effect_follows.is_empty()
    }

    pub fn stamp_at(&self, source: i64) -> u64 {
        use std::hash::{Hash, Hasher};
        let frame = self.clock.frame(source) as f64;
        let mut hasher = std::hash::DefaultHasher::new();
        let comp = self.picture.composition.iter();
        for (tracker, k, m) in comp.flat_map(|c| c.followed()) {
            if let Some(area) = m.base_at(frame) {
                (tracker, k).hash(&mut hasher);
                let numbers = area.center.iter().chain(&area.size).chain([&area.rotation]);
                for v in numbers {
                    v.to_bits().hash(&mut hasher);
                }
            }
        }
        let tl = self.timeline_frame() + (source - self.source);
        if let Some(f) = &self.follow {
            f.hash_at(tl, &mut hasher);
        }
        for (i, f) in &self.effect_follows {
            i.hash(&mut hasher);
            f.hash_at(tl, &mut hasher);
        }
        hasher.finish()
    }

    pub fn hold(&mut self, one: bool) {
        let frame = one.then(|| self.clock.frame(self.source) as f64);
        if let Some(c) = self.picture.composition.as_mut() {
            c.hold(frame);
        }
        let at = self.clock.frame(self.source);
        let made = self.picture.stabilization.as_mut();
        if one && let Some(m) = made.and_then(|s| s.made.as_mut()) {
            m.frames = Arc::new(m.at(at).into_iter().collect());
            m.first = at;
        }
        if one {
            let tl = self.timeline_frame();
            if let Some(f) = self.follow.as_mut() {
                *f = f.held(tl);
            }
            for (_, f) in &mut self.effect_follows {
                *f = f.held(tl);
            }
        }
    }

    pub fn steadied(&self) -> Option<[f64; 8]> {
        let s = self.picture.stabilization.as_ref()?.working()?;
        let back = s.at(self.clock.frame(self.source))?;
        Some(back.map(f64::from))
    }

    pub(super) fn keeps_cover(&self) -> bool {
        !self.crossing
            && self.ramp.is_none()
            && self.mapped.is_none()
            && self.follow.is_none()
            && self.picture.is_usual()
    }

    pub fn mapped_rect(&self, rect: [f64; 4], frame: (f64, f64)) -> [f64; 4] {
        crate::place::mapped_rect(rect, self.mapped, frame)
    }

    pub fn source_after(&self, k: i64) -> i64 {
        self.source + if self.ready { k } else { k - self.start }
    }

    pub fn after(&self, k: i64) -> Self {
        Self {
            clip: self.clip.clone(),
            picture: self.picture.clone(),
            mapped: self.mapped,
            run: self.run.map(|r| r.after(k)),
            source: self.source_after(k),
            frame: self.frame + if self.ready { k } else { k - self.start },
            start: self.start,
            ready: true,
            ramp: self.ramp.map(|r| r.after(k)),
            crossing: self.crossing,
            moving: self.moving.clone(),
            clock: self.clock.clone(),
            adjustment: self.adjustment,
            overlay: self.overlay,
            mattes: self.mattes.clone(),
            follow: self.follow.clone(),
            effect_follows: self.effect_follows.clone(),
        }
    }

    pub fn zoomed(&self) -> Option<crate::model::ZoomBox> {
        let z = self.picture.dynamic_zoom?;
        Some(z.at(self.run.map_or(0.0, |r| r.share())))
    }

    pub fn for_effects(&self) -> std::borrow::Cow<'_, Self> {
        if !self.adjustment {
            return std::borrow::Cow::Borrowed(self);
        }
        std::borrow::Cow::Owned(Self {
            clip: self.clip.clone(),
            picture: Picture {
                effects: self.picture.effects.clone(),
                grade: self.picture.grade.clone(),
                pre_clip_grade: self.picture.pre_clip_grade.clone(),
                ..Picture::default()
            },
            mapped: None,
            run: None,
            source: self.source,
            frame: self.frame,
            start: self.start,
            ready: self.ready,
            ramp: None,
            crossing: false,
            moving: None,
            clock: self.clock.clone(),
            adjustment: self.adjustment,
            overlay: self.overlay,
            mattes: self.mattes.clone(),
            follow: None,
            effect_follows: self.effect_follows.clone(),
        })
    }
}

/// How a dissolve's level goes over its frames (decision D50): straight
/// from 0 to 1, or from 1 to 0 when `falling`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Ramp {
    /// Frames of the dissolve before the piece's first.
    pub at: i64,
    /// The dissolve's length in frames.
    pub of: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub falling: bool,
    /// The level stays at frame `at`, as in a frozen compound clip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// A wipe, a Push or a Slide moves this picture, and its level stays 1.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub moved: bool,
}

pub const WHOLE: u32 = 1 << 16;

pub const BLACK: [u8; 3] = [0, 0, 0];

impl Ramp {
    pub fn frame(&self, k: i64) -> i64 {
        if self.held { self.at } else { self.at + k }
    }

    pub fn rising(&self, k: i64) -> (i64, i64) {
        (2 * self.frame(k) + 1, 2 * self.of)
    }

    pub fn fraction(&self, k: i64) -> (i64, i64) {
        let rising = self.rising(k);
        if self.falling {
            (rising.1 - rising.0, rising.1)
        } else {
            rising
        }
    }

    pub fn level(&self, k: i64) -> f64 {
        let (n, d) = self.fraction(k);
        n as f64 / d as f64
    }

    pub fn weight(&self, k: i64) -> u32 {
        let (n, d) = self.fraction(k);
        let w = (i128::from(n) * i128::from(WHOLE) * 2 + i128::from(d)) / (2 * i128::from(d));
        w.clamp(0, i128::from(WHOLE)) as u32
    }

    pub fn after(&self, k: i64) -> Self {
        Self {
            at: self.frame(k),
            ..*self
        }
    }
}

/// The way the pictures of a wipe, a Push or a Slide go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    Push(PushPreset),
    /// The incoming picture slides in.
    Slide(SlidePreset),
    /// The outgoing picture slides out.
    SlideOut(SlidePreset),
    /// An edge at this angle in degrees crosses the frame. The incoming
    /// picture shows behind it.
    Wipe(i32),
}

/// How a wipe, a Push or a Slide moves its two pictures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Move {
    pub way: Way,
    /// The band on the moving edge: for a Push or a Slide as a part of the
    /// shorter side of the frame, for a wipe as a part of its width.
    #[serde(default, skip_serializing_if = "zero_f64")]
    pub border: f64,
    /// The band fades one picture into the other.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub feather: bool,
    pub color: [u8; 3],
    /// The motion blur, from 0 to 1.
    #[serde(default, skip_serializing_if = "zero_f64")]
    pub blur: f64,
    /// The progress of the move, from 0 to 1, at frames from the start of
    /// the transition.
    pub keys: Vec<Keyframe>,
}

fn zero_f64(n: &f64) -> bool {
    *n == 0.0
}

impl Move {
    pub(super) fn of(d: &transitions::Playing) -> Option<Self> {
        let (kind, keys) = transitions::course_played(d.transition, d.frames.1 - d.frames.0)?;
        let (way, motion) = match kind {
            PictureTransition::Wipe { wipe } => (
                Way::Wipe(wipe.angle),
                crate::model::Motion {
                    border: wipe.border,
                    feather: wipe.feather,
                    color: wipe.color,
                    motion_blur: 0.0,
                    course: wipe.course,
                },
            ),
            PictureTransition::Push { preset, motion } => (Way::Push(preset), motion),
            PictureTransition::Slide {
                preset,
                out,
                motion,
            } => match out {
                false => (Way::Slide(preset), motion),
                true => (Way::SlideOut(preset), motion),
            },
            _ => return None,
        };
        Some(Self {
            way,
            border: motion.border.clamp(0.0, crate::model::MAX_BORDER),
            feather: motion.feather,
            color: motion.color,
            blur: motion.motion_blur.clamp(0.0, 1.0),
            keys,
        })
    }

    pub fn at(&self, ramp: &Ramp, k: i64) -> Moving {
        let f = ramp.frame(k) as f64;
        let p = |f: f64| crate::keyframes::value_at(&self.keys, f).unwrap_or(0.0);
        Moving {
            way: self.way,
            progress: p(f),
            step: p(f + 1.0) - p(f),
            border: self.border,
            feather: self.feather,
            color: self.color,
            blur: self.blur,
        }
    }
}

/// A frame of a [`Move`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moving {
    pub way: Way,
    pub progress: f64,
    pub step: f64,
    pub border: f64,
    pub feather: bool,
    pub color: [u8; 3],
    pub blur: f64,
}

/// Where the two pictures of a [`Moving`] are, in pixels of the frame.
/// The upper picture carries the band on the edges that face the lower
/// picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shift {
    pub upper_in: bool,
    pub upper: [f64; 2],
    pub lower: [f64; 2],
    pub picture: [f64; 4],
    pub band: [f64; 4],
    pub facing: [f64; 2],
    pub edge: [f64; 2],
    pub border: f64,
    pub feather: bool,
    pub blur: [f64; 3],
    pub mixes_blur: bool,
    pub still: bool,
    pub wipe: Option<[f64; 3]>,
}

fn push_sign(preset: PushPreset) -> [f64; 2] {
    match preset {
        PushPreset::Left => [1.0, 0.0],
        PushPreset::Right => [-1.0, 0.0],
        PushPreset::Up => [0.0, -1.0],
        PushPreset::Down => [0.0, 1.0],
    }
}

fn slide_sign(preset: SlidePreset) -> [f64; 2] {
    match preset {
        SlidePreset::LeftRight => [1.0, 0.0],
        SlidePreset::RightLeft => [-1.0, 0.0],
        SlidePreset::BottomUp => [0.0, -1.0],
        SlidePreset::TopDown => [0.0, 1.0],
        SlidePreset::TopLeft => [1.0, 1.0],
        SlidePreset::BottomRight => [-1.0, -1.0],
    }
}

impl Moving {
    pub fn shift(&self, (w, h): (u32, u32)) -> Shift {
        let size = [f64::from(w), f64::from(h)];
        let (sign, push, out) = match self.way {
            Way::Push(preset) => (push_sign(preset), true, false),
            Way::Slide(preset) => (slide_sign(preset), false, false),
            Way::SlideOut(preset) => (slide_sign(preset), false, true),
            Way::Wipe(angle) => return self.wiped(angle, size),
        };
        let b = self.border * size[0].min(size[1]);
        let p = self.progress;
        let (mut upper, mut lower, mut facing) = ([0.0; 2], [0.0; 2], [0.0; 2]);
        for a in 0..2 {
            let s = sign[a];
            if s == 0.0 {
                continue;
            }
            let m = p * (size[a] + b);
            facing[a] = if out { -s } else { s };
            upper[a] = if out { s * m } else { s * (m - size[a] - b) };
            lower[a] = if push { s * m } else { 0.0 };
            if self.feather {
                upper[a] += facing[a] * b;
                if push {
                    lower[a] -= facing[a] * b;
                }
            }
        }
        let picture = [upper[0], upper[1], upper[0] + size[0], upper[1] + size[1]];
        let grown = |a: usize, side: f64| match self.feather {
            false if facing[a] == side => b,
            _ => 0.0,
        };
        let band = [
            picture[0] - grown(0, -1.0),
            picture[1] - grown(1, -1.0),
            picture[2] + grown(0, 1.0),
            picture[3] + grown(1, 1.0),
        ];
        let edge = [0, 1].map(|a| match facing[a] > 0.0 {
            true => picture[a + 2],
            false => picture[a],
        });
        let way = [sign[0], if sign[0] == 0.0 { -sign[1] } else { sign[1] }];
        let reach = way[0].hypot(way[1]).max(1.0);
        let forward = |v: [f64; 2]| [0, 1].map(|a| sign[a] * (sign[a] * v[a]).max(0.0));
        let (upper, lower) = match (push, out) {
            (true, _) => (upper, forward(lower)),
            (false, true) => (forward(upper), lower),
            (false, false) => (upper, lower),
        };
        Shift {
            upper_in: !out,
            upper: upper.map(f64::trunc),
            lower: lower.map(f64::trunc),
            picture,
            band,
            facing,
            edge,
            border: b,
            feather: self.feather,
            blur: [
                way[0] / reach,
                way[1] / reach,
                self.blur * 2.0 * size[1] * self.step.abs(),
            ],
            mixes_blur: !push,
            still: self.feather && p <= 0.0,
            wipe: None,
        }
    }

    fn wiped(&self, angle: i32, size: [f64; 2]) -> Shift {
        let (sin, cos) = f64::from(angle).to_radians().sin_cos();
        let way = [sin, -cos];
        let reach = [[0.0, 0.0], [size[0], 0.0], [0.0, size[1]], size]
            .map(|c| c[0] * way[0] + c[1] * way[1]);
        let first = reach.into_iter().fold(f64::INFINITY, f64::min);
        let last = reach.into_iter().fold(f64::NEG_INFINITY, f64::max);
        let b = self.border * size[0];
        let edge = first - b / 2.0 + self.progress * (last - first + b);
        let whole = [0.0, 0.0, size[0], size[1]];
        Shift {
            upper_in: true,
            upper: [0.0; 2],
            lower: [0.0; 2],
            picture: whole,
            band: whole,
            facing: [0.0; 2],
            edge: [0.0; 2],
            border: b,
            feather: self.feather,
            blur: [0.0; 3],
            mixes_blur: false,
            still: false,
            wipe: Some([way[0], way[1], edge]),
        }
    }
}

/// What a source piece shows when it isn't a video file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Image {
    /// One picture (the piece's `path`), for every frame.
    Still,
    /// Numbered pictures.
    Sequence(Box<Numbered>),
}

/// Numbered pictures, one a frame at `rate`: picture `k` is the file
/// `pattern` (a full path, FFmpeg's image2 form) names with the number
/// `first + k`. The piece's `path` is the first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Numbered {
    pub pattern: PathBuf,
    pub first: u64,
    pub count: u64,
    pub rate: Rational,
}

impl VideoPiece {
    pub fn black(frames: i64) -> Self {
        Self::Black { frames }
    }
    pub fn media_rate(&self, fps: Rational) -> Option<Rational> {
        let Self::Source { per_frame, .. } = self else {
            return None;
        };
        per_frame.times(fps)
    }
    pub fn frames(&self) -> i64 {
        match self {
            Self::Source { frames, .. }
            | Self::Black { frames, .. }
            | Self::Generated { frames, .. }
            | Self::Adjustment { frames, .. }
            | Self::Flat { frames, .. } => *frames,
            Self::Mix { under, .. } => under.frames(),
        }
    }

    pub fn placed(&self) -> &[Placed] {
        match self {
            Self::Source { placed, .. }
            | Self::Generated { placed, .. }
            | Self::Adjustment { placed, .. }
            | Self::Flat { placed, .. } => placed,
            _ => &[],
        }
    }

    pub fn each_file(&mut self, each: &mut dyn FnMut(&mut PathBuf)) {
        let placed = match self {
            Self::Black { .. } => return,
            Self::Source {
                path,
                input_lut,
                placed,
                ..
            } => {
                each(&mut path.path);
                input_lut.iter_mut().for_each(&mut *each);
                placed
            }
            Self::Generated { placed, .. } | Self::Adjustment { placed, .. } => placed,
            Self::Flat { pieces, placed, .. } => {
                for piece in Arc::make_mut(pieces) {
                    piece.each_file(each);
                }
                placed
            }
            Self::Mix { under, over } => {
                under.each_file(each);
                for o in over {
                    o.piece.each_file(each);
                }
                return;
            }
        };
        for matte in placed.iter_mut().flat_map(|p| &mut p.mattes) {
            for piece in matte.pieces_mut() {
                piece.each_file(each);
            }
        }
    }

    pub fn layers(&self) -> Vec<(&VideoPiece, Option<Ramp>)> {
        match self {
            Self::Mix { under, over } => under
                .layers()
                .into_iter()
                .chain(over.iter().map(|o| (&o.piece, o.ramp)))
                .collect(),
            _ => vec![(self, None)],
        }
    }

    pub fn layers_mut(&mut self) -> Vec<&mut VideoPiece> {
        match self {
            Self::Mix { under, over } => under
                .layers_mut()
                .into_iter()
                .chain(over.iter_mut().map(|o| &mut o.piece))
                .collect(),
            _ => vec![self],
        }
    }

    pub fn with_flat_pieces(&self) -> Vec<&VideoPiece> {
        std::iter::once(self)
            .chain(self.layers().into_iter().flat_map(|(l, _)| match l {
                Self::Flat { pieces, .. } => {
                    pieces.iter().flat_map(Self::with_flat_pieces).collect()
                }
                _ => Vec::new(),
            }))
            .collect()
    }

    pub fn lut_files(&self) -> Vec<&Path> {
        self.with_flat_pieces()
            .into_iter()
            .flat_map(VideoPiece::layers)
            .filter_map(|(p, _)| match p {
                VideoPiece::Source { input_lut, .. } => input_lut.as_deref(),
                _ => None,
            })
            .collect()
    }

    pub fn flat_layers_mut(&mut self) -> Vec<&mut VideoPiece> {
        self.layers_mut()
            .into_iter()
            .flat_map(|l| match l {
                Self::Flat { pieces, .. } => Arc::make_mut(pieces)
                    .iter_mut()
                    .flat_map(Self::flat_layers_mut)
                    .collect(),
                _ => vec![l],
            })
            .collect()
    }

    pub fn smooths(&self) -> Vec<Option<&Smooth>> {
        match self {
            Self::Mix { under, over } => under
                .smooths()
                .into_iter()
                .chain(over.iter().map(|o| o.smooth.as_ref()))
                .collect(),
            _ => vec![None],
        }
    }

    pub fn upscales(&self) -> Vec<Upscale> {
        self.layers()
            .into_iter()
            .flat_map(|(l, _)| match l {
                Self::Source { upscale, .. } if !upscale.is_off() => vec![*upscale],
                Self::Flat { pieces, .. } => pieces.iter().flat_map(Self::upscales).collect(),
                _ => Vec::new(),
            })
            .collect()
    }

    pub fn retimes(&self) -> Vec<Retime> {
        self.layers()
            .into_iter()
            .flat_map(|(l, _)| match l {
                Self::Source { image, retime, .. }
                    if !matches!(image, Some(Image::Still)) && !retime.is_nearest() =>
                {
                    vec![*retime]
                }
                Self::Flat { pieces, .. } => pieces.iter().flat_map(Self::retimes).collect(),
                _ => Vec::new(),
            })
            .chain(self.smooths().into_iter().flatten().map(|s| s.retime))
            .collect()
    }

    pub(super) fn with_over(self, o: Over) -> VideoPiece {
        match self {
            Self::Mix { under, mut over } => {
                over.push(o);
                Self::Mix { under, over }
            }
            under => Self::Mix {
                under: Box::new(under),
                over: vec![o],
            },
        }
    }

    pub fn part(&self, k: i64, frames: i64) -> VideoPiece {
        match self {
            Self::Source {
                media,
                path,
                origin,
                source_frame,
                phase,
                per_frame,
                image,
                pace,
                color_space,
                alpha_mode,
                upscale,
                retime,
                placed,
                cache,
                excluded,
                made,
                input_lut,
                camera_raw,
                ..
            } => {
                let still = matches!(image, Some(Image::Still));
                Self::Source {
                    media: media.clone(),
                    path: path.clone(),
                    origin: *origin,
                    source_frame: source_frame + if still { 0 } else { pace.offset(k) },
                    phase: *phase,
                    per_frame: *per_frame,
                    frames,
                    image: image.clone(),
                    pace: if still { pace.clone() } else { pace.after(k) },
                    color_space: *color_space,
                    alpha_mode: *alpha_mode,
                    upscale: *upscale,
                    retime: *retime,
                    placed: placed.iter().map(|p| p.after(k)).collect(),
                    cache: *cache,
                    excluded: *excluded,
                    made: *made,
                    input_lut: input_lut.clone(),
                    camera_raw: camera_raw.clone(),
                }
            }
            Self::Black { .. } => Self::Black { frames },
            Self::Generated {
                picture,
                placed,
                excluded,
                ..
            } => Self::Generated {
                frames,
                picture: picture.after(k),
                placed: placed.iter().map(|p| p.after(k)).collect(),
                excluded: *excluded,
            },
            Self::Adjustment {
                placed, excluded, ..
            } => Self::Adjustment {
                frames,
                placed: placed.iter().map(|p| p.after(k)).collect(),
                excluded: *excluded,
            },
            Self::Flat {
                pieces,
                skip,
                placed,
                excluded,
                timeline_grade,
                grade_from,
                grade_pace,
                ..
            } => Self::Flat {
                frames,
                pieces: pieces.clone(),
                skip: skip + k,
                placed: placed.iter().map(|p| p.after(k)).collect(),
                excluded: *excluded,
                timeline_grade: timeline_grade.clone(),
                grade_from: *grade_from,
                grade_pace: grade_pace.clone(),
            },
            Self::Mix { under, over } => Self::Mix {
                under: Box::new(under.part(k, frames)),
                over: over
                    .iter()
                    .map(|o| Over {
                        piece: o.piece.part(k, frames),
                        ramp: o.ramp.map(|r| r.after(k)),
                        smooth: o.smooth.clone(),
                    })
                    .collect(),
            },
        }
    }

    pub(super) fn goes_on_as(&self, next: &VideoPiece) -> bool {
        match (self, next) {
            (Self::Black { .. }, Self::Black { .. }) => true,
            (
                Self::Generated {
                    frames,
                    picture,
                    placed,
                    excluded,
                },
                Self::Generated {
                    picture: p2,
                    placed: l2,
                    excluded: e2,
                    ..
                },
            ) => {
                picture.after(*frames) == *p2
                    && excluded == e2
                    && placed.len() == l2.len()
                    && placed.iter().zip(l2).all(|(a, b)| a.after(*frames) == *b)
            }
            (
                Self::Adjustment {
                    frames,
                    placed,
                    excluded,
                },
                Self::Adjustment {
                    placed: l2,
                    excluded: e2,
                    ..
                },
            ) => {
                excluded == e2
                    && placed.len() == l2.len()
                    && placed.iter().zip(l2).all(|(a, b)| a.after(*frames) == *b)
            }
            (
                Self::Source {
                    media,
                    source_frame,
                    phase,
                    per_frame,
                    frames,
                    cache,
                    pace,
                    retime,
                    placed,
                    excluded,
                    input_lut,
                    camera_raw,
                    ..
                },
                Self::Source {
                    media: m2,
                    source_frame: s2,
                    phase: h2,
                    per_frame: f2,
                    cache: c2,
                    pace: p2,
                    retime: r2,
                    placed: l2,
                    excluded: e2,
                    input_lut: i2,
                    camera_raw: r_raw2,
                    ..
                },
            ) => {
                media == m2
                    && phase == h2
                    && per_frame == f2
                    && excluded == e2
                    && retime == r2
                    && input_lut == i2
                    && camera_raw == r_raw2
                    && pace.is_normal()
                    && p2.is_normal()
                    && cache == c2
                    && *source_frame + *frames == *s2
                    && placed.len() == l2.len()
                    && placed.iter().zip(l2).all(|(a, b)| a.after(*frames) == *b)
            }
            (
                Self::Mix { under, over },
                Self::Mix {
                    under: u2,
                    over: o2,
                },
            ) => {
                let k = self.frames();
                under.goes_on_as(u2)
                    && over.len() == o2.len()
                    && over.iter().zip(o2).all(|(a, b)| {
                        a.ramp.map(|r| r.after(k)) == b.ramp
                            && a.smooth == b.smooth
                            && a.piece.goes_on_as(&b.piece)
                    })
            }
            _ => false,
        }
    }

    pub(super) fn lengthen(&mut self, more: i64) {
        match self {
            Self::Source { frames, .. }
            | Self::Black { frames, .. }
            | Self::Generated { frames, .. }
            | Self::Adjustment { frames, .. }
            | Self::Flat { frames, .. } => *frames += more,
            Self::Mix { under, over } => {
                under.lengthen(more);
                for o in over {
                    o.piece.lengthen(more);
                }
            }
        }
    }
}

impl VideoPiece {
    pub fn position(&self, k: i64) -> i64 {
        match self {
            VideoPiece::Source {
                source_frame,
                phase,
                per_frame,
                pace,
                ..
            } => shown_frame(*per_frame, *source_frame as f64 + phase + pace.exact(k)),
            VideoPiece::Black { .. }
            | VideoPiece::Generated { .. }
            | VideoPiece::Adjustment { .. } => 0,
            VideoPiece::Flat { pieces, skip, .. } => {
                let last = pieces.iter().map(VideoPiece::frames).sum::<i64>() - 1;
                (skip + k).min(last).max(0)
            }
            VideoPiece::Mix { under, .. } => under.position(k),
        }
    }

    pub fn late_half(&self, k: i64) -> bool {
        match self {
            VideoPiece::Source { per_frame, .. } => {
                let at = self.exact(k) * per_frame.as_f64() + grid_slack(*per_frame);
                at - at.floor() >= 0.5
            }
            _ => false,
        }
    }

    pub fn exact(&self, k: i64) -> f64 {
        match self {
            VideoPiece::Source {
                source_frame,
                phase,
                pace,
                ..
            } => *source_frame as f64 + phase + pace.exact(k),
            VideoPiece::Black { .. }
            | VideoPiece::Generated { .. }
            | VideoPiece::Adjustment { .. } => 0.0,
            VideoPiece::Flat { .. } => self.position(k) as f64,
            VideoPiece::Mix { under, .. } => under.exact(k),
        }
    }

    pub fn force_highest_raw_quality(&mut self) {
        match self {
            VideoPiece::Source { camera_raw, .. } => {
                if let Some(raw) = camera_raw {
                    raw.decode_quality = crate::camera_raw::RawDecodeQuality::Full;
                }
            }
            VideoPiece::Flat { pieces, .. } => {
                let mut v = pieces.to_vec();
                for piece in &mut v {
                    piece.force_highest_raw_quality();
                }
                *pieces = v.into();
            }
            VideoPiece::Mix { under, over } => {
                under.force_highest_raw_quality();
                for o in over {
                    o.piece.force_highest_raw_quality();
                }
            }
            VideoPiece::Black { .. }
            | VideoPiece::Generated { .. }
            | VideoPiece::Adjustment { .. } => {}
        }
    }
}

pub(super) fn raw_for(
    project: &crate::camera_raw::ProjectCameraRaw,
    clip: Option<&crate::camera_raw::ClipCameraRaw>,
    m: &Media,
) -> Option<Box<crate::camera_raw::ResolvedCameraRaw>> {
    let info = m.info.video.as_ref()?.raw.as_ref()?;
    Some(Box::new(crate::camera_raw::ResolvedCameraRaw::resolve(
        project, clip, info, false,
    )))
}

pub(super) fn push_video(out: &mut Vec<VideoPiece>, piece: VideoPiece) {
    if piece.frames() <= 0 {
        return;
    }
    match out.last_mut() {
        Some(last) if last.goes_on_as(&piece) => last.lengthen(piece.frames()),
        _ => out.push(piece),
    }
}

pub(super) fn found<'a>(m: Option<&'a Media>, id: &str) -> Result<&'a Media> {
    m.ok_or_else(|| Error::not_found(format!("no media {id}")))
}

pub(super) fn origin_of(m: &Media) -> (MediaFile, f64) {
    (m.file(), m.origin())
}

pub fn retime_of(c: &Clip, t: i64, m: &Media, s: &Settings) -> Retime {
    retime_at(c.retime, c.speed_at(t), m, s)
}

pub fn retime_at(chosen: ClipRetime, speed: f64, m: &Media, s: &Settings) -> Retime {
    let lands = m.info.video.as_ref().is_some_and(|v| {
        let step = speed * v.fps.as_f64() / s.fps.as_f64();
        (step - step.round()).abs() < 1e-9
    });
    if lands || m.is_still() {
        return Retime::Nearest;
    }
    let slow = speed > 0.0 && speed < 1.0;
    let auto = match slow {
        true => Retime::ai_here(),
        false => Retime::Nearest,
    };
    chosen
        .process()
        .or_else(|| s.retime.process())
        .unwrap_or(auto)
}

pub fn upscale_of(m: MediaUpscale, s: &Settings) -> Upscale {
    Upscale {
        on: m.on,
        sharpness: m.sharpness,
        upscaler: m.upscaler.upscaler().unwrap_or(s.upscaler.upscaler()),
    }
}

pub fn image_of(m: &Media) -> Option<Image> {
    let v = m.info.video.as_ref()?;
    match &m.sequence {
        Some(s) => Some(Image::Sequence(Box::new(Numbered {
            pattern: m.path.parent().unwrap_or(Path::new("")).join(&s.pattern),
            first: s.first,
            count: s.count,
            rate: v.fps,
        }))),
        None if v.still => Some(Image::Still),
        None => None,
    }
}

pub(crate) fn plays_inside(p: &Project, c: &Clip) -> bool {
    c.video
        && p.clip_compound(c).is_some_and(|k| {
            !k.tracks.is_empty()
                && k.has_picture()
                && crate::ops::nested::active_grade(p, &k.id).is_none()
        })
}
