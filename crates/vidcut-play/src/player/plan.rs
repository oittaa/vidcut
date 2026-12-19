use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use vidcut_base::lru::Lru;
use vidcut_plan::render::{Image, Placed, RenderPlan, Run, Sound, VideoPiece, block_of};
use vidcut_project::model::{ClipId, Grade, Picture, Retime};
use vidcut_project::time::Rational;

use super::lock;

use vidcut_draw::burn::FontSet;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Id {
    source: Arc<str>,
    pos: Pos,
    over: Option<Arc<[Layer]>>,
}

type Pos = (i64, Option<Keyed>);

type Keyed = Arc<[(Option<i64>, Option<Run>, u64)]>;

type Layer = (
    Arc<str>,
    Pos,
    u32,
    Option<(u64, Retime, vidcut_project::model::TimelineSpace)>,
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fill {
    pub(crate) ahead: bool,
    pub(crate) behind: bool,
    pub(crate) lead: bool,
    pub(crate) made: bool,
}

impl Fill {
    const ALL: Self = Self {
        ahead: true,
        behind: true,
        lead: true,
        made: false,
    };

    fn of_all(piece: &VideoPiece) -> Self {
        let layers = piece.layers().into_iter();
        let all = layers.fold(Self::ALL, |f, (l, _)| f.and(Self::of(l)));
        let made = (piece.smooths().into_iter().flatten()).any(|s| s.retime.ai());
        match made {
            true => all.and(Self {
                behind: false,
                lead: false,
                made: true,
                ..Self::ALL
            }),
            false => all,
        }
    }

    fn of(piece: &VideoPiece) -> Self {
        match piece {
            VideoPiece::Source { upscale, .. } if upscale.ai() => Self {
                behind: false,
                lead: false,
                ..Self::ALL
            },
            VideoPiece::Source { retime, .. } if retime.ai() => Self {
                behind: false,
                lead: false,
                made: true,
                ..Self::ALL
            },
            _ => Self::ALL,
        }
    }

    fn and(self, other: Self) -> Self {
        Self {
            ahead: self.ahead && other.ahead,
            behind: self.behind && other.behind,
            lead: self.lead && other.lead,
            made: self.made || other.made,
        }
    }
}

impl Default for Fill {
    fn default() -> Self {
        Self::ALL
    }
}

#[cfg(test)]
impl Id {
    pub(crate) fn at(source: &str, pos: i64) -> Self {
        Self {
            source: source.into(),
            pos: (pos, None),
            over: None,
        }
    }
}

pub(crate) type Stamps = BTreeMap<PathBuf, String>;

pub trait Timeline: Send + Sync {
    fn pictures(&self, frame: i64) -> vidcut_base::error::Result<RenderPlan>;
    fn sound(&self) -> Arc<Sound>;
}

#[derive(Clone)]
pub struct Played {
    pub plan: Arc<RenderPlan>,
    pub timeline: Option<Arc<dyn Timeline>>,
}

impl Played {
    pub fn sound(&self) -> Arc<Sound> {
        match &self.timeline {
            Some(timeline) => timeline.sound(),
            None => Arc::new(Sound {
                plan: self.plan.clone(),
                lanes: Vec::new(),
            }),
        }
    }
}

impl From<RenderPlan> for Played {
    fn from(plan: RenderPlan) -> Self {
        Self {
            plan: plan.into(),
            timeline: None,
        }
    }
}

impl PartialEq for Played {
    fn eq(&self, other: &Self) -> bool {
        let same = match (&self.timeline, &other.timeline) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        same && self.plan == other.plan
    }
}

const PARTS_KEPT: usize = 64;

pub(crate) struct Part {
    plan: Arc<RenderPlan>,
    starts: Vec<i64>,
    sources: Vec<Vec<Arc<str>>>,
    pub(crate) error: Option<String>,
}

impl Part {
    fn of(plan: Arc<RenderPlan>) -> Self {
        let mut starts = Vec::with_capacity(plan.video.len());
        let mut t = plan.range.0;
        let sources = (plan.video.iter())
            .map(|piece| {
                starts.push(t);
                t += piece.frames();
                let layers = piece.layers().into_iter();
                layers.map(|(l, _)| source_key(l, &plan)).collect()
            })
            .collect();
        Self {
            plan,
            starts,
            sources,
            error: None,
        }
    }

    fn near(timeline: &dyn Timeline, t: i64, whole: &RenderPlan) -> Self {
        match timeline.pictures(t) {
            Ok(plan) => Self::of(plan.into()),
            Err(e) => Self {
                error: Some(e.message),
                ..Self::of(Arc::new(RenderPlan {
                    video: vec![VideoPiece::black(whole.frames)],
                    ..whole.clone()
                }))
            },
        }
    }

    pub(crate) fn end(&self) -> i64 {
        self.plan.range.1
    }

    fn locate(&self, t: i64) -> (usize, i64) {
        let i = self.starts.partition_point(|&s| s <= t).saturating_sub(1);
        (i, t - self.starts.get(i).copied().unwrap_or(t))
    }

    fn goes_on(&self, old: &Self, t: i64) -> bool {
        let ((i, k), (j, l)) = (self.locate(t), old.locate(t));
        (self.end(), k) == (old.end(), l)
            && self.sources[i..] == old.sources[j..]
            && self.plan.video[i..] == old.plan.video[j..]
    }
}

enum Pictures {
    Whole(Arc<Part>),
    Near(Arc<dyn Timeline>, Mutex<Lru<i64, Arc<Part>, PARTS_KEPT>>),
}

pub(crate) struct Plan {
    pub(crate) played: Played,
    pub(crate) fonts: FontSet,
    luts: Stamps,
    pictures: Pictures,
    pub(crate) samples: i64,
    output_lut: OnceLock<Result<Option<vidcut_draw::screen::Lut>, String>>,
}

impl Plan {
    pub(crate) fn output_lut(&self) -> &Result<Option<vidcut_draw::screen::Lut>, String> {
        self.output_lut.get_or_init(|| {
            let path = self.head().output_lut.as_deref();
            let lut = path.map(crate::load_lut).transpose();
            lut.map_err(|e| e.to_string())
        })
    }

    pub(crate) fn keeping_output_lut_of(self, old: &Plan) -> Self {
        let kept = old.output_lut.get().and_then(|lut| lut.as_ref().ok());
        let same = kept.and_then(Option::as_ref).filter(|lut| {
            let path = self.head().output_lut.as_deref();
            path.and_then(|p| self.luts.get(p))
                .is_some_and(|s| s == lut.stamp())
        });
        if let Some(lut) = same {
            self.output_lut.get_or_init(|| Ok(Some(lut.clone())));
        }
        self
    }

    pub(crate) fn is(&self, played: &Played, luts: &Stamps) -> bool {
        self.luts == *luts && self.played == *played
    }

    pub(crate) fn new(played: impl Into<Played>) -> Self {
        let played = played.into();
        let luts = vidcut_media::files::lut_stamps(played.plan.lut_files());
        Self::stamped(played, luts)
    }

    pub(crate) fn stamped(played: Played, luts: Stamps) -> Self {
        let pictures = match &played.timeline {
            Some(timeline) => Pictures::Near(timeline.clone(), Mutex::default()),
            None => Pictures::Whole(Part::of(played.plan.clone()).into()),
        };
        Self {
            fonts: crate::font_set(&played.plan.fonts),
            samples: played.plan.samples(),
            played,
            luts,
            pictures,
            output_lut: OnceLock::new(),
        }
    }

    pub(crate) fn head(&self) -> &RenderPlan {
        &self.played.plan
    }

    pub(crate) fn part(&self, t: i64) -> Arc<Part> {
        let t = self.clamp(t);
        match &self.pictures {
            Pictures::Whole(part) => part.clone(),
            Pictures::Near(timeline, kept) => {
                let block = block_of(t);
                if let Some(part) = lock(kept).get(&block) {
                    return part.clone();
                }
                let part = Arc::new(Part::near(&**timeline, t, self.head()));
                lock(kept).insert(block, part.clone());
                part
            }
        }
    }

    pub(crate) fn goes_on(&self, old: &Plan, from: i64, to: i64) -> bool {
        if (self.fps(), self.first()) != (old.fps(), old.first()) {
            return false;
        }
        let mut t = from;
        while t < to {
            let part = self.part(t);
            if !part.goes_on(&old.part(t), t) {
                return false;
            }
            t = part.end();
        }
        true
    }

    pub(crate) fn fps(&self) -> Rational {
        self.head().fps
    }

    pub(crate) fn rate(&self) -> u32 {
        self.head().sample_rate
    }

    pub(crate) fn first(&self) -> i64 {
        self.head().range.0
    }

    pub(crate) fn last(&self) -> i64 {
        self.first() + (self.head().frames - 1).max(0)
    }

    pub(crate) fn clamp(&self, t: i64) -> i64 {
        t.clamp(self.first(), self.last())
    }

    pub(crate) fn id(&self, t: i64) -> Id {
        let t = self.clamp(t);
        let part = self.part(t);
        let (i, k) = part.locate(t);
        let Some(piece) = part.plan.video.get(i) else {
            return Id {
                source: "".into(),
                pos: (0, None),
                over: None,
            };
        };
        let pos = |l: &VideoPiece| {
            let at = match l {
                VideoPiece::Source { image, retime, .. }
                    if !matches!(image, Some(Image::Still)) && !retime.is_nearest() =>
                {
                    (l.exact(k) * 1_000_000.0).round() as i64
                }
                VideoPiece::Source { image, .. } if !matches!(image, Some(Image::Still)) => {
                    l.position(k)
                }
                VideoPiece::Generated { picture, .. } if picture.is_keyed() => k,
                VideoPiece::Flat { .. } => l.position(k),
                _ => 0,
            };
            (at, placed_now(l, k))
        };
        let keys = &part.sources[i];
        let layers = piece.layers();
        let smooths = piece.smooths();
        let over: Vec<Layer> = layers[1..]
            .iter()
            .zip(&smooths[1..])
            .zip(&keys[1..])
            .map(|(((l, ramp), smooth), key)| {
                let weight = ramp.map_or(0, |r| r.weight(k));
                let smoothed = smooth
                    .zip(*ramp)
                    .map(|(s, r)| (s.at(&r, k).to_bits(), s.retime, self.head().colors));
                (key.clone(), pos(l), weight, smoothed)
            })
            .collect();
        Id {
            source: keys[0].clone(),
            pos: pos(layers[0].0),
            over: (!over.is_empty()).then(|| over.into()),
        }
    }

    fn at<T: Default>(&self, t: i64, f: impl FnOnce(&VideoPiece, i64) -> T) -> T {
        let t = self.clamp(t);
        let part = self.part(t);
        let (i, k) = part.locate(t);
        (part.plan.video.get(i)).map_or_else(T::default, |piece| f(piece, k))
    }

    pub(crate) fn placed_at(&self, t: i64, preview: &[(ClipId, Picture)]) -> Vec<Vec<Placed>> {
        self.at(t, |p, k| placed_of(p, k, preview))
    }

    pub(crate) fn scales_at(&self, t: i64) -> Vec<Option<vidcut_project::model::Sharpness>> {
        self.at(t, |p, _| scales_of(p))
    }

    pub(crate) fn upscales_at(&self, t: i64) -> Vec<vidcut_project::model::Upscale> {
        self.at(t, |p, _| p.upscales())
    }

    pub(crate) fn retimes_at(&self, t: i64) -> Vec<Retime> {
        self.at(t, |p, _| p.retimes())
    }

    pub(crate) fn grade_at(&self, t: i64, preview: Option<Grade>) -> Option<Grade> {
        let grade = preview.or_else(|| self.part(t).plan.timeline_grade.clone())?;
        Some(match grade.is_keyed() || grade.is_tracked() {
            true => grade.at(t as f64).into_owned(),
            false => grade,
        })
    }

    pub(crate) fn fill_at(&self, t: i64) -> Fill {
        self.at(t, |piece, _| Fill::of_all(piece))
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.head().width, self.head().height)
    }

    pub(crate) fn pieces_from(&self, t: i64) -> (Vec<VideoPiece>, i64) {
        let t = self.clamp(t);
        let part = self.part(t);
        let (i, k) = part.locate(t);
        let mut pieces = part.plan.video[i.min(part.plan.video.len())..].to_vec();
        if let Some(first) = pieces.first_mut() {
            *first = cut(first, k);
        }
        (pieces, part.end())
    }

    pub(crate) fn piece_at(&self, t: i64) -> Option<(VideoPiece, i64)> {
        let t = self.clamp(t);
        self.at(t, |piece, k| Some((cut(piece, k), t - k)))
    }

    pub(crate) fn sample(&self, t: i64) -> i64 {
        self.fps().frame_to_sample(t - self.first(), self.rate())
    }

    pub(crate) fn frame_at_sample(&self, s: i64) -> i64 {
        self.clamp(self.first() + frame_of(self.fps(), s, self.rate()))
    }
}

pub(crate) fn previewed(placed: &[Placed], preview: &[(ClipId, Picture)]) -> Vec<Placed> {
    placed
        .iter()
        .map(|p| match preview.iter().find(|(c, _)| Some(*c) == p.clip) {
            Some((_, picture)) => Placed {
                picture: vidcut_project::model::working(picture.clone()),
                ..p.clone()
            },
            None => p.clone(),
        })
        .collect()
}

fn cut(piece: &VideoPiece, k: i64) -> VideoPiece {
    piece.part(k, piece.frames() - k)
}

fn source_key(piece: &VideoPiece, plan: &RenderPlan) -> Arc<str> {
    match piece {
        VideoPiece::Source {
            path,
            origin,
            image,
            color_space,
            alpha_mode,
            upscale,
            retime,
            placed,
            made: shape,
            input_lut,
            camera_raw,
            ..
        } => {
            let raw = camera_raw
                .as_ref()
                .and_then(|r| serde_json::to_string(r).ok())
                .map_or(String::new(), |s| format!("|raw:{s}"));
            let lut = input_lut.as_deref().map_or(String::new(), |lut| {
                format!("|{}", vidcut_media::files::lut_stamp(lut))
            });
            let mattes: Vec<_> = placed.iter().flat_map(|p| &p.mattes).collect();
            let lut = match mattes.is_empty() {
                true => lut,
                false => format!("{lut}|{mattes:?}"),
            };
            let pictures = || -> Vec<_> {
                placed
                    .iter()
                    .map(|p| {
                        let mut picture = p.picture.clone();
                        picture
                            .effects
                            .iter_mut()
                            .for_each(|e| e.render_cache = false);
                        (picture, p.mapped, &p.follow, &p.effect_follows)
                    })
                    .collect()
            };
            let made = if !retime.is_nearest() {
                let placed = pictures();
                format!(
                    "|{upscale:?}|{}x{}|{:?}|{:?}|{placed:?}|{retime:?}",
                    plan.width, plan.height, plan.colors, plan.resize_filter
                )
            } else if shape.is_some() {
                format!("|{:?}", pictures())
            } else if upscale.ai() {
                let detail =
                    (!placed.is_empty()).then(|| vidcut_plan::place::detail(placed).to_bits());
                format!(
                    "|{:?}|{}x{}|{:?}|{detail:?}",
                    upscale.upscaler, plan.width, plan.height, plan.colors
                )
            } else {
                String::new()
            };
            format!(
                "{path:?}|{:x}|{image:?}|{}|{}|{alpha_mode:?}{made}{lut}{raw}",
                origin.to_bits(),
                plan.fps,
                color_space.key()
            )
            .into()
        }
        VideoPiece::Black { .. } => format!("black|{}x{}", plan.width, plan.height).into(),
        VideoPiece::Adjustment { .. } => {
            format!("adjustment|{}x{}", plan.width, plan.height).into()
        }
        VideoPiece::Generated { picture, .. } => format!(
            "generated|{}x{}|{:?}|{:?}|{picture:?}",
            plan.width, plan.height, plan.colors, plan.fonts
        )
        .into(),
        VideoPiece::Flat {
            pieces,
            timeline_grade,
            grade_from,
            grade_phase,
            grade_pace,
            ..
        } => {
            let luts: Vec<String> = piece
                .lut_files()
                .into_iter()
                .map(vidcut_media::files::lut_stamp)
                .collect();
            format!(
                "flat|{}x{}|{:?}|{:?}|{:?}|{pieces:?}|{timeline_grade:?}|{grade_from}|{}|{grade_pace:?}|{luts:?}",
                plan.width,
                plan.height,
                plan.colors,
                plan.resize_filter,
                plan.fonts,
                grade_phase.to_bits()
            )
            .into()
        }
        VideoPiece::Mix { .. } => format!("black|{}x{}", plan.width, plan.height).into(),
    }
}

fn placed_now(piece: &VideoPiece, k: i64) -> Option<Keyed> {
    match piece {
        VideoPiece::Source {
            image,
            retime,
            placed,
            ..
        } if !matches!(image, Some(Image::Still)) && !retime.is_nearest() => Some(
            placed
                .iter()
                .map(|p| {
                    let at = p.source_after(k);
                    let moves = p.picture.is_keyed() || p.follows() || p.steadied().is_some();
                    let boxes = p.stamp_at(at);
                    (moves.then_some(at), p.run.map(|r| r.after(k)), boxes)
                })
                .collect(),
        ),
        _ => None,
    }
}

pub(crate) fn frame_of(fps: Rational, sample: i64, rate: u32) -> i64 {
    if sample <= 0 || rate == 0 {
        return 0;
    }
    let mut frame = (i128::from(sample) * i128::from(fps.num())
        / (i128::from(rate) * i128::from(fps.den()))) as i64;
    while frame > 0 && fps.frame_to_sample(frame, rate) > sample {
        frame -= 1;
    }
    while fps.frame_to_sample(frame + 1, rate) <= sample {
        frame += 1;
    }
    frame
}

pub(crate) fn placed_of(
    piece: &VideoPiece,
    k: i64,
    preview: &[(ClipId, Picture)],
) -> Vec<Vec<Placed>> {
    piece
        .layers()
        .into_iter()
        .zip(piece.smooths())
        .map(|((l, _), smooth)| {
            let mut placed: Vec<Placed> = l.placed().iter().map(|p| p.after(k)).collect();
            if let Some(smooth) = smooth {
                smooth.lay(&mut placed);
            }
            previewed(&placed, preview)
        })
        .collect()
}

pub(crate) fn scales_of(piece: &VideoPiece) -> Vec<Option<vidcut_project::model::Sharpness>> {
    piece
        .layers()
        .into_iter()
        .map(|(l, _)| match l {
            VideoPiece::Source { upscale, .. } => (!upscale.is_off()).then_some(upscale.sharpness),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use vidcut_plan::render::{Placed, RenderPlan, VideoPiece};
    use vidcut_project::model::{Picture, Retime, Upscale, Upscaler};
    use vidcut_project::time::Rational;

    use super::source_key;

    fn plan() -> RenderPlan {
        RenderPlan {
            fps: Rational::new(30, 1).unwrap(),
            width: 64,
            height: 36,
            sample_rate: 48_000,
            channels: 2,
            frames: 10,
            video: Vec::new(),
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: 0,
            range: (0, 10),
            lead: 0,
            name: "keys".into(),
            colors: vidcut_project::model::TimelineSpace::Sdr,
            output_colors: None,
            output_lut: None,
            timeline_grade: None,
            fields: false,
            fonts: Vec::new(),
            resize_filter: Default::default(),
        }
    }

    fn piece(upscale: Upscale, retime: Retime, zoom: f64, start: i64) -> VideoPiece {
        VideoPiece::Source {
            media: Some(vidcut_project::model::NextIds::first().alloc_media()),
            path: "clip.mp4".into(),
            origin: 0.0,
            source_frame: 0,
            phase: 0.0,
            per_frame: Rational::ONE,
            media_frames: None,
            frames: 10,
            image: None,
            pace: Default::default(),
            color_space: Default::default(),
            alpha_mode: Default::default(),
            upscale,
            retime,
            placed: vec![Placed {
                clip: Some(vidcut_project::model::NextIds::first().alloc_clip()),
                transition: None,
                picture: Picture {
                    zoom: Some([zoom, zoom]),
                    ..Picture::default()
                },
                mapped: None,
                run: None,
                source: 0,
                frame: 0,
                start,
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
            }],
            cache: Default::default(),
            excluded: false,
            made: None,
            input_lut: None,
            camera_raw: None,
        }
    }

    #[test]
    fn a_made_frame_misses_after_a_zoom() {
        let off = Upscale::default();
        let before = source_key(&piece(off, Retime::FrameBlend, 2.0, 0), &plan());
        let after = source_key(&piece(off, Retime::FrameBlend, 1.5, 0), &plan());
        assert_ne!(before, after);
    }

    #[test]
    fn an_upscaled_frame_stays_kept_after_a_move() {
        let ai = Upscale {
            on: true,
            upscaler: Upscaler::AiFast,
            ..Upscale::default()
        };
        let before = source_key(&piece(ai, Retime::Nearest, 2.0, 0), &plan());
        let after = source_key(&piece(ai, Retime::Nearest, 2.0, 48), &plan());
        assert_eq!(before, after);
    }

    #[test]
    fn source_key_tracks_resize_filter_on_retimed_and_flat_pieces() {
        use vidcut_project::model::ResizeFilter;

        let off = Upscale::default();
        let retimed = piece(off, Retime::FrameBlend, 2.0, 0);
        let flat = VideoPiece::Flat {
            frames: 1,
            pieces: std::sync::Arc::from([VideoPiece::black(1)]),
            placed: Vec::new(),
            skip: 0,
            excluded: false,
            timeline_grade: None,
            grade_from: 0,
            grade_phase: 0.0,
            grade_pace: vidcut_plan::render::Pace::default(),
        };
        let mut sharper = plan();
        sharper.resize_filter = ResizeFilter::Sharper;
        let mut boxed = plan();
        boxed.resize_filter = ResizeFilter::Box;
        assert_ne!(source_key(&retimed, &sharper), source_key(&retimed, &boxed));
        assert_ne!(source_key(&flat, &sharper), source_key(&flat, &boxed));
        let mut lettered = sharper.clone();
        lettered.fonts = vec![vidcut_project::model::ProjectFont {
            path: "a.ttf".into(),
            size: 1,
            mtime_ns: 1,
        }];
        assert_ne!(source_key(&flat, &sharper), source_key(&flat, &lettered));
    }
}
