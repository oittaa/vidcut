use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use vidcut_core::model::Retime;
use vidcut_core::render::{Image, Placed, RenderPlan, Run, VideoPiece};
use vidcut_core::time::Rational;

use crate::burn::FontSet;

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
    Option<(u64, Retime, vidcut_core::model::TimelineSpace)>,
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

pub(crate) struct Plan {
    pub(crate) plan: RenderPlan,
    pub(crate) fonts: FontSet,
    luts: Stamps,
    starts: Vec<i64>,
    sources: Vec<Vec<Arc<str>>>,
    pub(crate) samples: i64,
    output_lut: OnceLock<Result<Option<crate::screen::Lut>, String>>,
}

impl Plan {
    pub(crate) fn output_lut(&self) -> &Result<Option<crate::screen::Lut>, String> {
        self.output_lut.get_or_init(|| {
            let path = self.plan.output_lut.as_deref();
            let lut = path.map(crate::screen::load_lut).transpose();
            lut.map_err(|e| e.to_string())
        })
    }

    pub(crate) fn keeping_output_lut_of(self, old: &Plan) -> Self {
        let kept = old.output_lut.get().and_then(|lut| lut.as_ref().ok());
        let same = kept.and_then(Option::as_ref).filter(|lut| {
            let path = self.plan.output_lut.as_deref();
            path.and_then(|p| self.luts.get(p))
                .is_some_and(|s| s == lut.stamp())
        });
        if let Some(lut) = same {
            self.output_lut.get_or_init(|| Ok(Some(lut.clone())));
        }
        self
    }

    pub(crate) fn is(&self, plan: &RenderPlan, luts: &Stamps) -> bool {
        self.luts == *luts && self.plan == *plan
    }

    pub(crate) fn new(plan: RenderPlan) -> Self {
        let luts = plan.lut_stamps();
        Self::stamped(plan, luts)
    }

    pub(crate) fn stamped(plan: RenderPlan, luts: Stamps) -> Self {
        let fonts = FontSet::of(&plan.fonts);
        let mut starts = Vec::with_capacity(plan.video.len());
        let mut t = 0;
        let sources = plan
            .video
            .iter()
            .map(|piece| {
                starts.push(t);
                t += piece.frames();
                piece
                    .layers()
                    .into_iter()
                    .map(|(l, _)| source_key(l, &plan))
                    .collect()
            })
            .collect();
        let samples = plan.samples();
        Self {
            plan,
            fonts,
            luts,
            starts,
            sources,
            samples,
            output_lut: OnceLock::new(),
        }
    }

    pub(crate) fn fps(&self) -> Rational {
        self.plan.fps
    }

    pub(crate) fn rate(&self) -> u32 {
        self.plan.sample_rate
    }

    pub(crate) fn first(&self) -> i64 {
        self.plan.range.0
    }

    pub(crate) fn last(&self) -> i64 {
        self.plan.range.0 + (self.plan.frames - 1).max(0)
    }

    pub(crate) fn clamp(&self, t: i64) -> i64 {
        t.clamp(self.first(), self.last())
    }

    fn locate(&self, t: i64) -> (usize, i64) {
        let rel = self.clamp(t) - self.first();
        let i = self.starts.partition_point(|&s| s <= rel).saturating_sub(1);
        (i, rel - self.starts.get(i).copied().unwrap_or(0))
    }

    pub(crate) fn id(&self, t: i64) -> Id {
        let (i, k) = self.locate(t);
        let Some(piece) = self.plan.video.get(i) else {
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
        let keys = &self.sources[i];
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
                    .map(|(s, r)| (s.at(&r, k).to_bits(), s.retime, self.plan.colors));
                (key.clone(), pos(l), weight, smoothed)
            })
            .collect();
        Id {
            source: keys[0].clone(),
            pos: pos(layers[0].0),
            over: (!over.is_empty()).then(|| over.into()),
        }
    }

    pub(crate) fn placed_at(
        &self,
        t: i64,
        preview: &[(String, vidcut_core::model::Picture)],
    ) -> Vec<Vec<vidcut_core::render::Placed>> {
        let (i, k) = self.locate(t);
        self.plan
            .video
            .get(i)
            .map(|p| placed_of(p, k, preview))
            .unwrap_or_default()
    }

    pub(crate) fn scales_at(&self, t: i64) -> Vec<Option<vidcut_core::model::Sharpness>> {
        let (i, _) = self.locate(t);
        self.plan.video.get(i).map(scales_of).unwrap_or_default()
    }

    pub(crate) fn upscales_at(&self, t: i64) -> Vec<vidcut_core::model::Upscale> {
        let (i, _) = self.locate(t);
        self.plan
            .video
            .get(i)
            .map(VideoPiece::upscales)
            .unwrap_or_default()
    }

    pub(crate) fn retimes_at(&self, t: i64) -> Vec<vidcut_core::model::Retime> {
        let (i, _) = self.locate(t);
        self.plan
            .video
            .get(i)
            .map(VideoPiece::retimes)
            .unwrap_or_default()
    }

    pub(crate) fn fill_at(&self, t: i64) -> Fill {
        let (i, _) = self.locate(t);
        self.plan.video.get(i).map_or(Fill::ALL, |piece| {
            let made = Fill {
                behind: false,
                lead: false,
                made: true,
                ..Fill::ALL
            };
            piece
                .layers()
                .into_iter()
                .fold(Fill::ALL, |f, (l, _)| f.and(Fill::of(l)))
                .and(
                    match piece.smooths().into_iter().flatten().any(|s| s.retime.ai()) {
                        true => made,
                        false => Fill::ALL,
                    },
                )
        })
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.plan.width, self.plan.height)
    }

    pub(crate) fn pieces_from(&self, t: i64) -> Vec<VideoPiece> {
        let (i, k) = self.locate(t);
        let mut pieces = self.plan.video[i.min(self.plan.video.len())..].to_vec();
        if let Some(first) = pieces.first_mut() {
            *first = cut(first, k);
        }
        pieces
    }

    pub(crate) fn piece_at(&self, t: i64) -> Option<(VideoPiece, i64)> {
        let (i, k) = self.locate(t);
        let piece = self.plan.video.get(i)?;
        Some((cut(piece, k), self.clamp(t) - k))
    }

    pub(crate) fn sample(&self, t: i64) -> i64 {
        self.fps().frame_to_sample(t - self.first(), self.rate())
    }

    pub(crate) fn frame_at_sample(&self, s: i64) -> i64 {
        self.clamp(self.first() + frame_of(self.fps(), s, self.rate()))
    }
}

pub(crate) fn previewed(
    placed: &[Placed],
    preview: &[(String, vidcut_core::model::Picture)],
) -> Vec<Placed> {
    placed
        .iter()
        .map(|p| match preview.iter().find(|(clip, _)| *clip == p.clip) {
            Some((_, picture)) => Placed {
                picture: vidcut_core::ops::picture::working(picture.clone()),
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
                format!("|{}", vidcut_core::cube::stamp(lut))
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
                        let follow = p.follow.as_ref().map(|f| f.stamp());
                        let effect_follows: Vec<(usize, u64)> = p
                            .effect_follows
                            .iter()
                            .map(|(i, f)| (*i, f.stamp()))
                            .collect();
                        (picture, p.mapped, follow, effect_follows)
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
                    (!placed.is_empty()).then(|| vidcut_core::place::detail(placed).to_bits());
                format!(
                    "|{:?}|{}x{}|{:?}|{detail:?}",
                    upscale.upscaler, plan.width, plan.height, plan.colors
                )
            } else {
                String::new()
            };
            format!(
                "{}|{:x}|{image:?}|{}|{}|{alpha_mode:?}{made}{lut}{raw}",
                path.display(),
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
            grade_pace,
            ..
        } => {
            let luts: Vec<String> = piece
                .lut_files()
                .into_iter()
                .map(vidcut_core::cube::stamp)
                .collect();
            format!(
                "flat|{}x{}|{:?}|{:?}|{:?}|{pieces:?}|{timeline_grade:?}|{grade_from}|{grade_pace:?}|{luts:?}",
                plan.width, plan.height, plan.colors, plan.resize_filter, plan.fonts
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
    preview: &[(String, vidcut_core::model::Picture)],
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

pub(crate) fn scales_of(piece: &VideoPiece) -> Vec<Option<vidcut_core::model::Sharpness>> {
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
    use vidcut_core::model::{Picture, Retime, Upscale, Upscaler};
    use vidcut_core::render::{Placed, RenderPlan, VideoPiece};
    use vidcut_core::time::Rational;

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
            colors: vidcut_core::model::TimelineSpace::Sdr,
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
            media: "m".into(),
            path: "clip.mp4".into(),
            origin: 0.0,
            source_frame: 0,
            phase: 0.0,
            per_frame: Rational::ONE,
            frames: 10,
            image: None,
            pace: Default::default(),
            color_space: Default::default(),
            alpha_mode: Default::default(),
            upscale,
            retime,
            placed: vec![Placed {
                clip: "c".into(),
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
        use vidcut_core::model::ResizeFilter;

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
            grade_pace: vidcut_core::render::Pace::default(),
        };
        let mut sharper = plan();
        sharper.resize_filter = ResizeFilter::Sharper;
        let mut boxed = plan();
        boxed.resize_filter = ResizeFilter::Box;
        assert_ne!(source_key(&retimed, &sharper), source_key(&retimed, &boxed));
        assert_ne!(source_key(&flat, &sharper), source_key(&flat, &boxed));
        let mut lettered = sharper.clone();
        lettered.fonts = vec![vidcut_core::model::ProjectFont {
            path: "a.ttf".into(),
            size: 1,
            mtime_ns: 1,
        }];
        assert_ne!(source_key(&flat, &sharper), source_key(&flat, &lettered));
    }
}
