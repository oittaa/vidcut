use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use vidcut_project::model::{AlphaMode, Retime, Upscaler};

use crate::card::Pixels;
use crate::color::{Colors, colors_of};
use crate::error::Result;
use crate::ffmpeg::frame;
use vidcut_project::export::notes::Decoding;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decoder {
    Cpu,
    Gpu(crate::hw::Kind),
}

impl Decoder {
    pub fn name(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Gpu(kind) => kind.name(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub size: (u32, u32),
    pub sar: (i32, i32),
    pub rotation: u16,
}

impl Fit {
    pub fn of(f: &frame::Video, rotation: u16) -> Self {
        let sar = f.aspect_ratio();
        Self {
            size: (f.width(), f.height()),
            sar: (sar.numerator(), sar.denominator()),
            rotation,
        }
    }

    pub fn placement(&self, frame: (u32, u32)) -> [f64; 4] {
        vidcut_project::place::fitted(self.size, self.sar, self.rotation, frame)
    }

    pub fn pixels(&self) -> (f64, f64) {
        vidcut_project::place::upright_pixels(self.size, self.rotation)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Sampling {
    #[default]
    Own,
    Rounded,
    Colors {
        frame: (u32, u32),
        origin: (u32, u32),
    },
    Placed {
        fit: Fit,
        part: [f64; 4],
        placed: Arc<[vidcut_plan::render::Placed]>,
    },
    Within(Arc<vidcut_plan::render::Placed>),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum AlphaUse {
    #[default]
    Shown,
    Multiplied,
    Matte,
    TakenOut,
}

pub struct Picture {
    pixels: Arc<Pixels>,
    rotation: u16,
    decoder: Option<Decoder>,
    over: Vec<Over>,
    sampling: Sampling,
    woven: Option<Woven>,
    origin: Option<Origin>,
    alpha_mode: AlphaMode,
    alpha_use: AlphaUse,
    matte: Option<Arc<Pixels>>,
    lut: Option<super::Lut>,
    mattes: Vec<Matted>,
}

#[derive(Clone)]
pub(crate) struct Matted {
    pub(crate) media: String,
    pub(crate) timing: vidcut_project::model::MatteTiming,
    pub(crate) alpha: bool,
    pub(crate) picture: Arc<Picture>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Made {
    Solid([u8; 3]),
    Generated,
    Still,
    Source(Option<i64>),
    Between {
        retime: Retime,
        frames: [Option<i64>; 2],
        at: f64,
        took: Duration,
    },
    Nearer {
        retime: Retime,
        frame: Option<i64>,
        at: f64,
    },
    Smooth {
        retime: Retime,
        at: f64,
        took: Duration,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Upscaled {
    pub upscaler: Upscaler,
    pub sizes: Option<[(u32, u32); 2]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Origin {
    pub made: Made,
    pub upscaled: Option<Upscaled>,
    pub when: Instant,
    pub took: Duration,
    pub cached: Option<Arc<Cached>>,
}

pub type Making = (Made, Option<Upscaled>);

#[derive(Debug, Clone, PartialEq)]
pub struct Cached {
    pub written: u64,
    pub layers: Vec<Option<Making>>,
}

#[derive(Clone)]
pub struct Woven {
    pub top_first: bool,
    pub second: bool,
    pub before: Option<Arc<Picture>>,
    pub after: Option<Arc<Picture>>,
}

impl Woven {
    fn pictures(&self) -> impl Iterator<Item = &Arc<Picture>> {
        self.before.iter().chain(&self.after)
    }
}

#[derive(Clone)]
pub struct Over {
    pub picture: Arc<Picture>,
    pub weight: u32,
}

impl Over {
    pub fn level(&self) -> f32 {
        (f64::from(self.weight) / f64::from(vidcut_plan::render::WHOLE)) as f32
    }
}

impl std::ops::Deref for Picture {
    type Target = Pixels;

    fn deref(&self) -> &Pixels {
        &self.pixels
    }
}

impl Picture {
    pub(crate) fn new(
        frame: frame::Video,
        rotation: u16,
        decoder: Option<Decoder>,
        decoding: Option<Arc<Decoding>>,
    ) -> Self {
        Self::with_pixels(Pixels::new(frame, decoding), rotation, decoder)
    }

    fn with_pixels(pixels: Pixels, rotation: u16, decoder: Option<Decoder>) -> Self {
        Self {
            pixels: Arc::new(pixels),
            rotation,
            decoder,
            over: Vec::new(),
            sampling: Sampling::Own,
            woven: None,
            origin: None,
            alpha_mode: AlphaMode::Straight,
            alpha_use: AlphaUse::Shown,
            matte: None,
            lut: None,
            mattes: Vec::new(),
        }
    }

    pub(crate) fn with_alpha_mode(mut self, mode: AlphaMode) -> Self {
        self.alpha_mode = mode;
        self
    }

    pub fn alpha_mode(&self) -> AlphaMode {
        self.alpha_mode
    }

    pub(crate) fn with_alpha_use(mut self, alpha_use: AlphaUse) -> Self {
        self.alpha_use = alpha_use;
        self
    }

    pub(crate) fn alpha_use(&self) -> AlphaUse {
        self.alpha_use
    }

    pub(crate) fn with_matte(mut self, matte: Option<frame::Video>) -> Self {
        self.matte = matte.map(|m| Arc::new(Pixels::new(m, None)));
        self
    }

    pub(crate) fn matte(&self) -> Option<&Arc<Pixels>> {
        self.matte.as_ref()
    }

    pub(crate) fn with_mattes(mut self, mattes: Vec<Matted>) -> Self {
        self.mattes = mattes;
        self
    }

    pub(crate) fn mattes(&self) -> &[Matted] {
        &self.mattes
    }

    pub(crate) fn with_lut(mut self, lut: Option<super::Lut>) -> Self {
        self.lut = lut;
        self
    }

    pub(crate) fn lut(&self) -> Option<&super::Lut> {
        self.lut.as_ref()
    }

    pub(crate) fn with_origin(mut self, origin: Option<Origin>) -> Self {
        self.origin = origin;
        self
    }

    pub fn origin(&self) -> Option<&Origin> {
        self.origin.as_ref()
    }

    pub fn took(&self) -> Duration {
        std::iter::once(self.origin())
            .chain(self.over.iter().map(|o| o.picture.origin()))
            .flatten()
            .map(|o| o.took)
            .sum()
    }

    pub(crate) fn with_woven(mut self, woven: Woven) -> Self {
        self.woven = Some(woven);
        self
    }

    pub fn woven(&self) -> Option<&Woven> {
        self.woven.as_ref()
    }

    fn uses(&self) -> impl Iterator<Item = &Arc<Picture>> {
        self.over
            .iter()
            .map(|o| &o.picture)
            .chain(self.woven.iter().flat_map(Woven::pictures))
            .chain(self.mattes.iter().map(|m| &m.picture))
    }

    pub(crate) fn with_over(mut self, over: Vec<Over>) -> Self {
        self.over = over;
        self
    }

    pub(crate) fn with_sampling(mut self, sampling: Sampling) -> Self {
        self.sampling = sampling;
        self
    }

    pub fn sampling(&self) -> &Sampling {
        &self.sampling
    }

    pub fn over(&self) -> &[Over] {
        &self.over
    }

    pub fn decoder(&self) -> Option<Decoder> {
        self.decoder
    }

    pub(crate) fn in_video_memory(&self) -> Option<crate::hw::Kind> {
        self.gpu()
            .or_else(|| self.matte.as_ref()?.gpu())
            .or_else(|| self.uses().find_map(|p| p.in_video_memory()))
    }

    pub(crate) fn held_on_gpu(&self) -> bool {
        self.held()
            || self.matte.as_ref().is_some_and(|m| m.held())
            || self.uses().any(|p| p.held_on_gpu())
    }

    pub fn colors(&self) -> Colors {
        colors_of(self.frame())
    }

    pub fn rotation(&self) -> u16 {
        self.rotation
    }

    pub fn placement(&self, width: u32, height: u32) -> [f64; 4] {
        let fit = Fit::of(self.frame(), self.rotation);
        match self.sampling {
            Sampling::Rounded => vidcut_project::place::rounded_place(
                fit.size,
                fit.sar,
                fit.rotation,
                (width, height),
            ),
            _ => fit.placement((width, height)),
        }
    }

    pub fn placed_in(&self, size: (u32, u32)) -> ((f64, f64), [f64; 4], (f64, f64)) {
        let own = Fit::of(self.frame(), self.rotation);
        let (frame, fit) = match &self.sampling {
            Sampling::Own | Sampling::Rounded | Sampling::Within(_) => (size, own),
            Sampling::Colors { frame, .. } => (*frame, own),
            Sampling::Placed { fit, .. } => (size, *fit),
        };
        (
            (f64::from(frame.0), f64::from(frame.1)),
            fit.placement(frame),
            fit.pixels(),
        )
    }

    pub(crate) fn pixels(&self) -> &Arc<Pixels> {
        &self.pixels
    }

    pub fn copied_down(&self) -> Result<Picture> {
        let alone = self.alone_copied_down()?;
        let over = self
            .over
            .iter()
            .map(|o| {
                Ok(Over {
                    picture: Arc::new(o.picture.copied_down()?),
                    weight: o.weight,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let alone = alone.with_over(over);
        let Some(w) = &self.woven else {
            return Ok(alone);
        };
        let down = |p: &Option<Arc<Picture>>| {
            p.as_ref()
                .map(|p| p.alone_copied_down().map(Arc::new))
                .transpose()
        };
        Ok(alone.with_woven(Woven {
            top_first: w.top_first,
            second: w.second,
            before: down(&w.before)?,
            after: down(&w.after)?,
        }))
    }

    pub(crate) fn alone(&self) -> Result<Picture> {
        let frame = crate::buffers::frame_ref(self.frame())?;
        let alone = Self::new(frame, self.rotation, self.decoder, self.decoding().cloned())
            .with_sampling(self.sampling.clone())
            .with_origin(self.origin.clone())
            .with_alpha_mode(self.alpha_mode)
            .with_alpha_use(self.alpha_use)
            .with_lut(self.lut.clone());
        let alone = Self {
            matte: self.matte.clone(),
            mattes: self.mattes.clone(),
            ..alone
        };
        Ok(match &self.woven {
            Some(w) => alone.with_woven(w.clone()),
            None => alone,
        })
    }

    pub(crate) fn alone_copied_down(&self) -> Result<Picture> {
        let matte = self
            .matte
            .as_ref()
            .map(|m| m.in_memory().map(Arc::new))
            .transpose()?;
        let alone = Self::with_pixels(self.pixels.in_memory()?, self.rotation, self.decoder)
            .with_sampling(self.sampling.clone())
            .with_origin(self.origin.clone())
            .with_alpha_mode(self.alpha_mode)
            .with_alpha_use(self.alpha_use)
            .with_lut(self.lut.clone());
        let mattes = (self.mattes.iter())
            .map(|m| {
                Ok(Matted {
                    picture: Arc::new(m.picture.alone_copied_down()?),
                    ..m.clone()
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            matte,
            mattes,
            ..alone
        })
    }

    pub(crate) fn pools(&self) -> Vec<usize> {
        let mut pools: Vec<usize> = std::iter::once(&self.pixels)
            .chain(&self.matte)
            .filter_map(|p| p.pooled())
            .chain(self.uses().flat_map(|p| p.pools()))
            .collect();
        pools.sort_unstable();
        pools.dedup();
        pools
    }

    pub(crate) fn holds_a_pool(&self) -> bool {
        std::iter::once(&self.pixels)
            .chain(&self.matte)
            .any(|p| p.pooled().is_some())
            || self.uses().any(|p| p.holds_a_pool())
    }

    #[cfg(test)]
    pub(crate) fn in_pool(mut self, pool: usize) -> Self {
        let pixels = Arc::into_inner(self.pixels).expect("just made");
        self.pixels = Arc::new(pixels.in_pool(pool));
        self
    }

    pub fn bytes(&self) -> usize {
        self.pixels.bytes()
            + self.matte.as_ref().map_or(0, |m| m.bytes())
            + self.mattes.iter().map(|m| m.picture.bytes()).sum::<usize>()
            + self.over.iter().map(|o| o.picture.bytes()).sum::<usize>()
    }

    pub(crate) fn layers(&self) -> Vec<(usize, Option<crate::hw::Kind>, bool)> {
        std::iter::once(&self.pixels)
            .chain(&self.matte)
            .map(|p| (p.bytes(), p.gpu(), p.held()))
            .chain(self.mattes.iter().flat_map(|m| m.picture.layers()))
            .chain(self.over.iter().flat_map(|o| o.picture.layers()))
            .collect()
    }
}

#[derive(Clone)]
pub struct Shown {
    pub frame: i64,
    pub picture: Arc<Picture>,
    pub exact: bool,
    pub titles: Vec<TitleOver>,
    pub placed: Vec<Vec<vidcut_plan::render::Placed>>,
    pub scales: Vec<Option<vidcut_project::model::Sharpness>>,
    pub colors: vidcut_project::model::TimelineSpace,
    pub output_lut: Option<super::Lut>,
    pub timeline_grade: Option<vidcut_project::model::Grade>,
    pub size: (u32, u32),
    pub resize_filter: vidcut_project::model::ResizeFilter,
    pub fonts: crate::burn::FontSet,
}

pub struct TitlePicture {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub lift: f32,
    pub travel: f32,
    pub frame: (u32, u32),
    pub float: bool,
    pub rgba: Vec<u8>,
}

#[derive(Clone)]
pub struct TitleOver {
    pub picture: Arc<TitlePicture>,
    pub dx: i32,
    pub dy: i32,
    pub turn: [f32; 4],
    pub alpha: f32,
    pub placed: Vec<vidcut_plan::render::Placed>,
    pub nth: usize,
}

#[cfg(test)]
mod tests {

    use super::Picture;
    use crate::card::Layout;
    use crate::ffmpeg::{ffi, format::Pixel, frame};

    #[test]
    fn a_picture_in_cuda_memory_takes_what_its_buffer_holds() {
        let mut f = frame::Video::empty();
        f.set_format(Pixel::CUDA);
        f.set_width(960);
        f.set_height(540);
        // SAFETY: a fresh frame given a buffer of its own.
        unsafe { (*f.as_mut_ptr()).buf[0] = ffi::av_buffer_alloc(1_658_880) };
        assert_eq!(Picture::new(f, 0, None, None).bytes(), 1_658_880);
    }

    #[test]
    fn rgb48le_pictures_are_16_bit_rgb() {
        assert_eq!(Layout::of(Pixel::RGB48LE), Layout::Rgb48);
    }

    #[test]
    fn yuv420p10le_pictures_are_10_bit_planar_4_2_0() {
        assert_eq!(Layout::of(Pixel::YUV420P10LE), Layout::Yuv420p10);
    }

    #[test]
    fn yuv422p_pictures_are_8_bit_planar_4_2_2() {
        assert_eq!(Layout::of(Pixel::YUV422P), Layout::Yuv422p);
    }

    #[test]
    fn full_range_yuvj422p_pictures_are_8_bit_planar_4_2_2() {
        assert_eq!(Layout::of(Pixel::YUVJ422P), Layout::Yuv422p);
    }

    #[test]
    fn yuv422p10le_pictures_are_10_bit_planar_4_2_2() {
        assert_eq!(Layout::of(Pixel::YUV422P10LE), Layout::Yuv422p10);
    }

    #[test]
    fn p210le_pictures_are_10_bit_interleaved_4_2_2() {
        assert_eq!(Layout::of(Pixel::P210LE), Layout::P210);
    }

    #[test]
    fn yuv444p12le_pictures_are_12_bit_planar_4_4_4() {
        assert_eq!(Layout::of(Pixel::YUV444P12LE), Layout::Yuv444p12);
    }

    #[test]
    fn yuva444p12le_pictures_are_12_bit_planar_4_4_4_without_their_alpha() {
        assert_eq!(Layout::of(Pixel::YUVA444P12LE), Layout::Yuv444p12);
    }

    #[test]
    fn p416le_pictures_are_16_bit_interleaved_4_4_4() {
        assert_eq!(Layout::of(Pixel::P416LE), Layout::P416);
    }

    #[test]
    fn gbrpf16le_pictures_are_planar_half_floats() {
        assert_eq!(Layout::of(Pixel::GBRPF16LE), Layout::Gbrpf16);
    }

    #[test]
    fn gbrapf32le_pictures_are_planar_floats() {
        assert_eq!(Layout::of(Pixel::GBRAPF32LE), Layout::Gbrpf32);
    }

    #[test]
    fn a_gbrapf32le_picture_has_an_alpha_plane() {
        let picture = Picture::new(frame::Video::new(Pixel::GBRAPF32LE, 2, 2), 0, None, None);
        assert!(picture.alpha_plane());
    }
}
