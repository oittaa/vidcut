use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use vidcut_core::export::AlphaOut;
use vidcut_core::generators::Pattern;
use vidcut_core::lru::Lru;
use vidcut_core::model::{
    AlphaMode, ColorSpace, Grade, Retime, SubtitleStyle, TimelineSpace, Upscale, Upscaler,
};
use vidcut_core::place::Placing;
use vidcut_core::render::{
    Generated, Image, Pace, Placed, Shape, ShownTitle, Smooth, VideoPiece, WHOLE,
};
use vidcut_core::time::Rational;

use super::ahead::Ahead;
use super::make::{Fitting, Maker};
use crate::burn::FontSet;
use crate::decode::{Input, Reading, VideoReader};
use crate::error::{Error, Result};
use crate::ffmpeg::{self, format, frame};
use crate::player::{AlphaUse, Cached, Canvas, Fit, Made, Origin, Sampling, Upscaled};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Clock {
    pub(crate) origin: f64,
    frame: f64,
}

impl Clock {
    pub(crate) fn of(fps: Rational, origin: f64, per_frame: Rational) -> Self {
        let frame = fps.frames_to_secs(1) * per_frame.den() as f64 / per_frame.num() as f64;
        Self { origin, frame }
    }

    pub(crate) fn of_piece(piece: &VideoPiece, fps: Rational) -> Option<Self> {
        match piece {
            VideoPiece::Source {
                origin, per_frame, ..
            } => Some(Self::of(fps, *origin, *per_frame)),
            _ => None,
        }
    }

    pub(crate) fn target(self, pos: i64) -> f64 {
        self.origin + (pos as f64 - 0.5) * self.frame
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pictures {
    Video,
    Still,
    Sequence { count: u64 },
}

impl Pictures {
    fn of(image: Option<&Image>) -> Self {
        match image {
            Some(Image::Still) => Self::Still,
            Some(Image::Sequence(numbered)) => Self::Sequence {
                count: numbered.count,
            },
            None => Self::Video,
        }
    }

    fn reading(self, reading: Reading) -> Reading {
        match self {
            Self::Still => Reading::Frames,
            Self::Video | Self::Sequence { .. } => reading,
        }
    }
}

pub(crate) fn frame_ref(src: &frame::Video) -> Result<frame::Video> {
    let mut dst = frame::Video::empty();
    let ret = unsafe { ffmpeg::ffi::av_frame_ref(dst.as_mut_ptr(), src.as_ptr()) };
    if ret < 0 {
        return Err(Error::Ffmpeg {
            context: "referencing a frame".into(),
            source: ffmpeg::Error::from(ret),
        });
    }
    Ok(dst)
}

#[derive(Default)]
struct Drawings {
    colors: Option<(Look, frame::Video)>,
    matte: Option<(Look, frame::Video)>,
}

impl Drawings {
    fn of(&mut self, matte: bool) -> &mut Option<(Look, frame::Video)> {
        match matte {
            true => &mut self.matte,
            false => &mut self.colors,
        }
    }
}

type Drawn = Lru<Option<i64>, Drawings, 2>;

const GENERATED_KEPT: usize = 2;

const TITLES_KEPT: usize = 2;

pub(crate) type Form = (crate::screen::held::Depth, TimelineSpace);

const PLAIN: Form = (crate::screen::held::Depth::Eight, TimelineSpace::Sdr);

fn form_of(f: &frame::Video) -> Form {
    (
        crate::screen::held::Depth::of(f),
        crate::color::Source::of(f).timeline_space(),
    )
}

fn upscale_form(upscaler: Upscaler, timeline: TimelineSpace) -> Form {
    use crate::screen::held::Depth;
    match upscaler {
        Upscaler::AiFast | Upscaler::AiSlow | Upscaler::Macos => (Depth::Float, timeline),
        Upscaler::Classic => (Depth::Sixteen, timeline),
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Through {
    mode: AlphaMode,
    matte: bool,
}

#[derive(Clone, PartialEq)]
struct Look {
    size: (u32, u32),
    kernel: u32,
    placed: Vec<Placed>,
    frame: (u32, u32),
    origin: (u32, u32),
    form: Form,
    rounded: bool,
    alpha: Option<Through>,
    lut: Option<crate::screen::Lut>,
    matted: bool,
    fonts: FontSet,
}

struct Matte {
    frame: frame::Video,
    mode: AlphaMode,
    alpha_use: AlphaUse,
}

impl Matte {
    fn of(frame: frame::Video, source: AlphaMode, straight_colors: bool) -> Self {
        let (mode, alpha_use) = match (source, straight_colors) {
            (AlphaMode::Premultiplied, _) => (AlphaMode::Premultiplied, AlphaUse::Shown),
            (_, true) => (AlphaMode::Straight, AlphaUse::Shown),
            (_, false) => (AlphaMode::Premultiplied, AlphaUse::TakenOut),
        };
        Self {
            frame,
            mode,
            alpha_use,
        }
    }

    fn again(&self) -> Result<Self> {
        Ok(Self {
            frame: frame_ref(&self.frame)?,
            mode: self.mode,
            alpha_use: self.alpha_use,
        })
    }
}

impl Look {
    fn fitted(size: (u32, u32), kernel: u32, form: Form) -> Self {
        Self {
            size,
            kernel,
            placed: Vec::new(),
            frame: size,
            origin: (0, 0),
            form,
            rounded: false,
            alpha: None,
            lut: None,
            matted: false,
            fonts: FontSet::default(),
        }
    }

    fn rounded(size: (u32, u32), kernel: u32, form: Form) -> Self {
        Self {
            rounded: true,
            ..Self::fitted(size, kernel, form)
        }
    }

    fn whole(placed: &[Placed], frame: (u32, u32), kernel: u32, form: Form) -> Self {
        Self {
            size: frame,
            kernel,
            placed: placed.to_vec(),
            frame,
            origin: (0, 0),
            form,
            rounded: false,
            alpha: None,
            lut: None,
            matted: false,
            fonts: FontSet::default(),
        }
    }

    fn with_lut(self, lut: Option<crate::screen::Lut>) -> Self {
        Self { lut, ..self }
    }

    fn with_fonts(self, fonts: FontSet) -> Self {
        Self { fonts, ..self }
    }

    fn plain(&self, size: (u32, u32)) -> bool {
        self.placed.is_empty() && self.size == size && self.lut.is_none()
    }

    fn with_alpha(self, mode: AlphaMode, matte: bool) -> Self {
        Self {
            alpha: Some(Through { mode, matte }),
            ..self
        }
    }

    fn matted(self) -> Self {
        Self {
            matted: true,
            ..self
        }
    }
}

struct Source {
    reader: VideoReader,
    tick: f64,
    clock: Clock,
    source_frame: i64,
    target: f64,
    current: Option<(frame::Video, f64)>,
    prev: Option<(frame::Video, f64)>,
    prev2: Option<(frame::Video, f64)>,
    lumas: Lru<Option<i64>, Vec<u8>, 3>,
    retime: Retime,
    retimer: Option<crate::interpolate::User>,
    rgb: Drawn,
    matte: Option<Matte>,
    dynamic: frame::Video,
    meter: Option<crate::light::Meter>,
    light: Option<crate::light::FrameLight>,
    normalized: Option<frame::Video>,
    pictures: Pictures,
    fitting: Fitting,
    decoder: Option<crate::hw::Kind>,
    reversed: Vec<Reversed>,
    left: Option<Instant>,
    scale: Upscale,
    ai: Option<crate::upscale::User>,
    told: bool,
    upright: bool,
    sampling: Sampling,
    looks: (Option<Look>, u64),
    scaled: Lru<PictureId, frame::Video, 2>,
    gpu: Option<crate::hw::GpuDecoder>,
    ahead: Option<VideoReader>,
    run: Option<Session>,
    queued: VecDeque<frame::Video>,
    drawn: Option<Single>,
    keeper: Option<crate::hw::Keeper>,
    unkept: bool,
    before: Option<frame::Video>,
    woven: Option<Weave>,
    made: Lru<Option<i64>, frame::Video, 3>,
    how: Made,
    upscaled: Option<Upscaled>,
    kept: Option<Arc<[Arc<Cached>]>>,
    skipped: bool,
    lut: Option<crate::screen::Lut>,
    premultiplied: bool,
    lut_in: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Take {
    Picture,
    Pass,
    Skip,
}

type Weave = (bool, Option<frame::Video>, Option<frame::Video>);

fn weave_ref(w: &Weave) -> Result<Weave> {
    let copy = |f: &Option<frame::Video>| f.as_ref().map(frame_ref).transpose();
    Ok((w.0, copy(&w.1)?, copy(&w.2)?))
}

type ScaledPair = (frame::Video, frame::Video, (u32, u32));

const DECODE_AHEAD: f64 = 1.0;

const REVERSED_BYTES: usize = 256 << 20;
const REVERSED_MOST: i64 = 64;

const LEFT_FOR: Duration = Duration::from_secs(10);

const LEFT_MOST: usize = 4;
const LEFT_ON_GPU: usize = 2;

fn staying(left: &[(Duration, bool)]) -> Vec<bool> {
    let mut newest: Vec<usize> = (0..left.len()).collect();
    newest.sort_by_key(|&i| left[i].0);
    let mut stays = vec![false; left.len()];
    let (mut kept, mut on_gpu) = (0, 0);
    for i in newest {
        let (age, gpu) = left[i];
        if age >= LEFT_FOR || kept == LEFT_MOST || (gpu && on_gpu == LEFT_ON_GPU) {
            continue;
        }
        stays[i] = true;
        kept += 1;
        on_gpu += usize::from(gpu);
    }
    stays
}

struct Reversed {
    input: Input,
    pos: i64,
    at: Option<i64>,
    frame: frame::Video,
    matte: Option<Matte>,
    woven: Option<Weave>,
    how: Made,
    upscaled: Option<Upscaled>,
    lut_in: bool,
}

impl Source {
    #[allow(clippy::too_many_arguments)]
    fn open(
        input: &Input,
        clock: Clock,
        source_frame: i64,
        target: f64,
        pictures: Pictures,
        decoder: Option<&crate::hw::GpuDecoder>,
        reading: Reading,
        measure: bool,
        (color_space, upscale): (ColorSpace, Upscale),
        wide_timeline: bool,
    ) -> Result<Source> {
        let video = pictures == Pictures::Video;
        let mut reader =
            VideoReader::open_as(input, decoder.filter(|_| video), pictures.reading(reading))?;
        reader.set_color_space(color_space);
        let kept = crate::render_cache::kept(input);
        if kept.is_some() && wide_timeline {
            reader.set_wide_gamut(true);
        }
        reader.keep_fields();
        let ahead_gpu = decoder.filter(|_| video).cloned();
        let fitting = Fitting::none();
        let decoder = reader.gpu();
        let tb = reader.time_base();
        let mut source = Source {
            reader,
            tick: f64::from(tb.numerator()) / f64::from(tb.denominator()),
            clock,
            source_frame,
            target,
            current: None,
            prev: None,
            prev2: None,
            lumas: Lru::new(),
            retime: Retime::Nearest,
            retimer: None,
            rgb: Lru::new(),
            matte: None,
            dynamic: frame::Video::empty(),
            meter: measure.then(crate::light::Meter::new),
            light: None,
            normalized: None,
            pictures,
            fitting,
            decoder,
            reversed: Vec::new(),
            left: None,
            scale: upscale,
            ai: crate::upscale::User::of(upscale),
            told: false,
            upright: false,
            lut: None,
            premultiplied: false,
            lut_in: false,
            sampling: Sampling::Own,
            looks: (None, 0),
            scaled: Lru::new(),
            gpu: ahead_gpu,
            ahead: None,
            run: None,
            queued: VecDeque::new(),
            drawn: None,
            keeper: None,
            unkept: false,
            before: None,
            woven: None,
            made: Lru::new(),
            how: Made::Source(None),
            upscaled: None,
            kept,
            skipped: false,
        };
        if pictures == Pictures::Still {
            source.advance(target)?;
        } else {
            source.seek(target)?;
            source.advance(target)?;
        }
        Ok(source)
    }

    fn bare(
        input: &Input,
        clock: Clock,
        pictures: Pictures,
        decoder: Option<&crate::hw::GpuDecoder>,
        reading: Reading,
        measure: bool,
        (color_space, wide_timeline): (ColorSpace, bool),
    ) -> Result<Source> {
        let mut reader = VideoReader::open_as(input, decoder, pictures.reading(reading))?;
        reader.set_color_space(color_space);
        let kept = crate::render_cache::kept(input);
        if kept.is_some() && wide_timeline {
            reader.set_wide_gamut(true);
        }
        reader.keep_fields();
        let ahead_gpu = decoder.cloned();
        let decoder = reader.gpu();
        let tb = reader.time_base();
        Ok(Source {
            reader,
            tick: f64::from(tb.numerator()) / f64::from(tb.denominator()),
            clock,
            source_frame: 0,
            target: 0.0,
            current: None,
            prev: None,
            prev2: None,
            lumas: Lru::new(),
            retime: Retime::Nearest,
            retimer: None,
            rgb: Lru::new(),
            matte: None,
            dynamic: frame::Video::empty(),
            meter: measure.then(crate::light::Meter::new),
            light: None,
            normalized: None,
            pictures,
            fitting: Fitting::none(),
            decoder,
            reversed: Vec::new(),
            left: None,
            scale: Upscale::default(),
            ai: None,
            told: false,
            upright: false,
            lut: None,
            premultiplied: false,
            lut_in: false,
            sampling: Sampling::Own,
            looks: (None, 0),
            scaled: Lru::new(),
            gpu: ahead_gpu,
            ahead: None,
            run: None,
            queued: VecDeque::new(),
            drawn: None,
            keeper: None,
            unkept: false,
            before: None,
            woven: None,
            made: Lru::new(),
            how: Made::Source(None),
            upscaled: None,
            kept,
            skipped: false,
        })
    }

    fn set_wide_gamut(&mut self, wide: bool) {
        let wide = wide && self.kept.is_some();
        if self.reader.wide_gamut() == wide {
            return;
        }
        self.reader.set_wide_gamut(wide);
        if let Some(r) = self.ahead.as_mut() {
            r.set_wide_gamut(wide);
        }
        self.made.clear();
        self.rgb.clear();
        if let Some((f, _)) = self.current.as_mut() {
            crate::color::mark_wide_gamut(f, wide);
        }
        if let Some((f, _)) = self.prev.as_mut() {
            crate::color::mark_wide_gamut(f, wide);
        }
        if let Some((f, _)) = self.prev2.as_mut() {
            crate::color::mark_wide_gamut(f, wide);
        }
        if let Some(f) = self.normalized.as_mut() {
            crate::color::mark_wide_gamut(f, wide);
        }
        for f in &mut self.queued {
            crate::color::mark_wide_gamut(f, wide);
        }
    }

    fn seek(&mut self, target: f64) -> Result<()> {
        self.reader.seek((target / self.tick).floor() as i64)?;
        self.queued.clear();
        self.target = target;
        self.current = None;
        self.prev = None;
        self.prev2 = None;
        self.light = None;
        self.normalized = None;
        self.before = None;
        self.woven = None;
        self.made.clear();
        Ok(())
    }

    fn advance(&mut self, target: f64) -> Result<bool> {
        if std::mem::take(&mut self.skipped) && !self.reads_on(target) {
            self.run = None;
            self.seek(target)?;
        }
        let behind = match &self.current {
            Some(_) => target < self.target - 1e-6,
            None => self
                .reader
                .passes_before()
                .is_some_and(|p| p as f64 * self.tick > target + 1e-6),
        };
        if self.pictures != Pictures::Still && behind {
            self.seek(target)?;
        }
        self.target = target;
        let mut changed = false;
        while self
            .current
            .as_ref()
            .is_none_or(|(_, t)| *t < target - 1e-6)
        {
            let next = match self.queued.pop_front() {
                Some(f) => Some(f),
                None => self.reader.next_frame()?,
            };
            match next {
                Some(f) => {
                    self.miss(&f)?;
                    let t = f.pts().unwrap_or(0) as f64 * self.tick;
                    self.dynamic = frame::Video::empty();
                    let all = crate::hdr::Dynamic {
                        hdr10plus: true,
                        dolby_vision: true,
                    };
                    crate::hdr::copy_dynamic(&f, &mut self.dynamic, all)?;
                    self.before = match &self.current {
                        Some((f, _)) => Some(frame_ref(f)?),
                        None => self.reader.take_skipped(),
                    };
                    if !self.retime.is_nearest() {
                        self.prev2 = self.prev.take();
                        self.prev = self.current.take();
                    }
                    self.current = Some((f, t));
                    self.light = None;
                    changed = true;
                }
                None => {
                    let shown = self.current.as_ref().map(|(f, _)| f.pts().unwrap_or(0));
                    let missing = match (shown, self.pictures) {
                        (None, _) => String::new(),
                        (Some(k), Pictures::Sequence { count }) if k + 1 < count as i64 => {
                            let first = match self.reader.input() {
                                Input::Sequence { first, .. } => *first,
                                Input::File { .. } => 0,
                            };
                            format!(
                                ": picture {} of {count} (file number {}) is missing",
                                k + 1,
                                first + k as u64 + 1
                            )
                        }
                        (Some(_), _) => break,
                    };
                    return Err(Error::Invalid(format!(
                        "{} ends before {target:.3} s{missing}",
                        self.reader.path().display()
                    )));
                }
            }
        }
        if changed
            && let Some(meter) = self.meter.as_mut()
            && !crate::hdr::has_hdr10plus(&self.dynamic)
        {
            let (f, _) = self.current.as_ref().expect("have a frame");
            self.light = meter.measure(f).ok();
        }
        Ok(changed)
    }

    fn reposition(&mut self, clock: Clock, source_frame: i64, target: f64) -> Result<()> {
        self.clock = clock;
        self.source_frame = source_frame;
        if !self.reads_on(target) {
            self.seek(target)?;
        }
        Ok(())
    }

    fn reads_on(&self, target: f64) -> bool {
        if self.pictures == Pictures::Still {
            return true;
        }
        match &self.current {
            Some((_, t)) => target >= self.target && target - t <= DECODE_AHEAD,
            None => self
                .reader
                .pending_pts()
                .map(|p| p as f64 * self.tick)
                .is_some_and(|t| {
                    t <= target + 1e-6
                        && (target <= self.target + 1e-6 || target - t <= DECODE_AHEAD)
                }),
        }
    }

    fn leave(&mut self, now: Instant) {
        if self.left.is_none() {
            self.left = Some(now);
            self.reversed.clear();
        }
        self.run = None;
        self.ai = None;
        self.retimer = None;
        self.rgb.clear();
        self.scaled.clear();
    }

    fn back(&mut self) {
        self.left = None;
        if self.ai.is_none() {
            self.ai = crate::upscale::User::of(self.scale);
        }
        if self.retimer.is_none() {
            self.retimer = crate::interpolate::User::of(self.retime);
        }
    }

    fn set_lut(&mut self, lut: Option<crate::screen::Lut>, premultiplied: bool) {
        if self.lut != lut || self.premultiplied != premultiplied {
            self.lut = lut;
            self.premultiplied = premultiplied;
            self.normalized = None;
            self.reversed.clear();
        }
    }

    fn lut_on_drawing(
        &self,
        upscaled: Option<Upscaler>,
        timeline: TimelineSpace,
    ) -> Option<crate::screen::Lut> {
        match upscaled {
            Some(u) if upscale_form(u, timeline).1 == timeline => None,
            _ => self.lut.clone(),
        }
    }

    fn set_retime(&mut self, retime: Retime) {
        if self.retime == retime {
            return;
        }
        self.retime = retime;
        self.retimer = crate::interpolate::User::of(retime);
        self.prev = None;
        self.prev2 = None;
        self.rgb.clear();
        self.scaled.clear();
        self.lumas.clear();
    }

    fn follow_offscreen(&mut self) {
        if self.drawn.as_ref().is_some_and(|s| !s.on_offscreen()) {
            self.drawn = None;
            self.rgb.clear();
        }
    }

    fn luma_of(&mut self, f: &frame::Video, size: (u32, u32), reading: Reading) -> Result<Vec<u8>> {
        let pts = f.pts();
        if let Some(l) = self.lumas.get(&pts) {
            return Ok(l.clone());
        }
        self.follow_offscreen();
        let held = self
            .rgb
            .peek(&pts)
            .and_then(|d| d.colors.as_ref())
            .filter(|(l, _)| l.plain(size) && l.form.1.is_sdr())
            .map(|(_, rgb)| frame_ref(rgb))
            .transpose()?;
        let held = match held {
            Some(rgb) => Some(rgb),
            None if crate::hw::on_gpu(f) || crate::color::Source::of(f).hdr.is_some() => {
                Some(shown_rgb(
                    &mut self.drawn,
                    (f, (None, None)),
                    self.reader.rotation(),
                    &Look::rounded(size, 0, PLAIN),
                    reading,
                    self.reader.path(),
                )?)
            }
            None => None,
        };
        let l = match (held, &self.drawn) {
            (Some(rgb), Some(single)) => single.small_luma(&rgb)?,
            _ => crate::analysis::small_luma(&mut None, f)?,
        };
        self.lumas.insert(pts, l.clone());
        Ok(l)
    }

    fn cut(&mut self, size: (u32, u32), reading: Reading) -> Result<bool> {
        let (Some((z, _)), Some((a, _)), Some((b, _))) = (&self.prev2, &self.prev, &self.current)
        else {
            return Ok(false);
        };
        let (z, a, b) = (frame_ref(z)?, frame_ref(a)?, frame_ref(b)?);
        let (lz, la, lb) = (
            self.luma_of(&z, size, reading)?,
            self.luma_of(&a, size, reading)?,
            self.luma_of(&b, size, reading)?,
        );
        let before = crate::analysis::mafd(&lz, &la);
        let score = crate::analysis::scene_score(crate::analysis::mafd(&la, &lb), before);
        Ok(f64::from(score) >= vidcut_core::analysis::SCENE_SCORE)
    }

    fn neighbors(&mut self, prev: bool) -> Result<[Option<frame::Video>; 3]> {
        let copy = |f: &Option<(frame::Video, f64)>| f.as_ref().map(|(f, _)| frame_ref(f));
        let (before, f, after) = match prev {
            true => (copy(&self.prev2), copy(&self.prev), copy(&self.current)),
            false => (
                copy(&self.prev),
                copy(&self.current),
                self.peek().transpose(),
            ),
        };
        Ok([before.transpose()?, f.transpose()?, after.transpose()?])
    }

    fn rgb_of(&mut self, prev: bool, look: &Look, reading: Reading) -> Result<frame::Video> {
        let rotation = self.reader.rotation();
        let [before, f, after] = self.neighbors(prev)?;
        let f = f.expect("a frame");
        let around = (before.as_ref(), after.as_ref());
        self.rgb_from((&f, around), rotation, look, reading)
    }

    fn rgb_from(
        &mut self,
        (f, around): (&frame::Video, Around<'_>),
        rotation: u16,
        look: &Look,
        reading: Reading,
    ) -> Result<frame::Video> {
        self.follow_offscreen();
        let path = self.reader.path();
        drawn_once(&mut self.rgb, (f.pts(), look), || {
            shown_rgb(&mut self.drawn, (f, around), rotation, look, reading, path)
        })
    }

    fn matted_from(
        &mut self,
        (f, prev): (&frame::Video, bool),
        (look, alpha): (&Look, &Look),
        reading: Reading,
    ) -> Result<frame::Video> {
        self.follow_offscreen();
        let at = (f.pts(), look);
        if let Some(made) = kept_drawing(&mut self.rgb, at)? {
            return Ok(made);
        }
        let matte = self.rgb_of(prev, alpha, reading)?;
        let path = self.reader.path();
        let single = match &mut self.drawn {
            Some(single) => single,
            None => self.drawn.insert(Single::new(reading)?),
        };
        let made = single.held((f, (None, None)), 0, (look, path, Some(&matte)))?;
        keep_drawing(&mut self.rgb, at, &made)?;
        Ok(made)
    }

    fn peek(&mut self) -> Result<Option<frame::Video>> {
        if self.queued.is_empty()
            && let Some(f) = self.reader.next_frame()?
        {
            self.queued.push_back(f);
        }
        self.queued.front().map(frame_ref).transpose()
    }

    fn made_once(
        &mut self,
        maker: &mut Maker,
        (layer, reading): (usize, Reading),
        f: &frame::Video,
    ) -> Result<frame::Video> {
        if let Some(made) = self.made.get(&f.pts()) {
            return frame_ref(made);
        }
        let made = maker.make_layer(layer, &mut self.fitting, f, self.reader.path(), reading)?;
        self.made.insert(f.pts(), frame_ref(&made)?);
        Ok(made)
    }

    fn weave(
        &mut self,
        maker: &mut Maker,
        at: (usize, Reading),
        (before, f, after): (Option<&frame::Video>, &frame::Video, Option<&frame::Video>),
    ) -> Result<Option<Weave>> {
        let Some(top_first) = crate::decode::FrameProps::of(f).top_field_first else {
            return Ok(None);
        };
        let before = before.map(|b| self.made_once(maker, at, b)).transpose()?;
        let after = after.map(|a| self.made_once(maker, at, a)).transpose()?;
        Ok(Some((top_first, before, after)))
    }

    fn look_id(&mut self, look: &Look) -> u64 {
        if self.looks.0.as_ref() != Some(look) {
            self.looks = (Some(look.clone()), self.looks.1 + 1);
        }
        self.looks.1
    }

    fn note_upscaled(&mut self, upscale: Upscale) {
        if self.told {
            return;
        }
        crate::progress::note(super::Note::Upscaled(super::UpscaleNote {
            path: self.reader.path().to_path_buf(),
            how: crate::upscale::named(upscale),
        }));
        self.told = true;
    }

    fn resume(&mut self, clock: Clock, source_frame: i64, target: f64) -> Result<()> {
        self.back();
        self.reposition(clock, source_frame, target)?;
        if self.advance(target)? {
            self.normalized = None;
        }
        Ok(())
    }
}

pub(crate) struct Layer {
    pub(crate) frame: Option<frame::Video>,
    pub(crate) weight: Option<u32>,
    pub(crate) rotation: u16,
    pub(crate) sampling: Sampling,
    pub(crate) decoder: Option<crate::hw::Kind>,
    pub(crate) decoding: Option<std::sync::Arc<crate::decode::Decoding>>,
    pub(crate) went: Option<crate::route::Went>,
    pub(crate) share: f64,
    pub(crate) woven: Option<Weave>,
    pub(crate) second: bool,
    pub(crate) origin: Option<Origin>,
    pub(crate) alpha_mode: AlphaMode,
    pub(crate) alpha_use: AlphaUse,
    pub(crate) matte: Option<frame::Video>,
    pub(crate) lut: Option<crate::screen::Lut>,
    pub(crate) mattes: Vec<MatteFrame>,
}

pub(crate) struct MatteFrame {
    pub(crate) media: String,
    pub(crate) timing: vidcut_core::model::MatteTiming,
    pub(crate) alpha: bool,
    pub(crate) frame: frame::Video,
}

const PLACED_MOST: f64 = 16384.0;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Frame(i64),
    Still(Option<i64>),
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct PictureId {
    input: Input,
    space: ColorSpace,
    reading: Reading,
    rotation: u16,
    upscaler: Upscaler,
    made: (u32, u32),
    key: Key,
    form: Form,
    lut: Option<crate::screen::Lut>,
    premultiplied: bool,
}

type Waiting = std::sync::Arc<std::sync::Mutex<Vec<(Key, frame::Video)>>>;

const RUN_JUMP: i64 = 48;

struct Session {
    run: Box<dyn crate::upscale::Run>,
    id: PictureId,
    size: (u32, u32),
    first: i64,
    last: Option<i64>,
    next: i64,
    out_next: i64,
    own: bool,
    missed: Vec<frame::Video>,
    lost: bool,
    ended: bool,
    waiting: Waiting,
    given: Option<(Key, frame::Video)>,
    fed: Option<frame::Video>,
    held: Option<frame::Video>,
}

impl Session {
    fn same(&self, id: &PictureId) -> bool {
        let same = PictureId {
            key: id.key,
            ..self.id.clone()
        };
        same == *id
    }

    fn covers(&self, id: &PictureId, size: (u32, u32)) -> bool {
        if !self.same(id) || self.size != size || self.lost {
            return false;
        }
        match (id.key, self.id.key) {
            (Key::Still(a), Key::Still(b)) => a == b,
            (Key::Frame(i), Key::Frame(_)) => {
                i >= self.first && i <= self.next + RUN_JUMP && self.last.is_none_or(|l| i <= l)
            }
            _ => false,
        }
    }

    fn serves(&self, id: &PictureId, size: (u32, u32)) -> bool {
        let ahead = match id.key {
            Key::Frame(i) => i >= self.out_next,
            Key::Still(_) => true,
        };
        ahead && !self.ended && self.covers(id, size)
    }

    fn keep(&mut self, outs: Vec<crate::upscale::Out>) {
        if let Some(o) = outs.iter().map(|o| o.index).max() {
            self.out_next = self.out_next.max(o + 1);
        }
        hold(&self.waiting, &self.id, outs);
    }

    fn take(&mut self, id: &PictureId) -> Result<Option<frame::Video>> {
        if !self.same(id) {
            return Ok(None);
        }
        if let Some((key, p)) = &self.given
            && *key == id.key
        {
            return frame_ref(p).map(Some);
        }
        let found = {
            let mut waiting = self
                .waiting
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Key::Frame(k) = id.key {
                waiting.retain(|(key, _)| !matches!(key, Key::Frame(i) if *i < k));
            }
            let at = waiting.iter().position(|(key, _)| *key == id.key);
            at.map(|i| waiting.remove(i).1)
        };
        let Some(p) = found else {
            return Ok(None);
        };
        if let Key::Frame(k) = id.key {
            self.out_next = self.out_next.max(k + 1);
        }
        let out = frame_ref(&p)?;
        self.given = Some((id.key, p));
        Ok(Some(out))
    }
}

fn hold(
    waiting: &std::sync::Mutex<Vec<(Key, frame::Video)>>,
    base: &PictureId,
    outs: Vec<crate::upscale::Out>,
) {
    let mut waiting = waiting
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for o in outs {
        let key = match base.key {
            Key::Still(pts) => Key::Still(pts),
            Key::Frame(_) => Key::Frame(o.index),
        };
        waiting.retain(|(k, _)| *k != key);
        match made_picture(o.picture, base.made, o.pts, base.form) {
            Ok(picture) => waiting.push((key, picture)),
            Err(e) => crate::debug!("ai", "{}: {e}", crate::upscale::name(base.upscaler)),
        }
    }
}

fn made_picture(
    picture: crate::upscale::Picture,
    made: (u32, u32),
    pts: Option<i64>,
    form: Form,
) -> Result<frame::Video> {
    let crate::upscale::Picture::Held(held) = picture;
    crate::screen::held::picture(held, made, pts, form)
}

fn in_memory(frame: &frame::Video) -> Result<frame::Video> {
    if crate::hw::on_gpu(frame) {
        crate::hw::to_read(frame)
    } else {
        frame_ref(frame)
    }
}

type Around<'a> = (Option<&'a frame::Video>, Option<&'a frame::Video>);

#[cfg(feature = "dev-tools")]
pub(crate) fn rgb_picture(
    drawn: &mut Option<Single>,
    frame: &frame::Video,
    path: &Path,
    size: (u32, u32),
    (kernel, form): (u32, Form),
) -> Result<frame::Video> {
    let look = Look::rounded(size, kernel, form);
    shown_rgb(
        drawn,
        (frame, (None, None)),
        0,
        &look,
        Reading::Frames,
        path,
    )
}

fn shown_rgb(
    drawn: &mut Option<Single>,
    frames: (&frame::Video, Around<'_>),
    rotation: u16,
    look: &Look,
    reading: Reading,
    path: &Path,
) -> Result<frame::Video> {
    let single = match drawn {
        Some(single) => single,
        None => drawn.insert(Single::new(reading)?),
    };
    single.held(frames, rotation, (look, path, None))
}

fn drawn_once(
    kept: &mut Drawn,
    at: (Option<i64>, &Look),
    draw: impl FnOnce() -> Result<frame::Video>,
) -> Result<frame::Video> {
    if let Some(made) = kept_drawing(kept, at)? {
        return Ok(made);
    }
    let made = draw()?;
    keep_drawing(kept, at, &made)?;
    Ok(made)
}

fn kept_drawing(
    kept: &mut Drawn,
    (pts, look): (Option<i64>, &Look),
) -> Result<Option<frame::Video>> {
    let matte = matches!(look.alpha, Some(Through { matte: true, .. }));
    kept.get_mut(&pts)
        .and_then(|d| d.of(matte).as_ref())
        .filter(|(l, _)| l == look)
        .map(|(_, made)| frame_ref(made))
        .transpose()
}

fn keep_drawing(
    kept: &mut Drawn,
    (pts, look): (Option<i64>, &Look),
    made: &frame::Video,
) -> Result<()> {
    let matte = matches!(look.alpha, Some(Through { matte: true, .. }));
    let drawn = Some((look.clone(), frame_ref(made)?));
    match kept.get_mut(&pts) {
        Some(drawings) => *drawings.of(matte) = drawn,
        None => {
            let mut drawings = Drawings::default();
            *drawings.of(matte) = drawn;
            kept.insert(pts, drawings);
        }
    }
    Ok(())
}

impl Source {
    fn frame_index(&self, pts: Option<i64>) -> Option<i64> {
        if self.pictures == Pictures::Still {
            return None;
        }
        let rate = self.reader.frame_rate()?;
        let first = self.reader.first_pts()?;
        let fps = f64::from(rate.numerator()) / f64::from(rate.denominator());
        Some((((pts? - first) as f64 * self.tick) * fps).round() as i64)
    }

    fn index_of(&self, f: &Option<(frame::Video, f64)>) -> Option<i64> {
        self.frame_index(f.as_ref().and_then(|(f, _)| f.pts()))
    }

    fn shown_as_is(&self) -> Made {
        match self.pictures {
            Pictures::Still => Made::Still,
            _ => Made::Source(self.index_of(&self.current)),
        }
    }

    fn cached(&self) -> Option<Arc<Cached>> {
        match self.how {
            Made::Source(Some(f)) => self.kept.as_ref()?.get(usize::try_from(f).ok()?).cloned(),
            _ => None,
        }
    }

    fn seek_ahead(&mut self, first: i64, reading: Reading) -> Result<()> {
        let rate = self.reader.frame_rate().ok_or_else(|| {
            Error::Invalid(format!(
                "{}: no frame rate",
                self.reader.input().path().display()
            ))
        })?;
        let fps = f64::from(rate.numerator()) / f64::from(rate.denominator());
        let start =
            self.reader.first_pts().unwrap_or(0) as f64 * self.tick + (first as f64 - 0.5) / fps;
        let input = self.reader.input().clone();
        let space = self.reader.color_space();
        let wide = self.reader.wide_gamut();
        if self.ahead.is_none() {
            let mut r = VideoReader::open_as(&input, self.gpu.as_ref(), reading)?;
            r.set_color_space(space);
            r.set_wide_gamut(wide);
            r.keep_fields();
            self.ahead = Some(r);
        }
        let tick = self.tick;
        self.ahead
            .as_mut()
            .expect("opened")
            .seek((start.max(0.0) / tick).floor() as i64)
    }

    fn ai_picture(
        &mut self,
        prev: bool,
        target: (u32, u32),
        reading: Reading,
        (upscaler, timeline): (Upscaler, TimelineSpace),
    ) -> Result<Option<frame::Video>> {
        let rotation = self.reader.rotation();
        let (frame, _) = match prev {
            true => self.prev.as_ref(),
            false => self.current.as_ref(),
        }
        .expect("have a frame");
        let Some((size, made)) = enlarged(shape_of(frame, rotation), target, upscaler) else {
            return Ok(None);
        };
        let path = self.reader.path();
        let file = path.file_name().unwrap_or(path.as_os_str()).display();
        if let Some(e) = crate::upscale::refusal(upscaler, size, &file.to_string()) {
            return Err(e);
        }
        let form = upscale_form(upscaler, timeline);
        let pts = frame.pts();
        let lut = self.lut.clone().filter(|_| form.1 == timeline);
        let id = PictureId {
            input: self.reader.input().clone(),
            space: self.reader.color_space(),
            reading,
            rotation,
            upscaler,
            made,
            key: match self.frame_index(pts) {
                Some(i) => Key::Frame(i),
                None => Key::Still(pts),
            },
            form,
            premultiplied: self.premultiplied && lut.is_some(),
            lut,
        };
        if let Some(p) = self.scaled.get(&id) {
            return frame_ref(p).map(Some);
        }
        let p = self.ai_made(&id, size, reading)?;
        if !self.retime.is_nearest() {
            self.scaled.insert(id, frame_ref(&p)?);
        }
        Ok(Some(p))
    }

    fn ai_made(
        &mut self,
        id: &PictureId,
        size: (u32, u32),
        reading: Reading,
    ) -> Result<frame::Video> {
        if let Some(p) = self.taken(id)? {
            return Ok(p);
        }
        if self.run.as_ref().is_some_and(|r| !r.covers(id, size)) {
            self.run = None;
        }
        if self.run.is_some() {
            crate::upscale::settle(id.upscaler);
            if let Some(p) = self.taken(id)? {
                return Ok(p);
            }
        }
        let made = self.ai_run(id, size, reading);
        if made.is_err() {
            self.run = None;
        }
        made
    }

    fn taken(&mut self, id: &PictureId) -> Result<Option<frame::Video>> {
        match self.run.as_mut() {
            Some(run) => run.take(id),
            None => Ok(None),
        }
    }

    fn ai_run(
        &mut self,
        id: &PictureId,
        size: (u32, u32),
        reading: Reading,
    ) -> Result<frame::Video> {
        let want = match id.key {
            Key::Frame(i) => i,
            Key::Still(_) => 0,
        };
        let clock = Instant::now();
        let work = crate::upscale::making(id.upscaler, size, id.made, (want, want));
        if !self.run.as_ref().is_some_and(|r| r.serves(id, size)) {
            self.run = None;
            self.open_run(id, size, want, reading)?;
        } else if let Some(run) = self.run.as_mut() {
            run.run.want(want);
        }
        loop {
            crate::cancel::stop()?;
            if let Some(p) = self.taken(id)? {
                let last = self
                    .run
                    .as_ref()
                    .map_or(want, |r| (r.out_next - 1).max(want));
                work.finished((want, last));
                crate::debug!(
                    "ai",
                    "{}: source frame {want} in {:.0} ms",
                    crate::upscale::name(id.upscaler),
                    clock.elapsed().as_secs_f64() * 1e3
                );
                return Ok(p);
            }
            if self.run.as_ref().is_some_and(|r| r.ended || r.next > want) {
                crate::upscale::settle(id.upscaler);
                if let Some(p) = self.taken(id)? {
                    let last = self
                        .run
                        .as_ref()
                        .map_or(want, |r| (r.out_next - 1).max(want));
                    work.finished((want, last));
                    crate::debug!(
                        "ai",
                        "{}: source frame {want} in {:.0} ms",
                        crate::upscale::name(id.upscaler),
                        clock.elapsed().as_secs_f64() * 1e3
                    );
                    return Ok(p);
                }
            }
            let run = self.run.as_mut().expect("opened");
            if run.ended {
                return Err(Error::Invalid(format!(
                    "{}: {} has no source frame {want}",
                    self.reader.path().display(),
                    crate::upscale::name(id.upscaler)
                )));
            }
            if !run.missed.is_empty() {
                let missed = std::mem::take(&mut run.missed);
                for f in &missed {
                    self.feed(f, reading)?;
                }
                continue;
            }
            let next = if run.own {
                match self.reader.next_frame()? {
                    Some(f) => {
                        let kept = self.kept(&f)?;
                        self.queued.push_back(frame_ref(&kept)?);
                        Some(kept)
                    }
                    None => None,
                }
            } else {
                let ahead = self.ahead.as_mut().expect("opened");
                let next = ahead.next_frame()?;
                if let Some(skipped) = ahead.take_skipped()
                    && let Some(run) = self.run.as_mut().filter(|r| r.held.is_none())
                {
                    run.fed = Some(skipped);
                }
                next
            };
            match next {
                Some(f) => self.feed(&f, reading)?,
                None => self.end_run()?,
            }
        }
    }

    fn open_run(
        &mut self,
        id: &PictureId,
        size: (u32, u32),
        want: i64,
        reading: Reading,
    ) -> Result<()> {
        let first = crate::upscale::first_frame(id.upscaler, want);
        let base = id.clone();
        let waiting = Waiting::default();
        let later = std::sync::Arc::downgrade(&waiting);
        let sink: crate::upscale::Sink = Box::new(move |outs| match outs {
            Ok(outs) => {
                if let Some(waiting) = later.upgrade() {
                    hold(&waiting, &base, outs);
                }
            }
            Err(e) => crate::debug!("ai", "{}: {e}", crate::upscale::name(base.upscaler)),
        });
        let run = crate::upscale::open(id.upscaler, size, id.made, id.form.1, want, sink)?;
        let current = self.current.as_ref().map(|(f, _)| f.pts());
        let at = current.and_then(|pts| self.frame_index(pts));
        let still = matches!(id.key, Key::Still(_));
        let own = !still && at == Some(first) && self.reader.reading() == reading;
        self.run = Some(Session {
            run,
            id: id.clone(),
            size,
            first,
            last: crate::upscale::last_frame(id.upscaler, first),
            next: first,
            out_next: first,
            own,
            missed: Vec::new(),
            lost: false,
            ended: false,
            waiting,
            given: None,
            fed: None,
            held: None,
        });
        if still {
            let (frame, _) = self.current.as_ref().expect("have a frame");
            let f = frame_ref(frame)?;
            self.feed(&f, reading)?;
            return self.end_run();
        }
        if own {
            let before = self.before.as_ref().map(frame_ref).transpose()?;
            self.run.as_mut().expect("made above").fed = before;
            let mut known = vec![frame_ref(&self.current.as_ref().expect("have a frame").0)?];
            for f in &self.queued {
                known.push(frame_ref(f)?);
            }
            for f in &known {
                self.feed(f, reading)?;
            }
            Ok(())
        } else {
            self.seek_ahead(first, reading)
        }
    }

    fn feed(&mut self, f: &frame::Video, reading: Reading) -> Result<()> {
        let at = self.frame_index(f.pts());
        let run = self.run.as_mut().expect("opened");
        let woven = !matches!(run.id.key, Key::Still(_))
            && crate::decode::FrameProps::of(f).top_field_first.is_some();
        let held_at = run.held.as_ref().and_then(|h| h.pts());
        if !woven {
            if let Some(h) = run.held.take() {
                let before = run.fed.take();
                self.push(&h, (before.as_ref(), Some(f)), reading)?;
            }
            let run = self.run.as_mut().expect("opened");
            run.fed = None;
            return self.push(f, (None, None), reading);
        }
        if run.ended
            || at.is_none_or(|i| i < run.next)
            || held_at.is_some_and(|h| f.pts().is_none_or(|p| p <= h))
        {
            return Ok(());
        }
        let Some(h) = run.held.replace(frame_ref(f)?) else {
            return Ok(());
        };
        let before = run.fed.take();
        self.push(&h, (before.as_ref(), Some(f)), reading)?;
        if let Some(run) = self.run.as_mut() {
            run.fed = Some(h);
        }
        Ok(())
    }

    fn push(&mut self, f: &frame::Video, around: Around<'_>, reading: Reading) -> Result<()> {
        let rotation = self.reader.rotation();
        let still = self
            .run
            .as_ref()
            .is_some_and(|r| matches!(r.id.key, Key::Still(_)));
        let at = if still {
            Some(0)
        } else {
            self.frame_index(f.pts())
        };
        self.follow_offscreen();
        let run = self.run.as_mut().expect("opened");
        let Some(i) = at.filter(|i| *i >= run.next) else {
            return Ok(());
        };
        if run.ended {
            return Ok(());
        }
        if run.last.is_some_and(|l| i > l) {
            return self.end_run();
        }
        let clock = Instant::now();
        let read_as = match run.id.premultiplied {
            true => AlphaMode::Premultiplied,
            false => AlphaMode::None,
        };
        let look = Look::rounded(run.size, 0, run.id.form)
            .with_alpha(read_as, false)
            .with_lut(run.id.lut.clone());
        let path = self.reader.path();
        let rgb = shown_rgb(&mut self.drawn, (f, around), rotation, &look, reading, path)?;
        let converted = clock.elapsed();
        let outs = run.run.push(i, f.pts(), &rgb)?;
        let pushed = clock.elapsed();
        run.next = i + 1;
        run.keep(outs);
        crate::debug!(
            "ai",
            "{}: frame {i}: to RGB in {:.1} ms, upscaler in {:.1} ms, kept in {:.1} ms",
            crate::upscale::name(run.id.upscaler),
            converted.as_secs_f64() * 1e3,
            (pushed - converted).as_secs_f64() * 1e3,
            (clock.elapsed() - pushed).as_secs_f64() * 1e3
        );
        if run.last == Some(i) {
            return self.end_run();
        }
        Ok(())
    }

    fn kept(&mut self, f: &frame::Video) -> Result<frame::Video> {
        if !crate::hw::on_gpu(f) {
            return frame_ref(f);
        }
        if !self.unkept {
            match crate::hw::Keeper::keep(&mut self.keeper, f) {
                Ok(kept) => return Ok(kept),
                Err(e) => {
                    eprintln!("vidcut: GPU pictures come down for the upscaler: {e}");
                    self.unkept = true;
                    self.keeper = None;
                }
            }
        }
        in_memory(f)
    }

    fn end_run(&mut self) -> Result<()> {
        let run = self.run.as_mut().expect("opened");
        if run.ended {
            return Ok(());
        }
        if let Some(h) = run.held.take() {
            let (before, reading) = (run.fed.take(), run.id.reading);
            self.push(&h, (before.as_ref(), None), reading)?;
        }
        let run = self.run.as_mut().expect("opened");
        if run.ended {
            return Ok(());
        }
        run.ended = true;
        let outs = run.run.finish()?;
        run.keep(outs);
        Ok(())
    }

    fn miss(&mut self, f: &frame::Video) -> Result<()> {
        let at = self.frame_index(f.pts());
        let Some(run) = self.run.as_mut().filter(|r| r.own && !r.lost && !r.ended) else {
            return Ok(());
        };
        if at.is_none_or(|i| i < run.next) {
            return Ok(());
        }
        if run.missed.len() as i64 >= RUN_JUMP {
            run.missed.clear();
            run.lost = true;
            return Ok(());
        }
        let kept = self.kept(f)?;
        self.run.as_mut().expect("opened").missed.push(kept);
        Ok(())
    }
}

fn between_size(f: &frame::Video, rotation: u16, aim: (u32, u32)) -> (u32, u32) {
    let shown = super::normalize::shown_size(f, rotation, aim);
    let sar = f.aspect_ratio();
    let across = if sar.numerator() > 0 && sar.denominator() > 0 {
        f64::from(sar.numerator()) / f64::from(sar.denominator())
    } else {
        1.0
    };
    let (dw, dh) = (f64::from(f.width()) * across, f64::from(f.height()));
    let (dw, dh) = if rotation % 180 == 90 {
        (dh, dw)
    } else {
        (dw, dh)
    };
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    if f64::from(shown.0) > dw + 0.5 || f64::from(shown.1) > dh + 0.5 {
        (even(dw), even(dh))
    } else {
        (even(f64::from(shown.0)), even(f64::from(shown.1)))
    }
}

fn fitted_size(fit: Fit, aim: (u32, u32)) -> (u32, u32) {
    let [_, _, w, h] = fit.placement(aim);
    let even = |v: f64| ((v.ceil() as u32).div_ceil(2) * 2).max(2);
    (even(w), even(h))
}

fn placed_look(
    placed: &[Placed],
    fit: Fit,
    frame: (u32, u32),
    (kernel, form): (u32, Form),
) -> Option<Look> {
    let whole = (f64::from(frame.0), f64::from(frame.1));
    let placing = Placing::new(placed, whole, fit.placement(frame), fit.pixels());
    let [x0, y0, x1, y1] = match placing.effects.is_empty() {
        true => placing.bounds(whole)?,
        false => [0, 0, frame.0, frame.1],
    };
    let (x0, y0) = (x0 / 2 * 2, y0 / 2 * 2);
    let (x1, y1) = (
        (x1.div_ceil(2) * 2).min(frame.0),
        (y1.div_ceil(2) * 2).min(frame.1),
    );
    (x1 > x0 && y1 > y0).then(|| Look {
        size: (x1 - x0, y1 - y0),
        kernel,
        placed: placed.to_vec(),
        frame,
        origin: (x0, y0),
        form,
        rounded: false,
        alpha: None,
        lut: None,
        matted: false,
        fonts: FontSet::default(),
    })
}

fn reach(upscale: Upscale) -> f64 {
    if upscale.on { 4.0 } else { 1.0 }
}

pub fn ai_size(
    shape: Shape,
    out: (u32, u32),
    placed: &[Placed],
    upscale: Upscale,
) -> Option<(u32, u32)> {
    ai_sizes(shape, out, placed, upscale).map(|(_, made)| made)
}

pub(crate) fn ai_sizes(
    shape: Shape,
    out: (u32, u32),
    placed: &[Placed],
    upscale: Upscale,
) -> Option<((u32, u32), (u32, u32))> {
    if !upscale.ai() {
        return None;
    }
    let (w, h) = shape.size;
    let aim = match placed.is_empty() {
        true => out,
        false => layer_size(out, (w, h, shape.sar), shape.rotation, placed, upscale),
    };
    enlarged(shape, aim, upscale.upscaler)
}

pub(crate) fn display_of(shape: Shape) -> (u32, u32) {
    let Shape {
        size,
        sar,
        rotation,
    } = shape;
    let across = if sar.0 > 0 && sar.1 > 0 {
        f64::from(sar.0) / f64::from(sar.1)
    } else {
        1.0
    };
    let (dw, dh) = (f64::from(size.0) * across, f64::from(size.1));
    let (dw, dh) = match rotation % 180 == 90 {
        true => (dh, dw),
        false => (dw, dh),
    };
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    (even(dw), even(dh))
}

fn shape_of(frame: &frame::Video, rotation: u16) -> Shape {
    let sar = frame.aspect_ratio();
    Shape {
        size: (frame.width(), frame.height()),
        sar: (sar.numerator(), sar.denominator()),
        rotation,
    }
}

fn enlarged(
    shape: Shape,
    target: (u32, u32),
    upscaler: Upscaler,
) -> Option<((u32, u32), (u32, u32))> {
    let Shape {
        size,
        sar,
        rotation,
    } = shape;
    let shown = super::normalize::shown_in(size, sar, rotation, target);
    if !super::normalize::enlarges(size, sar, 0, shown) {
        return None;
    }
    let up = match rotation % 180 == 90 {
        true => (shown.1, shown.0),
        false => shown,
    };
    let display = display_of(shape);
    Some((display, crate::upscale::made_size(upscaler, display, up)))
}

fn layer_size(
    out: (u32, u32),
    (width, height, sar): (u32, u32, (i32, i32)),
    rotation: u16,
    placed: &[Placed],
    upscale: Upscale,
) -> (u32, u32) {
    let fit = |to| vidcut_core::place::upright_fit((width, height), sar, rotation, to);
    let (fw, fh) = fit(out);
    let across = if sar.0 > 0 && sar.1 > 0 {
        f64::from(sar.0) / f64::from(sar.1)
    } else {
        1.0
    };
    let (w, h) = (f64::from(width) * across, f64::from(height));
    let (dw, dh) = if rotation % 180 == 90 { (h, w) } else { (w, h) };
    let native = (dw / f64::from(fw.max(1))).max(dh / f64::from(fh.max(1)));
    let (ow, oh) = (f64::from(out.0), f64::from(out.1));
    let most = PLACED_MOST / ow.max(oh);
    let least = 2.0 / ow.min(oh);
    let scale = vidcut_core::place::detail(placed)
        .min((native * reach(upscale)).max(1.0))
        .clamp(least, most.max(least));
    let even = |v: f64| ((v * scale / 2.0).round() as u32 * 2).max(2);
    let mut size = (even(ow), even(oh));
    for _ in 0..3 {
        let (fw, fh) = fit(size);
        let (x, y) = ((size.0 - fw.min(size.0)) / 2, (size.1 - fh.min(size.1)) / 2);
        if x % 4 == 0 && y % 4 == 0 {
            break;
        }
        size.0 += if x % 4 == 0 { 0 } else { 2 };
        size.1 += if y % 4 == 0 { 0 } else { 2 };
    }
    size
}

const LAYERS: usize = 16;

fn slot(piece: usize, layer: usize) -> usize {
    piece * LAYERS + layer.min(LAYERS - 1)
}

fn heaviest(layers: &[Layer]) -> usize {
    let mut left = u64::from(WHOLE);
    let mut best = (0, 0);
    for (i, l) in layers.iter().enumerate().rev() {
        let w = (f64::from(l.weight.unwrap_or(WHOLE)) * l.share) as u64;
        let shown = left * w;
        if shown > best.1 {
            best = (i, shown);
        }
        left = left * (u64::from(WHOLE) - w) / u64::from(WHOLE);
    }
    best.0
}

#[derive(Clone, Copy, Hash)]
enum Side {
    File(usize),
    Made(Pattern),
    Flat(u64, i64),
}

const FLATS_KEPT: usize = 2;

const MATTES_KEPT: usize = 4;

struct FlatSide {
    pieces: std::sync::Arc<[VideoPiece]>,
    reader: VideoFrames,
    next: i64,
    last: Option<(i64, frame::Video)>,
}

impl FlatSide {
    fn on_offscreen(&self) -> bool {
        self.reader.drawer.as_ref().is_none_or(|d| {
            crate::screen::offscreen().is_ok_and(|o| std::sync::Arc::ptr_eq(&d.on, &o))
        })
    }

    fn new(pieces: &std::sync::Arc<[VideoPiece]>, reader: VideoFrames) -> Self {
        Self {
            pieces: pieces.clone(),
            reader,
            next: 0,
            last: None,
        }
    }

    fn frame(&mut self, at: i64, colors: TimelineSpace) -> Result<frame::Video> {
        if let Some((_, f)) = self.last.as_ref().filter(|(k, _)| *k == at) {
            return frame_ref(f);
        }
        if at < self.next {
            self.reader.read_pieces(&self.pieces);
            self.reader.forget_position();
            self.reader.drawn = 0;
            self.next = 0;
        }
        while self.next < at {
            self.reader.skip_frame()?;
            self.next += 1;
        }
        let mut made = self
            .reader
            .next_frame()?
            .ok_or_else(|| Error::Invalid(format!("no picture to show on frame {at}")))?;
        self.next += 1;
        crate::screen::held::tag(&mut made, colors);
        let out = frame_ref(&made)?;
        self.last = Some((at, made));
        Ok(out)
    }
}

struct ColorSides {
    drawn: Option<Single>,
    rgb: Drawn,
    fitting: Fitting,
}

impl ColorSides {
    fn new() -> Self {
        Self {
            drawn: None,
            rgb: Lru::new(),
            fitting: Fitting::none(),
        }
    }

    fn on_this_gpu(&mut self) {
        if self.drawn.as_ref().is_some_and(|s| !s.on_offscreen()) {
            self.drawn = None;
            self.rgb.clear();
        }
    }

    fn flat(&mut self, f: &frame::Video, look: &Look) -> Result<frame::Video> {
        self.on_this_gpu();
        let path = Path::new("");
        shown_rgb(
            &mut self.drawn,
            (f, (None, None)),
            0,
            look,
            Reading::Frames,
            path,
        )
    }

    fn picture(
        &mut self,
        pattern: Pattern,
        colors: TimelineSpace,
        look: &Look,
    ) -> Result<frame::Video> {
        self.on_this_gpu();
        let mut hash = std::hash::DefaultHasher::new();
        (pattern, colors).hash(&mut hash);
        let key = Some(hash.finish() as i64);
        let drawn = &mut self.drawn;
        let filled = || filled_generator(pattern, look.size, colors);
        let path = Path::new("");
        drawn_once(&mut self.rgb, (key, look), || {
            let f = filled();
            shown_rgb(drawn, (&f, (None, None)), 0, look, Reading::Frames, path)
        })
    }
}

pub struct VideoFrames {
    pieces: Vec<VideoPiece>,
    fps: Rational,
    piece: usize,
    k: i64,
    open: Vec<Source>,
    reading: Vec<Option<usize>>,
    ahead: Ahead<Source, (Input, u64, i64)>,
    black: Option<frame::Video>,
    clear: Option<frame::Video>,
    colored: Option<([u8; 3], frame::Video)>,
    generated: Lru<(Pattern, (u32, u32)), frame::Video, GENERATED_KEPT>,
    color_sides: ColorSides,
    flats: Lru<(u64, (u32, u32)), FlatSide, FLATS_KEPT>,
    mattes: Lru<(u64, (u32, u32)), FlatSide, MATTES_KEPT>,
    decoder: Option<crate::hw::GpuDecoder>,
    maker: Maker,
    gpu_made: i64,
    rotation: u16,
    last_decoder: Option<crate::hw::Kind>,
    last_decoding: Option<std::sync::Arc<crate::decode::Decoding>>,
    last_went: Option<crate::route::Went>,
    gpu_decoded: i64,
    dynamic: crate::hdr::Dynamic,
    light:
        std::collections::HashMap<std::path::PathBuf, std::sync::Arc<crate::light::LightAnalysis>>,
    sources: Vec<super::SourceNote>,
    out: (format::Pixel, TimelineSpace),
    timeline: TimelineSpace,
    titled: Lru<crate::player::titles::Placing, (frame::Video, [i32; 2]), TITLES_KEPT>,
    subtitles: crate::player::Subtitles,
    timeline_height: u32,
    drawer: Option<Drawer>,
    drawn: i64,
    encoder: Option<Handoff>,
    defer_memory: bool,
    spent: (Duration, Duration),
    smoother: Option<(Retime, crate::interpolate::User)>,
    colors: bool,
    alpha: bool,
    clear_gaps: bool,
    written_alpha: Option<AlphaOut>,
    written: Option<(u32, u32)>,
    output_lut: Option<crate::screen::Lut>,
    timeline_grade: Option<Grade>,
    graded_from: i64,
    grade_pace: Pace,
    fields: bool,
    frame_size: Option<(u32, u32)>,
    resize_filter: vidcut_core::model::ResizeFilter,
    fonts: FontSet,
    whole: Option<(u32, u32)>,
    input_luts: vidcut_core::lru::Lru<String, crate::screen::Lut, INPUT_LUTS_KEPT>,
    kept: crate::hdr::Dynamic,
    more: Vec<MoreOut>,
    more_kept: Vec<crate::hdr::Dynamic>,
    max_texture: Option<u32>,
}

const INPUT_LUTS_KEPT: usize = 4;

pub(crate) struct Ready {
    picture: std::sync::Arc<crate::player::Picture>,
    dolby_vision: Option<frame::Video>,
    light: Option<crate::hdr::Hdr10Plus>,
    j: i64,
    placed: Vec<Vec<Placed>>,
    kernels: Vec<u32>,
    timeline_grade: Option<Grade>,
}

struct DrawConfig {
    canvas: Canvas,
    out: (format::Pixel, TimelineSpace),
    timeline: TimelineSpace,
    kept: crate::hdr::Dynamic,
    more_kept: Vec<crate::hdr::Dynamic>,
}

pub(crate) struct Painter {
    drawer: Drawer,
    subtitles: crate::player::Subtitles,
    config: DrawConfig,
    gpu_made: i64,
    spent: Duration,
}

impl Painter {
    pub(crate) fn draw(&mut self, ready: Ready) -> Result<(frame::Video, Vec<frame::Video>)> {
        let clock = Instant::now();
        let out = draw_with(&mut self.drawer, &self.subtitles, &self.config, ready)?;
        self.gpu_made += 1;
        self.spent += clock.elapsed();
        Ok(out)
    }

    pub(crate) fn gpu_frames(&self) -> i64 {
        self.gpu_made
    }

    pub(crate) fn spent(&self) -> Duration {
        self.spent
    }

    pub(crate) fn drawing(&self) -> Drawing {
        self.drawer.spent()
    }

    pub(crate) fn through_memory(&self) -> Option<&str> {
        self.drawer.through_memory()
    }

    pub(crate) fn more_through_memory(&self) -> Vec<Option<String>> {
        self.drawer.more_through_memory()
    }
}

fn draw_with(
    drawer: &mut Drawer,
    subtitles: &crate::player::Subtitles,
    config: &DrawConfig,
    ready: Ready,
) -> Result<(frame::Video, Vec<frame::Video>)> {
    if let Some(grade) = ready.timeline_grade.as_ref() {
        drawer.screen.set_timeline_grade(Some(grade));
    }
    subtitles.hold_at(&config.canvas, ready.j);
    let titles = subtitles.shown_at(&config.canvas, ready.j).0;
    let split = !titles.is_empty() && drawer.has_clean_more();
    let mut more: Vec<Option<frame::Video>> = vec![None; drawer.more_len()];
    if split {
        drawer.draw_scene(
            &ready.picture,
            &[],
            (&ready.placed, &ready.kernels, config.timeline),
            config.canvas.size,
        );
        for (i, frame) in drawer.more_frames_matching(config.timeline, false)? {
            more[i] = Some(frame);
        }
    }
    let mut out = drawer.frame(
        &ready.picture,
        &titles,
        (&ready.placed, &ready.kernels, config.timeline),
        config.canvas.size,
        (config.out.0, (config.timeline, config.out.1)),
    )?;
    for (i, frame) in drawer.more_frames_matching(config.timeline, true)? {
        more[i] = Some(frame);
    }
    if !split {
        for (i, frame) in drawer.more_frames_matching(config.timeline, false)? {
            more[i] = Some(frame);
        }
    }
    let mut more: Vec<frame::Video> = more.into_iter().map(|f| f.expect("drawn")).collect();
    let (like, light) = (ready.dolby_vision.as_ref(), ready.light.as_ref());
    dress(&mut out, config.kept, like, light)?;
    for (f, &dynamic) in more.iter_mut().zip(&config.more_kept) {
        dress(f, dynamic, like, light)?;
    }
    Ok((out, more))
}

fn dress(
    out: &mut frame::Video,
    dynamic: crate::hdr::Dynamic,
    like: Option<&frame::Video>,
    light: Option<&crate::hdr::Hdr10Plus>,
) -> Result<()> {
    if dynamic.dolby_vision
        && let Some(from) = like
    {
        let dv = crate::hdr::Dynamic {
            hdr10plus: false,
            dolby_vision: true,
        };
        crate::hdr::copy_dynamic(from, out, dv)?;
    }
    if dynamic.hdr10plus {
        match light {
            Some(light) => light.attach(out)?,
            None => crate::light::FrameLight::default()
                .hdr10plus()
                .attach(out)?,
        }
    }
    Ok(())
}

pub(crate) struct MoreOut {
    pub(crate) pixel: format::Pixel,
    pub(crate) target: TimelineSpace,
    pub(crate) written: Option<(u32, u32)>,
    pub(crate) alpha: Option<AlphaOut>,
    pub(crate) handoff: Option<Handoff>,
    pub(crate) dynamic: crate::hdr::Dynamic,
    pub(crate) burn_in: bool,
}

struct DrawnMore {
    pixel: format::Pixel,
    target: TimelineSpace,
    encoder: Option<Handoff>,
    writing: crate::screen::Writing,
    through_memory: Option<String>,
    burn_in: bool,
}

pub(crate) enum Handoff {
    Cuda(crate::cuda::CudaDevice, crate::cuda::CudaFrames),
    Surfaces(crate::hw::Frames),
    Held,
}

impl Handoff {
    pub(crate) fn of(
        kind: vidcut_core::export::EncoderChoice,
        cuda: Option<(crate::cuda::CudaDevice, crate::cuda::CudaFrames)>,
        upload: Option<&super::encode::Upload>,
    ) -> Result<Option<Self>> {
        Ok(match (cuda, upload) {
            (Some((device, frames)), _) => Some(Self::Cuda(device, frames)),
            (None, Some(up)) if kind == vidcut_core::export::EncoderChoice::VideoToolbox => {
                // SAFETY: `up.frames` is the encoder's live frames reference.
                Some(Self::Surfaces(unsafe { crate::hw::Frames::of(up.frames)? }))
            }
            _ => None,
        })
    }
}

pub(crate) struct Drawer {
    on: std::sync::Arc<crate::screen::Offscreen>,
    screen: crate::screen::Screen,
    encoder: Option<Handoff>,
    defer_memory: bool,
    through_memory: Option<String>,
    spent: (Duration, Duration),
    more: Vec<DrawnMore>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Drawing {
    pub(crate) picture_in: Duration,
    pub(crate) draw: Duration,
    pub(crate) buffer: Duration,
    pub(crate) planes: Duration,
}

impl Drawer {
    pub(crate) fn new(encoder: Option<Handoff>) -> Result<Self> {
        Ok(Self {
            on: crate::screen::offscreen().map_err(Error::Invalid)?,
            screen: crate::screen::Screen::for_export(),
            encoder,
            defer_memory: false,
            through_memory: None,
            spent: Default::default(),
            more: Vec::new(),
        })
    }

    pub(crate) fn deferred_memory(mut self) -> Self {
        self.defer_memory = true;
        self
    }

    fn also(&mut self, more: Vec<MoreOut>) {
        self.more = more
            .into_iter()
            .map(|m| DrawnMore {
                pixel: m.pixel,
                target: m.target,
                encoder: m.handoff,
                writing: crate::screen::Writing::new(m.alpha, m.written),
                through_memory: None,
                burn_in: m.burn_in,
            })
            .collect();
    }

    pub(crate) fn has_clean_more(&self) -> bool {
        self.more.iter().any(|m| !m.burn_in)
    }

    pub(crate) fn more_len(&self) -> usize {
        self.more.len()
    }

    pub(crate) fn draw_scene(
        &mut self,
        picture: &std::sync::Arc<crate::player::Picture>,
        titles: &[crate::player::TitleOver],
        layers: crate::screen::Layers<'_>,
        (w, h): (u32, u32),
    ) {
        let clock = Instant::now();
        self.screen
            .draw_pending(&self.on.gpu, Some(picture), titles, layers, w, h);
        self.spent.0 += clock.elapsed();
    }

    pub(crate) fn keeps(&self) -> crate::hw::GpuPictures {
        self.on.gpu.gpu_pictures()
    }

    pub(crate) fn through_memory(&self) -> Option<&str> {
        self.through_memory.as_deref()
    }

    pub(crate) fn spent(&self) -> Drawing {
        let (picture_in, buffer) = self.screen.spent();
        Drawing {
            picture_in,
            draw: self.spent.0.saturating_sub(picture_in),
            buffer,
            planes: self.spent.1.saturating_sub(buffer),
        }
    }

    pub(crate) fn frame(
        &mut self,
        picture: &std::sync::Arc<crate::player::Picture>,
        titles: &[crate::player::TitleOver],
        layers: crate::screen::Layers<'_>,
        (w, h): (u32, u32),
        (pixel, colors): (format::Pixel, (TimelineSpace, TimelineSpace)),
    ) -> Result<frame::Video> {
        let clock = Instant::now();
        self.screen
            .draw_pending(&self.on.gpu, Some(picture), titles, layers, w, h);
        self.spent.0 += clock.elapsed();
        let clock = Instant::now();
        let out = self.planes(pixel, colors);
        self.screen.flush_pending(&self.on.gpu);
        self.spent.1 += clock.elapsed();
        out
    }

    fn planes(
        &mut self,
        pixel: format::Pixel,
        colors: (TimelineSpace, TimelineSpace),
    ) -> Result<frame::Video> {
        let to = Planes {
            writing: None,
            encoder: self.encoder.as_ref(),
            defer_memory: self.defer_memory,
            through_memory: &mut self.through_memory,
        };
        to.made(&self.on.gpu, &mut self.screen, pixel, colors)
    }

    pub(crate) fn more_frames_matching(
        &mut self,
        timeline: TimelineSpace,
        burn_in: bool,
    ) -> Result<Vec<(usize, frame::Video)>> {
        let clock = Instant::now();
        let (gpu, screen, defer_memory) = (&self.on.gpu, &mut self.screen, self.defer_memory);
        let mut out = Vec::new();
        for (i, m) in self.more.iter_mut().enumerate() {
            if m.burn_in != burn_in {
                continue;
            }
            let to = Planes {
                writing: Some(&mut m.writing),
                encoder: m.encoder.as_ref(),
                defer_memory,
                through_memory: &mut m.through_memory,
            };
            out.push((i, to.made(gpu, screen, m.pixel, (timeline, m.target))?));
        }
        if !out.is_empty() {
            screen.flush_pending(gpu);
        }
        self.spent.1 += clock.elapsed();
        Ok(out)
    }

    pub(crate) fn more_through_memory(&self) -> Vec<Option<String>> {
        self.more.iter().map(|m| m.through_memory.clone()).collect()
    }
}

struct Planes<'a> {
    writing: Option<&'a mut crate::screen::Writing>,
    encoder: Option<&'a Handoff>,
    defer_memory: bool,
    through_memory: &'a mut Option<String>,
}

impl Planes<'_> {
    fn made(
        mut self,
        gpu: &crate::screen::Gpu,
        screen: &mut crate::screen::Screen,
        pixel: format::Pixel,
        colors: (TimelineSpace, TimelineSpace),
    ) -> Result<frame::Video> {
        let handed = match (self.encoder, &self.through_memory) {
            (Some(Handoff::Cuda(device, frames)), None) => Some(screen.encoded_in(
                self.writing.as_deref_mut(),
                gpu,
                pixel,
                colors,
                crate::screen::Sink::Cuda(device, frames),
            )),
            (Some(Handoff::Surfaces(frames)), None) => Some(frames.fresh().and_then(|f| {
                screen.encoded_in(
                    self.writing.as_deref_mut(),
                    gpu,
                    pixel,
                    colors,
                    crate::screen::Sink::Surface(f),
                )
            })),
            (Some(Handoff::Held), None) => Some(screen.encoded_in(
                self.writing.as_deref_mut(),
                gpu,
                pixel,
                colors,
                crate::screen::Sink::Held,
            )),
            _ => None,
        };
        match handed {
            Some(Ok(out)) => return Ok(out),
            Some(Err(e)) => *self.through_memory = Some(e.to_string()),
            None => {}
        }
        let memory = match (self.defer_memory, self.encoder) {
            (true, None) => crate::screen::Sink::QueuedMemory,
            _ => crate::screen::Sink::Memory,
        };
        let out = screen.encoded_in(self.writing, gpu, pixel, colors, memory)?;
        match self.encoder {
            Some(Handoff::Cuda(_, frames)) => {
                let mut up = frames.upload(&out)?;
                crate::color::tag_frame(&mut up, colors.1);
                Ok(up)
            }
            _ => Ok(out),
        }
    }
}

type Painted<'a> = (&'a Look, &'a Path, Option<&'a frame::Video>);

pub(crate) struct Single {
    drawer: Drawer,
    maker: Maker,
    fitting: Fitting,
}

impl Single {
    pub(crate) fn new(reading: Reading) -> Result<Self> {
        let drawer = Drawer::new(None)?;
        let maker = Maker::new((2, 2, format::Pixel::YUV420P), drawer.keeps(), reading)
            .holding()
            .drawing();
        Ok(Self {
            drawer,
            maker,
            fitting: Fitting::none(),
        })
    }

    pub(crate) fn draw(
        &mut self,
        frame: &frame::Video,
        rotation: u16,
        size: (u32, u32),
        pixel: format::Pixel,
        path: &Path,
        (alpha, lut): (AlphaMode, Option<&crate::screen::Lut>),
    ) -> Result<frame::Video> {
        let made = self.maker.make(&mut self.fitting, frame, path)?;
        let picture = crate::player::Picture::new(made, rotation, None, None)
            .with_sampling(Sampling::Rounded)
            .with_alpha_mode(alpha)
            .with_lut(lut.cloned());
        let picture = std::sync::Arc::new(picture);
        let layers = (&[][..], &[][..], TimelineSpace::Sdr);
        self.drawer.frame(
            &picture,
            &[],
            layers,
            size,
            (pixel, (TimelineSpace::Sdr, TimelineSpace::Sdr)),
        )
    }

    fn on_offscreen(&self) -> bool {
        crate::screen::offscreen().is_ok_and(|o| std::sync::Arc::ptr_eq(&self.drawer.on, &o))
    }

    pub(crate) fn small_luma(&self, picture: &frame::Video) -> Result<Vec<u8>> {
        crate::screen::held::small_luma(&self.drawer.on.gpu, picture, crate::analysis::MEASURE)
    }

    fn woven(
        &mut self,
        (frame, (before, after)): (&frame::Video, Around<'_>),
        rotation: u16,
        (path, lut, mode): (&Path, Option<&crate::screen::Lut>, Option<AlphaMode>),
    ) -> Result<crate::player::Picture> {
        let made = self.maker.make(&mut self.fitting, frame, path)?;
        let picture =
            crate::player::Picture::new(made, rotation, None, None).with_lut(lut.cloned());
        let Some(top_first) = crate::decode::FrameProps::of(frame).top_field_first else {
            return Ok(picture);
        };
        let mut field = |f: Option<&frame::Video>| -> Result<Option<std::sync::Arc<_>>> {
            f.map(|f| {
                let made = self.maker.make(&mut self.fitting, f, path)?;
                let alone = crate::player::Woven {
                    top_first,
                    second: false,
                    before: None,
                    after: None,
                };
                let field =
                    crate::player::Picture::new(made, rotation, None, None).with_lut(lut.cloned());
                let field = match mode {
                    Some(mode) => field.with_alpha_mode(mode),
                    None => field,
                };
                Ok(std::sync::Arc::new(field.with_woven(alone)))
            })
            .transpose()
        };
        let woven = crate::player::Woven {
            top_first,
            second: false,
            before: field(before)?,
            after: field(after)?,
        };
        Ok(picture.with_woven(woven))
    }

    fn held(
        &mut self,
        frames: (&frame::Video, Around<'_>),
        rotation: u16,
        drawn: Painted<'_>,
    ) -> Result<frame::Video> {
        let pixel = crate::screen::held::rgb_pixel(drawn.0.form.0).0;
        self.draw_to(frames, rotation, drawn, (pixel, crate::screen::Sink::Held))
    }

    fn draw_to(
        &mut self,
        frames: (&frame::Video, Around<'_>),
        rotation: u16,
        (look, path, matte): Painted<'_>,
        (pixel, sink): (format::Pixel, crate::screen::Sink<'_>),
    ) -> Result<frame::Video> {
        let mode = look.alpha.map(|t| t.mode);
        let picture = self.woven(frames, rotation, (path, look.lut.as_ref(), mode))?;
        let picture = match look.alpha {
            Some(Through { mode, matte }) => {
                picture.with_alpha_mode(mode).with_alpha_use(match matte {
                    true => AlphaUse::Matte,
                    false => AlphaUse::Multiplied,
                })
            }
            None => picture,
        };
        let picture = match matte {
            Some(m) => picture.with_matte(Some(frame_ref(m)?)),
            None => picture,
        };
        let placed = [look.placed.clone()];
        let (picture, placed) = match look.placed.is_empty() {
            true if look.rounded => (picture.with_sampling(Sampling::Rounded), &placed[..0]),
            true => (picture, &placed[..0]),
            false => {
                let sampling = Sampling::Colors {
                    frame: look.frame,
                    origin: look.origin,
                };
                (picture.with_sampling(sampling), &placed[..])
            }
        };
        let picture = std::sync::Arc::new(picture);
        let (gpu, screen) = (&self.drawer.on.gpu, &mut self.drawer.screen);
        let ((w, h), form) = (look.size, look.form);
        screen.set_fonts(&look.fonts);
        screen.draw_pending(
            gpu,
            Some(&picture),
            &[],
            (placed, &[look.kernel], form.1),
            w,
            h,
        );
        let out = screen.encoded(gpu, pixel, (form.1, form.1), sink);
        screen.flush_pending(gpu);
        out
    }
}

impl VideoFrames {
    pub fn new(
        pieces: &[VideoPiece],
        fps: Rational,
        width: u32,
        height: u32,
        pixel: format::Pixel,
        target: TimelineSpace,
    ) -> Self {
        Self {
            pieces: pieces.to_vec(),
            fps,
            piece: 0,
            k: 0,
            open: Vec::new(),
            reading: Vec::new(),
            ahead: Ahead::new(),
            black: None,
            clear: None,
            colored: None,
            generated: Lru::new(),
            color_sides: ColorSides::new(),
            flats: Lru::new(),
            mattes: Lru::new(),
            decoder: None,
            maker: Maker::new(
                (width, height, format::Pixel::YUV420P),
                Vec::new(),
                Reading::Stream,
            ),
            gpu_made: 0,
            rotation: 0,
            last_decoder: None,
            last_decoding: None,
            last_went: None,
            gpu_decoded: 0,
            dynamic: Default::default(),
            light: Default::default(),
            sources: Vec::new(),
            out: (pixel, target),
            timeline: TimelineSpace::Sdr,
            titled: Lru::new(),
            subtitles: Default::default(),
            timeline_height: height,
            drawer: None,
            drawn: 0,
            encoder: None,
            defer_memory: false,
            spent: Default::default(),
            smoother: None,
            colors: false,
            alpha: false,
            clear_gaps: false,
            written_alpha: None,
            written: None,
            output_lut: None,
            timeline_grade: None,
            graded_from: 0,
            grade_pace: Pace::default(),
            fields: false,
            frame_size: None,
            resize_filter: Default::default(),
            fonts: Default::default(),
            whole: None,
            input_luts: Default::default(),
            kept: Default::default(),
            more: Vec::new(),
            more_kept: Vec::new(),
            max_texture: None,
        }
    }

    pub(crate) fn deferred_memory(mut self) -> Self {
        self.defer_memory = true;
        self
    }

    pub(crate) fn encode_on(mut self, encoder: Option<Handoff>) -> Self {
        self.encoder = encoder;
        self
    }

    pub(crate) fn also(mut self, more: Vec<MoreOut>) -> Self {
        for m in &more {
            self.dynamic.hdr10plus |= m.dynamic.hdr10plus;
            self.dynamic.dolby_vision |= m.dynamic.dolby_vision;
        }
        self.more_kept = more.iter().map(|m| m.dynamic).collect();
        self.more = more;
        self
    }

    pub(crate) fn written_at(mut self, size: (u32, u32)) -> Self {
        let (w, h, _) = self.maker.out();
        self.written = (size != (w, h)).then_some(size);
        self
    }

    pub fn through_memory(&self) -> Option<&str> {
        self.drawer.as_ref().and_then(Drawer::through_memory)
    }

    pub fn with_timeline(mut self, timeline: TimelineSpace) -> Self {
        self.timeline = timeline;
        self
    }

    pub fn with_output_lut(mut self, path: Option<&Path>) -> Result<Self> {
        self.output_lut = path.map(crate::screen::load_lut).transpose()?;
        Ok(self)
    }

    pub fn with_fields(mut self, fields: bool) -> Self {
        self.fields = fields;
        self
    }

    pub fn with_timeline_grade(mut self, grade: Option<&Grade>) -> Self {
        self.set_timeline_grade(grade);
        self
    }

    pub fn set_timeline_grade(&mut self, grade: Option<&Grade>) {
        self.timeline_grade = grade.cloned();
        if let Some(drawer) = &mut self.drawer {
            drawer.screen.set_timeline_grade(grade);
        }
    }

    pub fn grading_from(mut self, frame: i64) -> Self {
        self.graded_from = frame;
        self
    }

    pub fn grading_pace(mut self, pace: Pace) -> Self {
        self.grade_pace = pace;
        self
    }

    pub fn in_frame(mut self, size: (u32, u32)) -> Self {
        self.frame_size = Some(size);
        self
    }

    pub fn with_resize_filter(mut self, filter: vidcut_core::model::ResizeFilter) -> Self {
        self.set_resize_filter(filter);
        self
    }

    pub fn set_resize_filter(&mut self, filter: vidcut_core::model::ResizeFilter) {
        if self.resize_filter != filter {
            self.resize_filter = filter;
            self.flats.clear();
            self.mattes.clear();
        }
        if let Some(drawer) = &mut self.drawer {
            drawer.screen.set_resize_filter(filter);
        }
    }

    pub fn with_fonts(mut self, fonts: &FontSet) -> Self {
        self.set_fonts(fonts);
        self
    }

    pub fn set_fonts(&mut self, fonts: &FontSet) {
        if self.fonts != *fonts {
            self.fonts = fonts.clone();
            self.flats.clear();
            self.mattes.clear();
        }
        if let Some(drawer) = &mut self.drawer {
            drawer.screen.set_fonts(fonts);
        }
    }

    fn canvas(&self) -> Canvas {
        let (w, h, _) = self.maker.out();
        Canvas {
            fps: self.fps.as_f64(),
            size: (w, h),
            timeline: self.timeline_height,
            fonts: self.fonts.clone(),
        }
    }

    fn whole_of(&self, placed: &[Vec<Placed>]) -> Option<(u32, u32)> {
        let (w, h, _) = self.maker.out();
        let most = self.max_texture?;
        self.frame_size.filter(|&(fw, fh)| {
            let sized = (f64::from(fw), f64::from(fh));
            let fits = fw <= most && fh <= most;
            (w < fw || h < fh)
                && fits
                && !self.colors
                && vidcut_core::place::whole_frame(placed, sized)
        })
    }

    fn made_size(&self) -> (u32, u32) {
        let (w, h, _) = self.maker.out();
        self.whole.unwrap_or((w, h))
    }

    pub fn with_burn(
        mut self,
        cues: Vec<super::subtitles::Cue>,
        style: SubtitleStyle,
        timeline_height: u32,
    ) -> Self {
        self.timeline_height = timeline_height;
        let frames = self.pieces.iter().map(VideoPiece::frames).sum();
        self.subtitles
            .burn_ahead(&cues, &style, self.canvas(), frames);
        self
    }

    pub fn sources(&self) -> &[super::SourceNote] {
        &self.sources
    }

    fn read_from(
        &mut self,
        path: &std::path::Path,
        decoding: &crate::decode::Decoding,
        went: Option<crate::route::Went>,
    ) {
        let source = super::SourceNote {
            path: path.to_path_buf(),
            decoding: decoding.clone(),
            went: went.and_then(crate::route::Went::label),
        };
        match self.sources.iter_mut().find(|s| s.path == source.path) {
            Some(s) if *s == source => return,
            Some(s) => *s = source.clone(),
            None => self.sources.push(source.clone()),
        }
        crate::progress::note(super::Note::Source(source));
    }

    pub(crate) fn keeping(mut self, keep: crate::hw::GpuPictures) -> Self {
        self.maker = Maker::new(self.maker.out(), keep, self.maker.reading());
        self
    }

    pub fn single_frames(mut self) -> Self {
        self.maker.read_as(Reading::Frames);
        self
    }

    pub(crate) fn clear_stages(&mut self) {
        self.maker.clear_stages();
    }

    pub fn decode_on(mut self, gpu: crate::hw::GpuDecoder) -> Self {
        self.decoder = Some(gpu);
        self
    }

    pub(crate) fn colors_only(mut self) -> Self {
        self.colors = true;
        self
    }

    pub(crate) fn keeping_alpha(mut self) -> Self {
        self.alpha = true;
        self
    }

    pub(crate) fn writing_alpha(mut self, form: Option<AlphaOut>) -> Self {
        self.alpha = form.is_some();
        self.written_alpha = form;
        self
    }

    pub(crate) fn clear_gaps(mut self) -> Self {
        self.clear_gaps = true;
        self
    }

    pub fn decoded_on(&self) -> Option<crate::hw::Kind> {
        self.last_decoder
    }

    pub fn decoding(&self) -> Option<std::sync::Arc<crate::decode::Decoding>> {
        self.last_decoding.clone()
    }

    pub fn rotation(&self) -> u16 {
        self.rotation
    }

    pub fn with_dynamic(mut self, dynamic: crate::hdr::Dynamic) -> Self {
        self.dynamic = dynamic;
        self.kept = dynamic;
        self
    }

    pub fn with_light(
        mut self,
        light: std::collections::HashMap<
            std::path::PathBuf,
            std::sync::Arc<crate::light::LightAnalysis>,
        >,
    ) -> Self {
        self.light = light;
        self
    }

    pub fn gpu_frames(&self) -> i64 {
        self.gpu_made
    }

    pub fn gpu_decoded(&self) -> i64 {
        self.gpu_decoded
    }

    pub fn fps(&self) -> Rational {
        self.fps
    }

    pub(crate) fn decoding_time(&self) -> Duration {
        self.spent.0
    }

    pub fn next_frame(&mut self) -> Result<Option<frame::Video>> {
        Ok(self.next_made()?.map(|(f, _)| f))
    }

    fn start_drawing(&mut self) -> Result<()> {
        if self.drawer.is_none() {
            let mut drawer = Drawer::new(self.encoder.take())?;
            if self.defer_memory {
                drawer = drawer.deferred_memory();
            }
            drawer.also(std::mem::take(&mut self.more));
            drawer.screen.keep_alpha(self.alpha);
            drawer
                .screen
                .premultiply(self.written_alpha == Some(AlphaOut::Premultiplied));
            drawer.screen.write_at(self.written);
            drawer.screen.set_output_lut(self.output_lut.clone());
            drawer
                .screen
                .set_timeline_grade(self.timeline_grade.as_ref());
            drawer.screen.set_frame_size(self.frame_size);
            drawer.screen.set_resize_filter(self.resize_filter);
            drawer.screen.set_fonts(&self.fonts);
            self.max_texture = Some(drawer.on.gpu.device.limits().max_texture_dimension_2d);
            let (out, reading) = (self.maker.out(), self.maker.reading());
            self.maker = Maker::new(out, drawer.keeps(), reading).holding().drawing();
            self.drawer = Some(drawer);
        }
        Ok(())
    }

    pub(crate) fn take_painter(&mut self) -> Result<Painter> {
        self.start_drawing()?;
        let drawer = self.drawer.take().expect("made above").deferred_memory();
        Ok(Painter {
            drawer,
            subtitles: std::mem::take(&mut self.subtitles),
            config: DrawConfig {
                canvas: self.canvas(),
                out: self.out,
                timeline: self.timeline,
                kept: self.kept,
                more_kept: std::mem::take(&mut self.more_kept),
            },
            gpu_made: 0,
            spent: Duration::ZERO,
        })
    }

    pub(crate) fn next_ready(&mut self) -> Result<Option<Ready>> {
        let clock = Instant::now();
        let layers = self.next_layers()?;
        self.spent.0 += clock.elapsed();
        let Some(layers) = layers else {
            return Ok(None);
        };
        Ok(Some(self.prepare_ready(layers)?))
    }

    pub(crate) fn next_kept(
        &mut self,
        picture: &std::sync::Arc<crate::player::Picture>,
    ) -> Result<Option<(frame::Video, Vec<Option<Origin>>)>> {
        if self.dynamic.dolby_vision || self.dynamic.hdr10plus {
            return self.next_made();
        }
        self.start_drawing()?;
        let clock = Instant::now();
        let passed = self.next(Take::Skip)?;
        self.spent.0 += clock.elapsed();
        if passed.is_none() {
            return Ok(None);
        }
        let origins = std::iter::once(picture)
            .chain(picture.over().iter().map(|o| &o.picture))
            .map(|p| p.origin().cloned())
            .collect();
        let clock = Instant::now();
        let ready = self.ready_picture(picture.clone(), None, None);
        let out = self.draw_ready(ready);
        self.spent.1 += clock.elapsed();
        Ok(Some((out?, origins)))
    }

    pub(crate) fn next_made(&mut self) -> Result<Option<(frame::Video, Vec<Option<Origin>>)>> {
        self.start_drawing()?;
        let clock = Instant::now();
        let layers = self.next_layers()?;
        self.spent.0 += clock.elapsed();
        let Some(layers) = layers else {
            return Ok(None);
        };
        let origins = layers.iter().map(|l| l.origin.clone()).collect();
        let clock = Instant::now();
        let ready = self.prepare_ready(layers)?;
        let out = self.draw_ready(ready);
        self.spent.1 += clock.elapsed();
        Ok(Some((out?, origins)))
    }

    fn prepare_ready(&mut self, layers: Vec<Layer>) -> Result<Ready> {
        let dv = shown_dolby_vision(&layers, self.dynamic)?;
        let light = self
            .dynamic
            .hdr10plus
            .then(|| {
                layers
                    .iter()
                    .filter_map(|l| l.frame.as_ref())
                    .filter_map(crate::hdr::Hdr10Plus::of_frame)
                    .reduce(|a, b| a.brightest(&b))
            })
            .flatten();
        let picture = std::sync::Arc::new(crate::player::picture(layers));
        Ok(self.ready_picture(picture, dv, light))
    }

    fn ready_picture(
        &mut self,
        picture: std::sync::Arc<crate::player::Picture>,
        dolby_vision: Option<frame::Video>,
        light: Option<crate::hdr::Hdr10Plus>,
    ) -> Ready {
        let k = (self.k - 1).max(0);
        let piece = self.pieces.get(self.piece);
        let j = self.drawn;
        self.drawn += 1;
        let timeline_grade = self
            .timeline_grade
            .as_ref()
            .filter(|g| g.is_keyed() || g.is_tracked())
            .map(|g| {
                g.at((self.graded_from + self.grade_pace.offset(j)) as f64)
                    .into_owned()
            });
        let placed = piece
            .filter(|_| !self.colors)
            .map(|p| crate::player::placed_of(p, k, &[]))
            .unwrap_or_default();
        let kernels: Vec<u32> = piece
            .map(crate::player::scales_of)
            .unwrap_or_default()
            .into_iter()
            .map(crate::screen::kernel)
            .collect();
        Ready {
            picture,
            dolby_vision,
            light,
            j,
            placed,
            kernels,
            timeline_grade,
        }
    }

    fn draw_ready(&mut self, ready: Ready) -> Result<frame::Video> {
        let config = DrawConfig {
            canvas: self.canvas(),
            out: self.out,
            timeline: self.timeline,
            kept: self.kept,
            more_kept: self.more_kept.clone(),
        };
        let drawer = self.drawer.as_mut().expect("made above");
        let (out, _) = draw_with(drawer, &self.subtitles, &config, ready)?;
        self.gpu_made += 1;
        Ok(out)
    }

    pub(crate) fn next_layers(&mut self) -> Result<Option<Vec<Layer>>> {
        let Some(layers) = self.next(Take::Picture)? else {
            return Ok(None);
        };
        let layers = layers.expect("a picture was asked for");
        let heaviest = heaviest(&layers);
        let shown = &layers[heaviest];
        let read = shown
            .decoding
            .as_ref()
            .filter(|d| {
                shown.went != self.last_went
                    || self
                        .last_decoding
                        .as_ref()
                        .is_none_or(|last| !std::sync::Arc::ptr_eq(last, d))
            })
            .and_then(
                |d| match self.pieces.get(self.piece)?.layers().get(heaviest) {
                    Some((VideoPiece::Source { path, .. }, _)) => Some((path.clone(), d.clone())),
                    _ => None,
                },
            );
        if let Some((path, d)) = read {
            self.read_from(&path, &d, shown.went);
        }
        self.last_went = shown.went;
        self.rotation = shown.rotation;
        self.last_decoder = shown.decoder;
        self.last_decoding = shown.decoding.clone();
        self.gpu_decoded += i64::from(shown.decoder.is_some());
        Ok(Some(layers))
    }

    pub fn skip_frame(&mut self) -> Result<bool> {
        let skipped = self.next(Take::Pass)?.is_some();
        self.drawn += i64::from(skipped);
        if skipped {
            self.subtitles.skip_to(self.drawn);
        }
        Ok(skipped)
    }

    pub(crate) fn skip(&mut self, frames: i64) -> Result<()> {
        for _ in 0..frames {
            if self.next(Take::Skip)?.is_none() {
                return Err(Error::Invalid(
                    "plan has fewer video frames than expected".into(),
                ));
            }
            self.drawn += 1;
        }
        if frames > 0 {
            self.subtitles.skip_to(self.drawn);
        }
        Ok(())
    }

    fn next(&mut self, take: Take) -> Result<Option<Option<Vec<Layer>>>> {
        loop {
            let Some(piece) = self.pieces.get(self.piece) else {
                return Ok(None);
            };
            if self.k >= piece.frames() {
                self.piece += 1;
                self.k = 0;
                continue;
            }
            let k = self.k;
            self.k += 1;
            let piece = piece.clone();
            let layers = piece.layers();
            let files = layers
                .iter()
                .any(|(l, _)| matches!(l, VideoPiece::Source { .. }));
            if k == 0 && files {
                self.start_layers(&piece)?;
            }
            if k == 1 && files {
                self.open_next();
            }
            let placed = crate::player::placed_of(&piece, k, &[]);
            self.whole = self.whole_of(&placed);
            let smooths = piece.smooths();
            let mut made = Vec::with_capacity(layers.len());
            for (i, (layer, ramp)) in layers.into_iter().enumerate() {
                let started = Instant::now();
                let weight = ramp.map(|r| r.weight(k));
                let smooth = smooths[i].zip(ramp).map(|(s, r)| (s, s.at(&r, k)));
                let VideoPiece::Source {
                    image,
                    pace,
                    retime,
                    alpha_mode,
                    upscale,
                    made: cached,
                    ..
                } = layer
                else {
                    if take == Take::Picture {
                        let mut sampling = Sampling::Own;
                        let (frame, how) = match layer {
                            VideoPiece::Generated {
                                picture: Generated::Title(t),
                                ..
                            } => {
                                let (frame, placed) = self.title_frame(&t.after(k))?;
                                sampling = Sampling::Within(std::sync::Arc::new(placed));
                                (frame, Made::Generated)
                            }
                            VideoPiece::Generated { picture, .. } => {
                                let pattern = picture
                                    .at(k)
                                    .ok_or_else(|| Error::Invalid("no pattern".into()))?;
                                let how = match pattern {
                                    Pattern::SolidColor(color) => Made::Solid(color),
                                    _ => Made::Generated,
                                };
                                (self.generated_frame(pattern)?, how)
                            }
                            VideoPiece::Flat {
                                pieces,
                                timeline_grade,
                                grade_from,
                                grade_pace,
                                ..
                            } => {
                                let grade = timeline_grade
                                    .as_deref()
                                    .map(|g| (g, *grade_from, grade_pace));
                                let mut made =
                                    self.flat_picture(pieces, grade, layer.position(k))?;
                                self.black_metadata(&mut made)?;
                                (made, Made::Generated)
                            }
                            _ => {
                                let black = vidcut_core::render::BLACK;
                                (self.solid_frame(black)?, Made::Solid(black))
                            }
                        };
                        made.push(Layer {
                            frame: Some(frame),
                            weight,
                            rotation: 0,
                            sampling,
                            decoder: None,
                            decoding: None,
                            went: None,
                            share: 1.0,
                            woven: None,
                            second: false,
                            lut: None,
                            origin: Some(Origin {
                                made: how,
                                upscaled: None,
                                when: Instant::now(),
                                took: started.elapsed(),
                                cached: None,
                            }),
                            alpha_mode: match layer {
                                VideoPiece::Flat { .. }
                                | VideoPiece::Generated {
                                    picture: Generated::Title(_),
                                    ..
                                } => AlphaMode::Premultiplied,
                                _ => AlphaMode::Straight,
                            },
                            alpha_use: AlphaUse::Shown,
                            matte: None,
                            mattes: Vec::new(),
                        });
                        if let Some(smooth) = smooth {
                            self.smoothed(&mut made, &piece, i, smooth, started)?;
                        }
                    }
                    continue;
                };
                let still = Pictures::of(image.as_ref()) == Pictures::Still;
                let backward = pace.speed() < 0.0 && !still;
                let retimed = !retime.is_nearest() && !still && pace.speed() > 0.0;
                let k = if still { 0 } else { k };
                let s = self.reading[i].expect("a file's picture is read");
                if take == Take::Skip {
                    if !backward {
                        self.open[s].skipped = true;
                    }
                    continue;
                }
                if take == Take::Pass {
                    if retimed {
                        let at = self.exact_at(s, layer, k);
                        self.pass_to(s, at)?;
                    } else if !backward {
                        self.pass_source_frame(s, layer, k)?;
                    }
                    continue;
                }
                let (rotation, decoder, decoding) = {
                    let src = &self.open[s];
                    (
                        src.reader.rotation(),
                        src.decoder,
                        src.reader.decoding().clone(),
                    )
                };
                let at = placed.get(i).map(Vec::as_slice).unwrap_or_default();
                let colors = self.colors && !at.is_empty();
                let frame = if backward {
                    self.reversed_frame(i, s, (&piece, layer), k, colors)?
                } else if retimed {
                    let mut own = at.to_vec();
                    vidcut_core::render_cache::held(&mut own, retimed);
                    self.retimed_frame(i, s, layer, k, &own)?
                } else if colors {
                    self.colors_source_frame(i, s, layer, k, at)?
                } else {
                    self.source_frame(i, s, layer, k)?
                };
                self.note_classic(s, at, *upscale);
                let sampling = match (backward, cached) {
                    (true, _) => Sampling::Own,
                    (false, Some(cached)) => Sampling::Placed {
                        fit: Fit {
                            size: cached.shape.size,
                            sar: cached.shape.sar,
                            rotation: cached.shape.rotation,
                        },
                        part: [0.0, 0.0, 1.0, 1.0],
                        placed: {
                            let mut held = placed.get(i).cloned().unwrap_or_default();
                            vidcut_core::render_cache::held(&mut held, cached.whole);
                            held.into()
                        },
                    },
                    (false, None) => self.open[s].sampling.clone(),
                };
                let woven = self.open[s].woven.as_ref().map(weave_ref).transpose()?;
                let (matte, alpha_mode, alpha_use) = match &self.open[s].matte {
                    Some(m) => (Some(frame_ref(&m.frame)?), m.mode, m.alpha_use),
                    None => (None, *alpha_mode, AlphaUse::Shown),
                };
                let mattes = self.matte_frames(at)?;
                made.push(Layer {
                    frame: Some(frame),
                    weight,
                    rotation: if self.open[s].upright { 0 } else { rotation },
                    sampling,
                    decoder,
                    decoding: Some(decoding),
                    went: self.open[s].fitting.went(),
                    share: self.share_of(s, rotation, placed.get(i)),
                    woven,
                    second: self.fields && !backward && layer.late_half(k),
                    lut: match self.open[s].lut_in {
                        true => None,
                        false => self.open[s].lut.clone(),
                    },
                    origin: Some(Origin {
                        made: self.open[s].how,
                        upscaled: self.open[s].upscaled,
                        when: Instant::now(),
                        took: started.elapsed(),
                        cached: self.open[s].cached(),
                    }),
                    alpha_mode,
                    alpha_use,
                    matte,
                    mattes,
                });
                if let Some(smooth) = smooth
                    && !backward
                {
                    self.smoothed(&mut made, &piece, i, smooth, started)?;
                }
            }
            return Ok(Some((take == Take::Picture).then_some(made)));
        }
    }

    fn smoothed(
        &mut self,
        made: &mut [Layer],
        piece: &VideoPiece,
        i: usize,
        (smooth, t): (&Smooth, f64),
        started: Instant,
    ) -> Result<()> {
        let Some((frame, matte, took)) = self.smooth_frame(piece, i, smooth, t)? else {
            return Ok(());
        };
        let hides_outgoing = smooth.mode.is_some() || smooth.clear;
        let last = made.last_mut().expect("just made");
        last.frame = Some(frame);
        last.origin = Some(Origin {
            made: Made::Smooth {
                retime: smooth.retime,
                at: t,
                took,
            },
            upscaled: None,
            when: Instant::now(),
            took: started.elapsed(),
            cached: None,
        });
        last.weight = None;
        last.rotation = 0;
        last.sampling = Sampling::Own;
        last.share = 1.0;
        last.woven = None;
        last.alpha_mode = match matte {
            Some(_) => AlphaMode::Premultiplied,
            None => AlphaMode::Straight,
        };
        last.alpha_use = AlphaUse::Shown;
        last.matte = matte;
        last.lut = None;
        if hides_outgoing && let [.., outgoing, _] = made {
            outgoing.weight = Some(0);
        }
        Ok(())
    }

    fn share_of(&self, s: usize, rotation: u16, placed: Option<&Vec<Placed>>) -> f64 {
        match (&self.open[s].current, placed.filter(|p| !p.is_empty())) {
            (Some((f, _)), Some(placed)) => {
                let (w, h, _) = self.maker.out();
                let size = (f64::from(w), f64::from(h));
                let fit = Fit::of(f, rotation);
                Placing::new(placed, size, fit.placement((w, h)), fit.pixels()).share(size)
            }
            _ => 1.0,
        }
    }

    fn solid_frame(&mut self, color: [u8; 3]) -> Result<frame::Video> {
        let black = color == vidcut_core::render::BLACK;
        let mut out = match black {
            true if self.written_alpha.is_some() || self.clear_gaps => frame_ref(self.clear()?)?,
            true => frame_ref(self.black()?)?,
            false => frame_ref(self.colored(color))?,
        };
        self.black_metadata(&mut out)?;
        Ok(out)
    }

    fn colored(&mut self, color: [u8; 3]) -> &frame::Video {
        if self.colored.as_ref().is_none_or(|(c, _)| *c != color) {
            let (w, h, _) = self.maker.out();
            self.colored = Some((color, filled(color, (w, h))));
        }
        &self.colored.as_ref().expect("just set").1
    }

    fn generated_frame(&mut self, pattern: Pattern) -> Result<frame::Video> {
        let colors = self.timeline;
        let mut out = match (pattern, colors) {
            (Pattern::SolidColor(color), TimelineSpace::Sdr) => frame_ref(self.colored(color))?,
            _ => {
                let key = (pattern, self.made_size());
                if !self.generated.contains(&key) {
                    let made = filled_generator(pattern, key.1, colors);
                    self.generated.insert(key, made);
                }
                frame_ref(self.generated.get(&key).expect("just set"))?
            }
        };
        self.black_metadata(&mut out)?;
        Ok(out)
    }

    fn title_frame(&mut self, shown: &ShownTitle) -> Result<(frame::Video, Placed)> {
        let (w, h) = self.made_size();
        let (placing, moved) = crate::player::titles::laid(
            shown,
            (w, h),
            self.timeline_height,
            self.timeline,
            &self.fonts,
        );
        if !self.titled.contains(&placing) {
            let made = crate::player::titles::frame(&placing, &self.fonts);
            self.titled.insert(placing.clone(), made);
        }
        let (made, origin) = self.titled.get(&placing).expect("just set");
        let size = (made.width(), made.height());
        let placed = crate::player::titles::placed(*origin, size, (w, h), moved);
        let mut out = frame_ref(made)?;
        self.black_metadata(&mut out)?;
        Ok((out, placed))
    }

    fn black_metadata(&self, out: &mut frame::Video) -> Result<()> {
        if self.dynamic.hdr10plus {
            crate::light::FrameLight::default()
                .hdr10plus()
                .attach(out)?;
        }
        Ok(())
    }

    pub fn forget_position(&mut self) {
        for s in self
            .open
            .iter_mut()
            .filter(|s| s.pictures != Pictures::Still)
        {
            s.current = None;
            s.normalized = None;
            s.before = None;
            s.woven = None;
        }
    }

    pub fn keyframe_time(&mut self, piece: &VideoPiece) -> Result<Option<f64>> {
        let VideoPiece::Source {
            path,
            image: None,
            color_space,
            camera_raw,
            ..
        } = piece
        else {
            return Ok(None);
        };
        let Some(clock) = Clock::of_piece(piece, self.fps) else {
            return Ok(None);
        };
        let input = Input::of(path, None, piece.media_rate(self.fps))
            .with_raw(camera_raw.as_deref().cloned());
        let target = clock.target(piece.position(0));
        let s = match self.open.iter().position(|s| s.reader.input() == &input) {
            Some(s) => s,
            None => {
                let bare = Source::bare(
                    &input,
                    clock,
                    Pictures::Video,
                    self.decoder.as_ref(),
                    self.maker.reading(),
                    self.measures(&input),
                    (*color_space, self.timeline.is_wide()),
                )?;
                self.open.push(bare);
                self.open.len() - 1
            }
        };
        let source = &mut self.open[s];
        let sought = source.seek(target);
        source.reader.from_keyframe();
        let at = source.reader.pending_pts().map(|p| p as f64 * source.tick);
        sought?;
        Ok(at)
    }

    pub fn read_piece(&mut self, piece: &VideoPiece) {
        self.read_pieces(std::slice::from_ref(piece));
    }

    pub fn read_pieces(&mut self, pieces: &[VideoPiece]) {
        self.pieces = pieces.to_vec();
        self.piece = 0;
        self.k = 0;
        self.ahead.forget();
    }

    fn clear(&mut self) -> Result<&frame::Video> {
        if self.clear.is_none() {
            let (w, h, _) = self.maker.out();
            let mut f = frame::Video::new(format::Pixel::YUVA444P12LE, w, h);
            fill_black(&mut f)?;
            f.data_mut(3).fill(0);
            crate::color::tag_frame(&mut f, TimelineSpace::Sdr);
            self.clear = Some(f);
        }
        Ok(self.clear.as_ref().expect("just set"))
    }

    fn black(&mut self) -> Result<&frame::Video> {
        if self.black.is_none() {
            let (w, h, pix) = self.maker.out();
            let mut f = frame::Video::new(pix, w, h);
            fill_black(&mut f)?;
            crate::color::tag_frame(&mut f, TimelineSpace::Sdr);
            self.black = Some(f);
        }
        Ok(self.black.as_ref().expect("just set"))
    }

    fn measures(&self, input: &Input) -> bool {
        self.dynamic.hdr10plus && !self.light.contains_key(input.path())
    }

    fn input_lut(&mut self, path: &Path) -> Result<crate::screen::Lut> {
        let stamp = vidcut_core::cube::stamp(path);
        if let Some(lut) = self.input_luts.get(&stamp) {
            return Ok(lut.clone());
        }
        let lut = crate::screen::load_lut(path)?;
        self.input_luts.insert(stamp, lut.clone());
        Ok(lut)
    }

    fn start_layers(&mut self, piece: &VideoPiece) -> Result<()> {
        let mut taken = vec![false; self.open.len()];
        let mut reading = Vec::new();
        for (i, (layer, _)) in piece.layers().into_iter().enumerate() {
            let VideoPiece::Source {
                path,
                image,
                pace,
                color_space,
                upscale,
                retime,
                input_lut,
                alpha_mode,
                camera_raw,
                ..
            } = layer
            else {
                reading.push(None);
                continue;
            };
            let Some(clock) = Clock::of_piece(layer, self.fps) else {
                reading.push(None);
                continue;
            };
            let lut = input_lut
                .as_deref()
                .map(|path| self.input_lut(path))
                .transpose()?;
            let pictures = Pictures::of(image.as_ref());
            let still = pictures == Pictures::Still;
            let from = if still { 0 } else { layer.position(0) };
            let input = Input::of(path, image.as_ref(), layer.media_rate(self.fps))
                .with_raw(camera_raw.as_deref().cloned());
            let target = clock.target(from);
            let free: Vec<usize> = (0..self.open.len())
                .filter(|&s| {
                    !taken[s]
                        && self.open[s].reader.input() == &input
                        && self.open[s].scale == *upscale
                        && self.open[s].reader.color_space() == *color_space
                })
                .collect();
            let reads_on = free
                .iter()
                .copied()
                .find(|&s| self.open[s].reads_on(target));
            let s = match reads_on.or(free.first().copied()) {
                Some(s) => {
                    if let Err(e) = self.open[s].reposition(clock, from, target) {
                        self.open[s].current = None;
                        self.open[s].normalized = None;
                        return Err(e);
                    }
                    s
                }
                None => {
                    let reclaimed = self
                        .ahead
                        .reclaim(|k| k.0 == input)
                        .transpose()?
                        .filter(|s| s.scale == *upscale && s.reader.color_space() == *color_space);
                    let opened = match reclaimed {
                        Some(mut source) => {
                            source.back();
                            source.reposition(clock, from, target)?;
                            source
                        }
                        None => match self.ahead.take(slot(self.piece, i)) {
                            Some(opened) => opened?,
                            None => Source::open(
                                &input,
                                clock,
                                from,
                                target,
                                pictures,
                                self.decoder.as_ref(),
                                self.maker.reading(),
                                self.measures(&input),
                                (*color_space, *upscale),
                                self.timeline.is_wide(),
                            )?,
                        },
                    };
                    self.open.push(opened);
                    taken.push(false);
                    self.open.len() - 1
                }
            };
            taken[s] = true;
            self.open[s].set_wide_gamut(self.timeline.is_wide());
            self.open[s].set_retime(*retime);
            self.open[s].set_lut(lut, *alpha_mode == AlphaMode::Premultiplied);
            if !(pace.speed() < 0.0 && !still) {
                self.open[s].reversed.clear();
            }
            reading.push(Some(s));
        }
        let now = Instant::now();
        for (source, taken) in self.open.iter_mut().zip(taken) {
            if taken {
                source.back();
            } else {
                source.leave(now);
            }
        }
        self.reading = reading;
        self.close_left();
        Ok(())
    }

    pub(crate) fn close_left(&mut self) {
        let now = Instant::now();
        let left: Vec<usize> = (0..self.open.len())
            .filter(|&s| self.open[s].left.is_some())
            .collect();
        let ages: Vec<(Duration, bool)> = left
            .iter()
            .map(|&s| {
                let source = &self.open[s];
                let since = source.left.expect("left");
                (now.duration_since(since), source.decoder.is_some())
            })
            .collect();
        let stays = staying(&ages);
        let mut closed = false;
        for (&s, stays) in left.iter().zip(stays).rev() {
            if !stays {
                drop(self.take_out(s));
                closed = true;
            }
        }
        if closed {
            crate::buffers::give_back();
        }
    }

    fn take_out(&mut self, s: usize) -> Source {
        for r in self.reading.iter_mut().flatten() {
            if *r > s {
                *r -= 1;
            }
        }
        self.open.remove(s)
    }

    fn open_next(&mut self) {
        let next = self
            .pieces
            .iter()
            .enumerate()
            .skip(self.piece + 1)
            .find(|(_, p)| {
                p.layers()
                    .iter()
                    .any(|(l, _)| matches!(l, VideoPiece::Source { frames, .. } if *frames > 0))
            })
            .map(|(j, p)| (j, p.clone()));
        let Some((j, piece)) = next else {
            return;
        };
        let mut used = vec![false; self.open.len()];
        for (i, (layer, _)) in piece.layers().into_iter().enumerate() {
            let VideoPiece::Source {
                path,
                image,
                color_space,
                upscale,
                camera_raw,
                ..
            } = layer
            else {
                continue;
            };
            let Some(clock) = Clock::of_piece(layer, self.fps) else {
                continue;
            };
            let (color_space, upscale) = (*color_space, *upscale);
            let input = Input::of(path, image.as_ref(), layer.media_rate(self.fps))
                .with_raw(camera_raw.as_deref().cloned());
            let free = |s: &usize| {
                !used[*s]
                    && self.open[*s].reader.input() == &input
                    && self.open[*s].scale == upscale
                    && self.open[*s].reader.color_space() == color_space
            };
            let read = (0..self.open.len()).find(|s| free(s) && self.open[*s].left.is_none());
            let left = (0..self.open.len()).find(free);
            if let Some(s) = read {
                used[s] = true;
                continue;
            }
            let pictures = Pictures::of(image.as_ref());
            let from = if pictures == Pictures::Still {
                0
            } else {
                layer.position(0)
            };
            let target = clock.target(from);
            let decoder = self.decoder.clone();
            let measure = self.measures(&input);
            let reading = self.maker.reading();
            let key = (input.clone(), clock.origin.to_bits(), from);
            if let Some(s) = left {
                let mut source = self.take_out(s);
                self.ahead.start(slot(j, i), key, move || {
                    source.resume(clock, from, target)?;
                    Ok(source)
                });
                return;
            }
            let wide = self.timeline.is_wide();
            self.ahead.start(slot(j, i), key, move || {
                Source::open(
                    &input,
                    clock,
                    from,
                    target,
                    pictures,
                    decoder.as_ref(),
                    reading,
                    measure,
                    (color_space, upscale),
                    wide,
                )
            });
            return;
        }
    }

    fn step(layer: &VideoPiece, k: i64) -> i64 {
        layer.position(k) - layer.position(0)
    }

    fn pass_source_frame(&mut self, s: usize, layer: &VideoPiece, k: i64) -> Result<()> {
        let first = self.open[s].source_frame;
        self.pass_at(s, first + Self::step(layer, k))
    }

    fn pass_at(&mut self, s: usize, pos: i64) -> Result<()> {
        let at = self.open[s].clock.target(pos);
        self.pass_to(s, at)
    }

    fn pass_to(&mut self, s: usize, at: f64) -> Result<()> {
        let src = &mut self.open[s];
        if src.advance(at)? {
            src.normalized = None;
        }
        Ok(())
    }

    fn exact_at(&self, s: usize, layer: &VideoPiece, k: i64) -> f64 {
        self.open[s].clock.origin + layer.exact(k) * self.fps.frames_to_secs(1)
    }

    fn source_frame(
        &mut self,
        i: usize,
        s: usize,
        layer: &VideoPiece,
        k: i64,
    ) -> Result<frame::Video> {
        let first = self.open[s].source_frame;
        self.frame_at(i, s, first + Self::step(layer, k), layer)
    }

    fn colors_source_frame(
        &mut self,
        i: usize,
        s: usize,
        layer: &VideoPiece,
        k: i64,
        placed: &[Placed],
    ) -> Result<frame::Video> {
        let pos = self.open[s].source_frame + Self::step(layer, k);
        let src = &mut self.open[s];
        src.advance(src.clock.target(pos))?;
        self.colors_frame(i, s, layer, placed)
    }

    fn reversed_frame(
        &mut self,
        i: usize,
        s: usize,
        (piece, layer): (&VideoPiece, &VideoPiece),
        k: i64,
        colors: bool,
    ) -> Result<frame::Video> {
        let pos = layer.position(k);
        let at = colors.then_some(k);
        let input = self.open[s].reader.input().clone();
        let made = |r: &Reversed| r.pos == pos && r.at == at && r.input == input;
        if !self.open[s].reversed.iter().any(made) {
            self.open[s].reversed.clear();
            let most = self.reversed_frames(s, colors);
            let mut shown: Vec<(i64, Option<i64>)> = Vec::new();
            for j in k..layer.frames() {
                let one = (layer.position(j), colors.then_some(j));
                if shown.last() != Some(&one) {
                    if shown.len() as i64 == most {
                        break;
                    }
                    shown.push(one);
                }
            }
            let low = shown.last().expect("frame k").0;
            for p in low..=pos {
                let mut here: Vec<Option<i64>> = shown
                    .iter()
                    .filter(|(q, _)| *q == p)
                    .map(|(_, j)| *j)
                    .collect();
                here.dedup();
                if here.is_empty() {
                    self.pass_at(s, p)?;
                }
                for j in here {
                    let frame = match j {
                        Some(j) => {
                            let src = &mut self.open[s];
                            src.advance(src.clock.target(p))?;
                            let placed = crate::player::placed_of(piece, j, &[]);
                            let placed = placed.get(i).map(Vec::as_slice).unwrap_or_default();
                            self.colors_frame(i, s, layer, placed)?
                        }
                        None => self.frame_at(i, s, p, layer)?,
                    };
                    let woven = self.open[s].woven.as_ref().map(weave_ref).transpose()?;
                    let src = &mut self.open[s];
                    let (how, upscaled) = (src.how, src.upscaled);
                    let matte = src.matte.as_ref().map(Matte::again).transpose()?;
                    let lut_in = src.lut_in;
                    src.reversed.push(Reversed {
                        input: input.clone(),
                        pos: p,
                        at: j,
                        frame,
                        matte,
                        woven,
                        how,
                        upscaled,
                        lut_in,
                    });
                }
            }
        }
        let r = self.open[s]
            .reversed
            .iter()
            .find(|r| made(r))
            .expect("just made");
        let (frame, woven) = (frame_ref(&r.frame)?, r.woven.as_ref().map(weave_ref));
        let (how, upscaled, lut_in) = (r.how, r.upscaled, r.lut_in);
        let matte = r.matte.as_ref().map(Matte::again).transpose()?;
        let src = &mut self.open[s];
        src.matte = matte;
        src.woven = woven.transpose()?;
        src.how = how;
        src.upscaled = upscaled;
        src.lut_in = lut_in;
        Ok(frame)
    }

    fn reversed_frames(&self, s: usize, colors: bool) -> i64 {
        let (w, h) = match self.open[s].current.as_ref().filter(|_| !colors) {
            Some((f, _)) => (f.width(), f.height()),
            None => (self.maker.out().0, self.maker.out().1),
        };
        let bytes = (w as usize * h as usize * 3).max(1);
        ((REVERSED_BYTES / bytes) as i64).clamp(1, REVERSED_MOST)
    }

    fn frame_at(
        &mut self,
        i: usize,
        s: usize,
        pos: i64,
        layer: &VideoPiece,
    ) -> Result<frame::Video> {
        let src = &mut self.open[s];
        let changed = src.advance(src.clock.target(pos))?;
        self.shown(i, s, layer, changed)
    }

    fn retimed_frame(
        &mut self,
        i: usize,
        s: usize,
        layer: &VideoPiece,
        k: i64,
        placed: &[Placed],
    ) -> Result<frame::Video> {
        let VideoPiece::Source {
            retime,
            upscale,
            alpha_mode,
            ..
        } = layer
        else {
            return self.source_frame(i, s, layer, k);
        };
        let at = self.exact_at(s, layer, k);
        let src = &mut self.open[s];
        let mut changed = src.advance(at)?;
        let later = src.current.as_ref().is_some_and(|(_, t)| *t > at + 1e-6);
        if later && src.prev.is_none() {
            src.seek((at - 1.0).max(0.0))?;
            src.advance(at)?;
            changed = true;
        }
        let weight = match (&src.prev, &src.current) {
            (Some((_, tp)), Some((_, tc))) if *tc > at + 1e-6 && *tp <= at && tc > tp => {
                Some((at - tp) / (tc - tp))
            }
            _ => None,
        };
        let colors = self.colors && !placed.is_empty();
        let Some(weight) = weight.filter(|w| *w > 1e-6) else {
            return match colors {
                true => self.colors_frame(i, s, layer, placed),
                false => self.shown(i, s, layer, changed),
            };
        };
        let (w, h) = self.made_size();
        let reading = self.open[s].pictures.reading(self.maker.reading());
        let scaled = self.scaled_pair(s, layer, reading)?;
        let kernel = crate::screen::kernel((!upscale.is_off()).then_some(upscale.sharpness));
        let form = (crate::screen::held::Depth::Float, self.timeline);
        let start = Instant::now();
        let src = &mut self.open[s];
        let rotation = src.reader.rotation();
        let (cur, _) = src.current.as_ref().expect("a frame");
        let has_alpha = !colors && super::normalize::has_alpha(crate::hw::sw_format(cur));
        let upscaled = upscale.ai().then(|| Upscaled {
            upscaler: upscale.upscaler,
            sizes: scaled
                .as_ref()
                .map(|(_, b, _)| [(cur.width(), cur.height()), (b.width(), b.height())]),
        });
        let (fit, measured, aim) = match &scaled {
            Some((_, b, aim)) => (Fit::of(b, 0), between_size(b, 0, *aim), *aim),
            None => (
                Fit::of(cur, rotation),
                between_size(cur, rotation, (w, h)),
                (w, h),
            ),
        };
        let look = match (colors, placed.is_empty()) {
            (true, _) => Some(Look::whole(placed, (w, h), kernel, form)),
            (false, true) => Some(Look::fitted(fitted_size(fit, aim), kernel, form)),
            (false, false) => placed_look(placed, fit, (w, h), (kernel, form)),
        };
        let Some(look) = look else {
            return self.shown(i, s, layer, changed);
        };
        let look = look.with_fonts(self.fonts.clone());
        let look = match has_alpha {
            true => look.with_alpha(*alpha_mode, false),
            false => look,
        };
        let ai = scaled.as_ref().map(|_| upscale.upscaler);
        let look = look.with_lut(src.lut_on_drawing(ai, self.timeline));
        let size = look.size;
        let alpha = has_alpha && *alpha_mode != AlphaMode::None;
        let matte_look = alpha.then(|| look.clone().with_lut(None).with_alpha(*alpha_mode, true));
        let look = match (&scaled, alpha) {
            (Some(_), true) => look.matted(),
            _ => look,
        };
        let enlarged = |src: &mut Source, f: &frame::Video, prev: bool| match look.matted {
            true => {
                let kernel = crate::screen::kernel(None);
                let alpha = Look::rounded((f.width(), f.height()), kernel, form)
                    .with_alpha(*alpha_mode, true);
                src.matted_from((f, prev), (&look, &alpha), reading)
            }
            false => src.rgb_from((f, (None, None)), 0, &look, reading),
        };
        let (a, b) = match &scaled {
            Some((a, b, _)) => (enlarged(src, a, true)?, enlarged(src, b, false)?),
            None => (
                src.rgb_of(true, &look, reading)?,
                src.rgb_of(false, &look, reading)?,
            ),
        };
        let mattes = match &matte_look {
            Some(m) => Some((
                src.rgb_of(true, m, reading)?,
                src.rgb_of(false, m, reading)?,
            )),
            None => None,
        };
        let pts = |f: &Option<(frame::Video, f64)>| f.as_ref().and_then(|(f, _)| f.pts());
        let (pa, pb) = (pts(&src.prev), pts(&src.current));
        let indexes = [src.index_of(&src.prev), src.index_of(&src.current)];
        let key = (
            src.reader.path().to_path_buf(),
            src.look_id(&look),
            pa.unwrap_or(0),
            pb.unwrap_or(0),
        );
        let clock = Instant::now();
        let converted = clock - start;
        let cut = src.cut(measured, reading)?;
        let matte = match &mattes {
            None => None,
            Some((a, b)) if cut => Some(frame_ref(if weight < 0.5 { a } else { b })?),
            Some((a, b)) => {
                let by = match *retime {
                    Retime::Macos => Retime::FrameBlend,
                    other => other,
                };
                let made = crate::interpolate::matte_between(by, &key, a, b, size, weight)?;
                Some(made_picture(made, size, pb, form_of(a))?)
            }
        };
        let (big, how) = if cut {
            crate::debug!(
                "interpolate",
                "{}: a cut between the frames at {weight:.3}",
                crate::interpolate::name(*retime)
            );
            crate::interpolate::kept_at_cut(*retime, size, weight);
            let mut picture = frame_ref(if weight < 0.5 { &a } else { &b })?;
            picture.set_pts(pb);
            let nearer = Made::Nearer {
                retime: *retime,
                frame: indexes[usize::from(weight >= 0.5)],
                at: weight,
            };
            (picture, nearer)
        } else {
            let made = crate::interpolate::between(*retime, &key, &a, &b, size, weight)?;
            let made = made_picture(made, size, pb, form_of(&a))?;
            let took = clock.elapsed();
            crate::debug!(
                "interpolate",
                "{}: {}x{} at {weight:.3} in {:.1} ms",
                crate::interpolate::name(*retime),
                size.0,
                size.1,
                took.as_secs_f64() * 1e3
            );
            (
                made,
                Made::Between {
                    retime: *retime,
                    frames: indexes,
                    at: weight,
                    took,
                },
            )
        };
        let between = clock.elapsed();
        let src = &mut self.open[s];
        let made = self
            .maker
            .make_layer(i, &mut src.fitting, &big, src.reader.path(), reading)?;
        src.normalized = None;
        src.woven = None;
        src.upright = true;
        src.lut_in = true;
        src.how = how;
        src.upscaled = upscaled;
        src.matte = matte.map(|m| Matte::of(m, *alpha_mode, false));
        src.sampling = match look.placed.is_empty() || colors {
            true => Sampling::Own,
            false => {
                let (fw, fh) = (f64::from(w), f64::from(h));
                let (x, y) = look.origin;
                Sampling::Placed {
                    fit,
                    part: [
                        f64::from(x) / fw,
                        f64::from(y) / fh,
                        f64::from(size.0) / fw,
                        f64::from(size.1) / fh,
                    ],
                    placed: look.placed.into(),
                }
            }
        };
        let out = self.finished_layer(s, made)?;
        crate::debug!(
            "interpolate",
            "steps: to RGB in {:.1} ms, made in {:.1} ms, handed on in {:.1} ms",
            converted.as_secs_f64() * 1e3,
            between.as_secs_f64() * 1e3,
            (clock.elapsed() - between).as_secs_f64() * 1e3
        );
        Ok(out)
    }

    fn colors_frame(
        &mut self,
        i: usize,
        s: usize,
        layer: &VideoPiece,
        placed: &[Placed],
    ) -> Result<frame::Video> {
        let upscale = match layer {
            VideoPiece::Source { upscale, .. } => *upscale,
            _ => Upscale::default(),
        };
        let (w, h, _) = self.maker.out();
        let kernel = crate::screen::kernel((!upscale.is_off()).then_some(upscale.sharpness));
        let look = Look::whole(
            placed,
            (w, h),
            kernel,
            (crate::screen::held::Depth::Float, self.timeline),
        )
        .with_fonts(self.fonts.clone());
        let aim = self.aim(s, placed, upscale);
        let timeline = self.timeline;
        let src = &mut self.open[s];
        let reading = src.pictures.reading(self.maker.reading());
        let big = match upscale.ai() {
            true => src.ai_picture(false, aim, reading, (upscale.upscaler, timeline))?,
            false => None,
        };
        let ai = big.as_ref().map(|_| upscale.upscaler);
        let look = look.with_lut(src.lut_on_drawing(ai, timeline));
        let rgb = match &big {
            Some(b) => src.rgb_from((b, (None, None)), 0, &look, reading)?,
            None => src.rgb_of(false, &look, reading)?,
        };
        let made = self
            .maker
            .make_layer(i, &mut src.fitting, &rgb, src.reader.path(), reading)?;
        let current = src.current.as_ref().map(|(f, _)| (f.width(), f.height()));
        src.normalized = None;
        src.woven = None;
        src.upright = true;
        src.matte = None;
        src.lut_in = true;
        src.sampling = Sampling::Own;
        src.how = src.shown_as_is();
        src.upscaled = upscale.ai().then(|| Upscaled {
            upscaler: upscale.upscaler,
            sizes: big
                .as_ref()
                .zip(current)
                .map(|(b, c)| [c, (b.width(), b.height())]),
        });
        if big.is_some() {
            src.note_upscaled(upscale);
        }
        self.finished_layer(s, made)
    }

    fn side_of(&self, piece: &VideoPiece, i: usize) -> Option<Side> {
        let layer = piece.layers().get(i)?.0;
        let k = (self.k - 1).max(0);
        match layer {
            VideoPiece::Source { .. } => self.reading.get(i).copied().flatten().map(Side::File),
            VideoPiece::Generated { picture, .. } => picture.at(k).map(Side::Made),
            VideoPiece::Flat {
                pieces,
                timeline_grade,
                grade_from,
                grade_pace,
                ..
            } => {
                let mut hash = std::hash::DefaultHasher::new();
                format!("{pieces:?}|{timeline_grade:?}|{grade_from}|{grade_pace:?}")
                    .hash(&mut hash);
                Some(Side::Flat(hash.finish(), layer.position(k)))
            }
            _ => None,
        }
    }

    fn flat_picture(
        &mut self,
        pieces: &std::sync::Arc<[VideoPiece]>,
        grade: Option<(&Grade, i64, &Pace)>,
        at: i64,
    ) -> Result<frame::Video> {
        let (w, h) = self.made_size();
        let mut hash = std::hash::DefaultHasher::new();
        (std::sync::Arc::as_ptr(pieces).cast::<()>() as usize).hash(&mut hash);
        if let Some((g, from, pace)) = grade {
            format!("{g:?}|{from}|{pace:?}").hash(&mut hash);
        }
        let key = (hash.finish(), (w, h));
        if self.flats.peek(&key).is_some_and(|f| !f.on_offscreen()) {
            self.flats.remove(&key);
        }
        if !self.flats.contains(&key) {
            let pixel = format::Pixel::GBRAPF32LE;
            let mut reader = VideoFrames::new(pieces, self.fps, w, h, pixel, self.timeline)
                .writing_alpha(Some(AlphaOut::Premultiplied))
                .with_resize_filter(self.resize_filter)
                .with_fonts(&self.fonts);
            if let Some((g, from, pace)) = grade {
                reader = reader
                    .with_timeline_grade(Some(g))
                    .grading_from(from)
                    .grading_pace(pace.clone());
            }
            reader.timeline = self.timeline;
            reader.decoder = self.decoder.clone();
            self.flats.insert(key, FlatSide::new(pieces, reader));
        }
        let colors = self.timeline;
        self.flats
            .get_mut(&key)
            .expect("just set")
            .frame(at, colors)
    }

    fn matte_picture(
        &mut self,
        (pieces, alpha): (&std::sync::Arc<[VideoPiece]>, bool),
        rate: Rational,
        at: i64,
    ) -> Result<frame::Video> {
        let (w, h) = self.made_size();
        let mut hash = std::hash::DefaultHasher::new();
        format!("{pieces:?}|{rate:?}|{alpha}").hash(&mut hash);
        let key = (hash.finish(), (w, h));
        if self.mattes.peek(&key).is_some_and(|f| !f.on_offscreen()) {
            self.mattes.remove(&key);
        }
        if !self.mattes.contains(&key) {
            let pixel = format::Pixel::RGBAF32LE;
            let mut reader = VideoFrames::new(pieces, rate, w, h, pixel, self.timeline)
                .writing_alpha(alpha.then_some(AlphaOut::Premultiplied))
                .encode_on((!alpha).then_some(Handoff::Held))
                .with_resize_filter(self.resize_filter)
                .with_fonts(&self.fonts);
            reader.decoder = self.decoder.clone();
            self.mattes.insert(key, FlatSide::new(pieces, reader));
        }
        let colors = self.timeline;
        self.mattes
            .get_mut(&key)
            .expect("just set")
            .frame(at, colors)
    }

    fn matte_frames(&mut self, at: &[Placed]) -> Result<Vec<MatteFrame>> {
        let Some(own) = at.first().filter(|o| !o.mattes.is_empty()) else {
            return Ok(Vec::new());
        };
        let source = own.clock.file(own.source);
        let mut out = Vec::new();
        for m in &own.mattes {
            let Some(f) = m.frame_at(source) else {
                continue;
            };
            let sides = std::iter::once((&m.pieces, false));
            for (pieces, alpha) in sides.chain(m.alpha.as_ref().map(|a| (a, true))) {
                out.push(MatteFrame {
                    media: m.media.clone(),
                    timing: m.timing,
                    alpha,
                    frame: self.matte_picture((pieces, alpha), m.rate, f)?,
                });
            }
        }
        Ok(out)
    }

    fn flat_of(&mut self, piece: &VideoPiece, j: usize) -> Result<Option<frame::Video>> {
        let Some(layer) = piece.layers().get(j).map(|l| l.0) else {
            return Ok(None);
        };
        let VideoPiece::Flat {
            pieces,
            timeline_grade,
            grade_from,
            grade_pace,
            ..
        } = layer
        else {
            return Ok(None);
        };
        let k = (self.k - 1).max(0);
        let grade = timeline_grade
            .as_deref()
            .map(|g| (g, *grade_from, grade_pace));
        self.flat_picture(pieces, grade, layer.position(k))
            .map(Some)
    }

    fn smooth_frame(
        &mut self,
        piece: &VideoPiece,
        i: usize,
        smooth: &Smooth,
        t: f64,
    ) -> Result<Option<(frame::Video, Option<frame::Video>, Duration)>> {
        let side_of = |j: usize| self.side_of(piece, j);
        let (Some(sa), Some(sb)) = (i.checked_sub(1).and_then(side_of), side_of(i)) else {
            return Ok(None);
        };
        let no_frame = |side: Side| match side {
            Side::File(s) => self.open[s].current.is_none(),
            Side::Made(_) | Side::Flat(..) => false,
        };
        if no_frame(sa) || no_frame(sb) {
            return Ok(None);
        }
        let (fa, fb) = (self.flat_of(piece, i - 1)?, self.flat_of(piece, i)?);
        let retime = smooth.retime;
        if self.smoother.as_ref().is_none_or(|(r, _)| *r != retime) {
            self.smoother = crate::interpolate::User::of(retime).map(|u| (retime, u));
        }
        let (w, h) = self.made_size();
        let size = (w, h);
        let look = Look::fitted(
            size,
            crate::screen::kernel(None),
            (crate::screen::held::Depth::Float, self.timeline),
        );
        let made_reading = self.maker.reading();
        let colors = self.timeline;
        let drawn_flat = look.clone().with_alpha(AlphaMode::Premultiplied, false);
        let mut picture =
            |side: Side, flat: Option<&frame::Video>| -> Result<(frame::Video, Option<i64>, u64)> {
                let s = match side {
                    Side::File(s) => s,
                    Side::Made(pattern) => {
                        let made = self.color_sides.picture(pattern, colors, &look)?;
                        return Ok((made, None, 0));
                    }
                    Side::Flat(_, at) => {
                        let f = flat.expect("made above");
                        return Ok((self.color_sides.flat(f, &drawn_flat)?, Some(at), 0));
                    }
                };
                let src = &mut self.open[s];
                let reading = src.pictures.reading(made_reading);
                let rotation = src.reader.rotation();
                let f = frame_ref(&src.current.as_ref().expect("a frame").0)?;
                let look = look.clone().with_lut(src.lut.clone());
                let made = src.rgb_from((&f, (None, None)), rotation, &look, reading)?;
                Ok((made, f.pts(), src.look_id(&look)))
            };
        let (a, pa, la) = picture(sa, fa.as_ref())?;
        let (b, pb, lb) = picture(sb, fb.as_ref())?;
        let path_of = |side: Side| match side {
            Side::File(s) => self.open[s].reader.path(),
            Side::Made(_) | Side::Flat(..) => Path::new(""),
        };
        let mut pair = std::hash::DefaultHasher::new();
        (path_of(sb), pb, la, lb, size, sa, sb).hash(&mut pair);
        let at = 2 * pa.unwrap_or(0);
        let key = (path_of(sa).to_path_buf(), pair.finish(), at, at + 1);
        let clock = Instant::now();
        let made = crate::interpolate::between(retime, &key, &a, &b, size, t)?;
        let big = made_picture(made, size, pb, form_of(&a))?;
        let matte = match smooth.clear {
            true => {
                let through = look.clone().with_alpha(AlphaMode::Premultiplied, true);
                let sides = &mut self.color_sides;
                let mut alpha = |flat: Option<&frame::Video>| match flat {
                    Some(f) => sides.flat(f, &through),
                    None => sides.picture(Pattern::SolidColor([255; 3]), TimelineSpace::Sdr, &look),
                };
                let (ma, mb) = (alpha(fa.as_ref())?, alpha(fb.as_ref())?);
                let by = Retime::FrameBlend;
                let mixed = crate::interpolate::matte_between(by, &key, &ma, &mb, size, t)?;
                Some(made_picture(mixed, size, pb, form_of(&ma))?)
            }
            false => None,
        };
        let took = clock.elapsed();
        crate::debug!(
            "interpolate",
            "smooth cut: {}: {w}x{h} at {t:.3} in {:.1} ms",
            crate::interpolate::name(retime),
            took.as_secs_f64() * 1e3
        );
        let finished = match sb {
            Side::File(s) => {
                let src = &mut self.open[s];
                let reading = src.pictures.reading(made_reading);
                let made =
                    self.maker
                        .make_layer(i, &mut src.fitting, &big, src.reader.path(), reading)?;
                src.normalized = None;
                self.finished_layer(s, made)?
            }
            Side::Made(_) | Side::Flat(..) => {
                let mut made = self.maker.make_layer(
                    i,
                    &mut self.color_sides.fitting,
                    &big,
                    Path::new(""),
                    Reading::Frames,
                )?;
                crate::hdr::strip(&mut made);
                self.black_metadata(&mut made)?;
                made
            }
        };
        Ok(Some((finished, matte, took)))
    }

    fn shown(
        &mut self,
        i: usize,
        s: usize,
        layer: &VideoPiece,
        changed: bool,
    ) -> Result<frame::Video> {
        let (placed, upscale, alpha_mode) = match layer {
            VideoPiece::Source {
                placed,
                upscale,
                alpha_mode,
                ..
            } => (placed.as_slice(), *upscale, *alpha_mode),
            _ => (&[][..], Upscale::default(), AlphaMode::None),
        };
        let aim = self.aim(s, placed, upscale);
        let timeline = self.timeline;
        let src = &mut self.open[s];
        if changed || src.normalized.is_none() {
            let reading = src.pictures.reading(self.maker.reading());
            let big = if upscale.ai() {
                src.ai_picture(false, aim, reading, (upscale.upscaler, timeline))?
            } else {
                None
            };
            let frame = frame_ref(&src.current.as_ref().expect("have a frame").0)?;
            let woven = crate::decode::FrameProps::of(&frame)
                .top_field_first
                .is_some();
            src.matte = match &big {
                Some(b)
                    if alpha_mode != AlphaMode::None
                        && super::normalize::has_alpha(crate::hw::sw_format(&frame)) =>
                {
                    let rotation = src.reader.rotation();
                    let kernel = crate::screen::kernel(None);
                    let form = (crate::screen::held::Depth::Sixteen, timeline);
                    let look = Look::rounded((b.width(), b.height()), kernel, form)
                        .with_alpha(alpha_mode, true);
                    let around = (&frame, (None, None));
                    let made = src.rgb_from(around, rotation, &look, reading)?;
                    Some(Matte::of(made, alpha_mode, true))
                }
                _ => None,
            };
            let clock = Instant::now();
            src.woven = None;
            let made = match &big {
                Some(big) => {
                    self.maker
                        .make_layer(i, &mut src.fitting, big, src.reader.path(), reading)?
                }
                None if woven => {
                    let before = src.before.as_ref().map(frame_ref).transpose()?;
                    let after = src.peek()?;
                    let around = (before.as_ref(), &frame, after.as_ref());
                    src.woven = src.weave(&mut self.maker, (i, reading), around)?;
                    src.made_once(&mut self.maker, (i, reading), &frame)?
                }
                None => self.maker.make_layer(
                    i,
                    &mut src.fitting,
                    &frame,
                    src.reader.path(),
                    reading,
                )?,
            };
            if big.is_some() {
                crate::debug!(
                    "ai",
                    "{}: fitted in {:.1} ms",
                    crate::upscale::name(upscale.upscaler),
                    clock.elapsed().as_secs_f64() * 1e3
                );
            }
            src.normalized = Some(made);
            src.upright = big.is_some();
            src.lut_in = big.is_some()
                && src
                    .lut_on_drawing(Some(upscale.upscaler), timeline)
                    .is_none();
            src.sampling = Sampling::Own;
            src.upscaled = upscale.ai().then(|| Upscaled {
                upscaler: upscale.upscaler,
                sizes: big
                    .as_ref()
                    .map(|b| [(frame.width(), frame.height()), (b.width(), b.height())]),
            });
            if big.is_some() {
                src.note_upscaled(upscale);
            }
        }
        src.how = src.shown_as_is();
        let picture = frame_ref(src.normalized.as_ref().expect("normalized"))?;
        self.finished_layer(s, picture)
    }

    fn note_classic(&mut self, s: usize, placed: &[Placed], upscale: Upscale) {
        if !upscale.on || upscale.ai() {
            return;
        }
        let aim = self.aim(s, placed, upscale);
        let src = &mut self.open[s];
        let rotation = src.reader.rotation();
        let shape = src.current.as_ref().map(|(f, _)| shape_of(f, rotation));
        if shape.is_some_and(|shape| enlarged(shape, aim, upscale.upscaler).is_some()) {
            src.note_upscaled(upscale);
        }
    }

    fn aim(&self, s: usize, placed: &[Placed], upscale: Upscale) -> (u32, u32) {
        let (w, h) = self.made_size();
        let src = &self.open[s];
        match (placed.is_empty(), &src.current) {
            (false, Some((frame, _))) => {
                let sar = frame.aspect_ratio();
                let source = (
                    frame.width(),
                    frame.height(),
                    (sar.numerator(), sar.denominator()),
                );
                layer_size((w, h), source, src.reader.rotation(), placed, upscale)
            }
            _ => (w, h),
        }
    }

    fn scaled_pair(
        &mut self,
        s: usize,
        layer: &VideoPiece,
        reading: Reading,
    ) -> Result<Option<ScaledPair>> {
        let VideoPiece::Source {
            placed, upscale, ..
        } = layer
        else {
            return Ok(None);
        };
        if !upscale.ai() {
            return Ok(None);
        }
        let aim = self.aim(s, placed, *upscale);
        let src = &mut self.open[s];
        let ai = (upscale.upscaler, self.timeline);
        let Some(a) = src.ai_picture(true, aim, reading, ai)? else {
            return Ok(None);
        };
        let Some(b) = src.ai_picture(false, aim, reading, ai)? else {
            return Ok(None);
        };
        src.note_upscaled(*upscale);
        Ok(Some((a, b, aim)))
    }

    fn finished_layer(&mut self, s: usize, mut out: frame::Video) -> Result<frame::Video> {
        let src = &mut self.open[s];
        crate::hdr::strip(&mut out);
        let mut dynamic = self.dynamic;
        if dynamic.dolby_vision
            && src
                .current
                .as_ref()
                .and_then(|(f, _)| crate::color::hdr_of(f))
                != self.out.1.hdr()
        {
            dynamic.dolby_vision = false;
        }
        if dynamic != crate::hdr::Dynamic::default() {
            crate::hdr::copy_dynamic(&src.dynamic, &mut out, dynamic)?;
        }
        if self.dynamic.hdr10plus
            && !crate::hdr::has_hdr10plus(&out)
            && let Some(l) = src.light.or_else(|| {
                self.light
                    .get(src.reader.path())
                    .and_then(|a| a.at(src.current.as_ref().expect("have a frame").1))
                    .copied()
            })
        {
            l.hdr10plus().attach(&mut out)?;
        }
        Ok(out)
    }
}

fn shown_dolby_vision(
    layers: &[Layer],
    dynamic: crate::hdr::Dynamic,
) -> Result<Option<frame::Video>> {
    let shown = heaviest(layers);
    dynamic
        .dolby_vision
        .then(|| {
            layers[shown]
                .frame
                .as_ref()
                .filter(|f| crate::dovi::has_dolby_vision(f))
                .map(dolby_vision)
        })
        .flatten()
        .transpose()
}

fn dolby_vision(f: &frame::Video) -> Result<frame::Video> {
    let mut dv = frame::Video::empty();
    let only = crate::hdr::Dynamic {
        hdr10plus: false,
        dolby_vision: true,
    };
    crate::hdr::copy_dynamic(f, &mut dv, only)?;
    Ok(dv)
}

fn filled(color: [u8; 3], (w, h): (u32, u32)) -> frame::Video {
    let mut f = frame::Video::new(format::Pixel::RGB24, w, h);
    let stride = f.stride(0);
    let row = color.repeat(w as usize);
    for line in f.data_mut(0).chunks_mut(stride) {
        let n = row.len().min(line.len());
        line[..n].copy_from_slice(&row[..n]);
    }
    crate::color::tag_frame(&mut f, TimelineSpace::Sdr);
    f
}

fn filled_generator(pattern: Pattern, (w, h): (u32, u32), colors: TimelineSpace) -> frame::Video {
    if let (Pattern::SolidColor(color), TimelineSpace::Sdr) = (pattern, colors) {
        return filled(color, (w, h));
    }
    let mut f = frame::Video::new(format::Pixel::RGBAF32LE, w, h);
    let stride = f.stride(0);
    vidcut_core::generators::draw(pattern, (w, h), colors, f.data_mut(0), stride);
    if pattern == Pattern::Offline {
        let (size, at) = vidcut_core::slate::text((w, h));
        if let Some(text) = crate::burn::line_coverage(vidcut_core::slate::TEXT, size, at) {
            vidcut_core::slate::put_text(&text, (w, h), colors, f.data_mut(0), stride);
        }
    }
    crate::screen::held::tag(&mut f, colors);
    f
}

pub(crate) fn fill_black(f: &mut frame::Video) -> Result<()> {
    let desc = f
        .format()
        .descriptor()
        .ok_or_else(|| Error::Invalid("unknown pixel format".into()))?;
    let (depth, shift, rgb, alpha) = unsafe {
        let d = &*desc.as_ptr();
        let flags = d.flags;
        (
            d.comp[0].depth,
            d.comp[0].shift,
            flags & (ffmpeg::ffi::AV_PIX_FMT_FLAG_RGB as u64) != 0,
            flags & (ffmpeg::ffi::AV_PIX_FMT_FLAG_ALPHA as u64) != 0,
        )
    };
    let planes = f.planes();
    let packed_alpha = alpha && planes == 1;
    for plane in 0..planes {
        let is_alpha = alpha && plane == planes - 1 && planes > 1;
        let v8: u16 = if is_alpha {
            255
        } else if rgb {
            0
        } else if plane == 0 {
            16
        } else {
            128
        };
        let data = f.data_mut(plane);
        if depth > 8 {
            let v = if is_alpha {
                (1 << depth) - 1
            } else {
                v8 << (depth - 8)
            };
            for px in data.as_chunks_mut::<2>().0 {
                *px = (v << shift).to_le_bytes();
            }
        } else {
            data.fill(v8 as u8);
        }
    }
    if packed_alpha {
        // SAFETY: FFmpeg's static descriptor of the format.
        let (step, offset, a_depth) = unsafe {
            let d = &*desc.as_ptr();
            let a = d.comp[usize::from(d.nb_components) - 1];
            (a.step as usize, a.offset as usize, a.depth)
        };
        let (w, h, stride) = (f.width() as usize, f.height() as usize, f.stride(0));
        let data = f.data_mut(0);
        for y in 0..h {
            for x in 0..w {
                let at = y * stride + x * step + offset;
                if a_depth > 8 {
                    data[at..at + 2].copy_from_slice(&u16::MAX.to_le_bytes());
                } else {
                    data[at] = 255;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use vidcut_core::model::{TimelineSpace, Upscaler};

    use super::{fill_black, staying, upscale_form};
    use crate::ffmpeg::{format::Pixel, frame};
    use crate::screen::held::Depth;

    #[test]
    fn ai_fast_upscales_in_the_timeline_colors_in_float() {
        assert_eq!(
            upscale_form(Upscaler::AiFast, TimelineSpace::Pq),
            (Depth::Float, TimelineSpace::Pq)
        );
    }

    #[test]
    fn the_macos_scaler_upscales_in_the_timeline_colors_in_float() {
        assert_eq!(
            upscale_form(Upscaler::Macos, TimelineSpace::Pq),
            (Depth::Float, TimelineSpace::Pq)
        );
    }

    #[test]
    fn ai_slow_upscales_in_the_timeline_colors_in_float() {
        assert_eq!(
            upscale_form(Upscaler::AiSlow, TimelineSpace::Pq),
            (Depth::Float, TimelineSpace::Pq)
        );
        assert_eq!(
            upscale_form(Upscaler::AiSlow, TimelineSpace::Hlg),
            (Depth::Float, TimelineSpace::Hlg)
        );
        assert_eq!(
            upscale_form(Upscaler::AiSlow, TimelineSpace::DaVinciWideGamut),
            (Depth::Float, TimelineSpace::DaVinciWideGamut)
        );
    }

    #[test]
    fn ai_fast_upscales_davinci_wide_gamut_in_float() {
        assert_eq!(
            upscale_form(Upscaler::AiFast, TimelineSpace::DaVinciWideGamut),
            (Depth::Float, TimelineSpace::DaVinciWideGamut)
        );
    }

    const fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn a_file_left_closes_ten_seconds_after() {
        assert_eq!(
            staying(&[(secs(9), false), (secs(10), false)]),
            [true, false]
        );
    }

    #[test]
    fn past_four_files_left_the_oldest_closes() {
        let left = [
            (secs(5), false),
            (secs(1), false),
            (secs(2), false),
            (secs(4), false),
            (secs(3), false),
        ];
        assert_eq!(staying(&left), [false, true, true, true, true]);
    }

    #[test]
    fn two_files_left_a_gpu_decodes_stay() {
        assert_eq!(
            staying(&[
                (secs(3), true),
                (secs(1), true),
                (secs(2), true),
                (secs(4), false)
            ]),
            [false, true, true, true]
        );
    }

    #[test]
    fn packed_rgba_black_is_opaque() {
        let mut f = frame::Video::new(Pixel::RGBA, 4, 4);
        fill_black(&mut f).unwrap();
        assert_eq!(&f.data(0)[..4], [0, 0, 0, 255]);
    }

    #[test]
    fn black_is_video_range_black_in_every_layout() {
        let sample = |pixel, plane| {
            let mut f = frame::Video::new(pixel, 16, 16);
            fill_black(&mut f).unwrap();
            let d = f.data(plane);
            u16::from_le_bytes([d[0], d[1]])
        };
        assert_eq!(sample(Pixel::YUV420P10LE, 0), 64);
        assert_eq!(sample(Pixel::YUV420P10LE, 1), 512);
        assert_eq!(sample(Pixel::P010LE, 0), 64 << 6);
        assert_eq!(sample(Pixel::P010LE, 1), 512 << 6);
        let mut f = frame::Video::new(Pixel::NV12, 16, 16);
        fill_black(&mut f).unwrap();
        assert_eq!((f.data(0)[0], f.data(1)[0]), (16, 128));
    }

    #[test]
    fn set_resize_filter_propagates_and_clears_cached_sub_readers() {
        use super::{FlatSide, VideoFrames};
        use vidcut_core::model::{ResizeFilter, TimelineSpace};
        use vidcut_core::render::VideoPiece;
        use vidcut_core::time::Rational;

        let mut frames = VideoFrames::new(
            &[],
            Rational::new(24, 1).unwrap(),
            64,
            36,
            Pixel::RGBA,
            TimelineSpace::Sdr,
        )
        .with_resize_filter(ResizeFilter::Lanczos);
        assert_eq!(frames.resize_filter, ResizeFilter::Lanczos);
        let pieces: std::sync::Arc<[VideoPiece]> = std::sync::Arc::from([VideoPiece::black(1)]);
        let sub_a = VideoFrames::new(
            &pieces,
            frames.fps,
            64,
            36,
            Pixel::GBRAPF32LE,
            TimelineSpace::Sdr,
        )
        .with_resize_filter(frames.resize_filter);
        let sub_b = VideoFrames::new(
            &pieces,
            frames.fps,
            64,
            36,
            Pixel::RGBAF32LE,
            TimelineSpace::Sdr,
        )
        .with_resize_filter(frames.resize_filter);
        frames
            .flats
            .insert((1, (64, 36)), FlatSide::new(&pieces, sub_a));
        frames
            .mattes
            .insert((2, (64, 36)), FlatSide::new(&pieces, sub_b));
        frames.set_resize_filter(ResizeFilter::Lanczos);
        assert!(frames.flats.contains(&(1, (64, 36))));
        assert!(frames.mattes.contains(&(2, (64, 36))));
        frames.set_resize_filter(ResizeFilter::Box);
        assert_eq!(frames.resize_filter, ResizeFilter::Box);
        assert!(!frames.flats.contains(&(1, (64, 36))));
        assert!(!frames.mattes.contains(&(2, (64, 36))));
    }

    #[test]
    fn ready_picture_samples_keyed_timeline_grade_with_pace() {
        use super::VideoFrames;
        use vidcut_core::model::{Corrector, Grade, GradeKey, GradeKeyKind, TimelineSpace};
        use vidcut_core::render::Pace;
        use vidcut_core::time::Rational;

        let mut grade = Grade::usual([16.0, 16.0]);
        let key = |frame: i64, r: f64| GradeKey {
            frame,
            kind: GradeKeyKind::Dynamic,
            start: 1,
            end: 1,
            values: Corrector {
                gain: [r, 1.0, 1.0, 1.0],
                ..Corrector::default()
            },
            key: Default::default(),
            key_input: Default::default(),
            qualifier: Default::default(),
            mix: Vec::new(),
            edl: false,
        };
        grade.nodes[0].keys = vec![key(0, 1.0), key(10, 2.0)];
        let dummy = std::sync::Arc::new(crate::player::Picture::new(
            frame::Video::new(Pixel::RGBA, 4, 4),
            0,
            None,
            None,
        ));
        let sample_gains = |from: i64, pace: Pace| -> Vec<f64> {
            let mut vf = VideoFrames::new(
                &[],
                Rational::new(24, 1).unwrap(),
                16,
                16,
                Pixel::RGBA,
                TimelineSpace::Sdr,
            )
            .with_timeline_grade(Some(&grade))
            .grading_from(from)
            .grading_pace(pace);
            (0..4)
                .map(|_| {
                    let ready = vf.ready_picture(dummy.clone(), None, None);
                    let g = ready.timeline_grade.unwrap().corrector(1).unwrap().gain[0];
                    (g * 100.0).round() / 100.0
                })
                .collect()
        };
        assert_eq!(sample_gains(0, Pace::of(2.0, 0)), vec![1.0, 1.2, 1.4, 1.6]);
        assert_eq!(
            sample_gains(10, Pace::of(-1.0, 0)),
            vec![2.0, 1.9, 1.8, 1.7]
        );
        assert_eq!(sample_gains(5, Pace::of(0.0, 0)), vec![1.5, 1.5, 1.5, 1.5]);
    }

    #[test]
    fn shown_dolby_vision_ignores_covered_layer_when_top_has_no_dv() {
        use super::{Layer, Sampling, frame_ref, shown_dolby_vision};
        use crate::player::AlphaUse;
        use vidcut_core::model::{AlphaMode, Hdr};

        let make_layer = |frame: Option<frame::Video>, weight: Option<u32>| Layer {
            frame,
            weight,
            rotation: 0,
            sampling: Sampling::Own,
            decoder: None,
            decoding: None,
            went: None,
            share: 1.0,
            woven: None,
            second: false,
            lut: None,
            origin: None,
            alpha_mode: AlphaMode::Straight,
            alpha_use: AlphaUse::Shown,
            matte: None,
            mattes: Vec::new(),
        };
        let mut under = frame::Video::new(Pixel::YUV420P10LE, 8, 8);
        crate::dovi::synthesize(
            &mut under,
            crate::light::FrameLight::default(),
            Hdr::Pq,
            None,
        )
        .unwrap();
        let dv_on = crate::hdr::Dynamic {
            hdr10plus: false,
            dolby_vision: true,
        };
        let with_none_top = vec![
            make_layer(Some(frame_ref(&under).unwrap()), None),
            make_layer(None, None),
        ];
        assert!(shown_dolby_vision(&with_none_top, dv_on).unwrap().is_none());

        let gen_top = frame::Video::new(Pixel::RGBAF32LE, 8, 8);
        let with_gen_top = vec![
            make_layer(Some(frame_ref(&under).unwrap()), None),
            make_layer(Some(gen_top), None),
        ];
        assert!(shown_dolby_vision(&with_gen_top, dv_on).unwrap().is_none());

        let with_hidden_top = vec![make_layer(Some(under), None), make_layer(None, Some(0))];
        let kept = shown_dolby_vision(&with_hidden_top, dv_on)
            .unwrap()
            .expect("dv from visible source");
        assert!(crate::dovi::has_dolby_vision(&kept));
    }
}
