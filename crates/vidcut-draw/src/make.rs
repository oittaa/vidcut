use std::path::Path;
use std::sync::Arc;

use vidcut_project::model::{AlphaMode, TimelineSpace};

use crate::normalize::Relayout;
use crate::screen::{Lut, Picture, Sampling, Screen, Sink, drawing};
use vidcut_media::card::Offscreen;
use vidcut_media::decode::Reading;
use vidcut_media::error::{Error, Result};
use vidcut_media::ffmpeg::{format, frame};
use vidcut_media::route::{Facts, Route, Went, plan};

pub struct Fitting {
    pub(crate) route: Option<Route>,
}

impl Fitting {
    pub fn none() -> Self {
        Self { route: None }
    }

    pub fn went(&self) -> Option<Went> {
        self.route.map(|route| match route {
            Route::Kept => Went::Stayed,
            Route::Whole => Went::Down,
            Route::Cpu => Went::Cpu,
        })
    }

    pub(crate) fn took(&mut self, route: Route, path: &Path) {
        if self.route != Some(route) {
            vidcut_project::debug!("decoding", "{}: {route:?}", path.display());
        }
        self.route = Some(route);
    }
}

pub struct Maker {
    out: (u32, u32, format::Pixel),
    keep: vidcut_media::hw::GpuPictures,
    holds: bool,
    draws: bool,
    stages: Vec<Stage>,
    reading: Reading,
}

struct Stage {
    relayout: Relayout,
    keeper: Option<vidcut_media::hw::Keeper>,
    unkept: bool,
    reading: Option<Reading>,
}

impl Default for Stage {
    fn default() -> Self {
        Self {
            relayout: Relayout::new(),
            keeper: None,
            unkept: false,
            reading: None,
        }
    }
}

impl Maker {
    pub fn new(
        out: (u32, u32, format::Pixel),
        keep: vidcut_media::hw::GpuPictures,
        reading: Reading,
    ) -> Self {
        Self {
            out,
            keep,
            holds: false,
            draws: false,
            stages: Vec::new(),
            reading,
        }
    }

    pub fn holding(self) -> Self {
        Self {
            holds: true,
            ..self
        }
    }

    pub fn drawing(self) -> Self {
        Self {
            draws: true,
            ..self
        }
    }

    pub fn clear_stages(&mut self) {
        self.stages.clear();
    }

    pub fn out(&self) -> (u32, u32, format::Pixel) {
        self.out
    }

    pub fn reading(&self) -> Reading {
        self.reading
    }

    pub fn read_as(&mut self, reading: Reading) {
        self.reading = reading;
        self.stages.clear();
    }

    fn keeps(&self, frame: &frame::Video) -> bool {
        let layout = vidcut_media::card::Layout::of(vidcut_media::hw::sw_format(frame));
        vidcut_media::hw::Kind::of_frame(frame).is_some_and(|k| self.keep.contains(&(k, layout)))
    }

    pub fn make(
        &mut self,
        fitting: &mut Fitting,
        frame: &frame::Video,
        path: &Path,
    ) -> Result<frame::Video> {
        self.make_layer(0, fitting, frame, path, self.reading)
    }

    pub fn make_layer(
        &mut self,
        layer: usize,
        fitting: &mut Fitting,
        frame: &frame::Video,
        path: &Path,
        reading: Reading,
    ) -> Result<frame::Video> {
        if self.stages.len() <= layer {
            self.stages.resize_with(layer + 1, Stage::default);
        }
        let mut stage = std::mem::take(&mut self.stages[layer]);
        let made = self.make_with(&mut stage, fitting, frame, path, reading);
        self.stages[layer] = stage;
        made
    }

    fn make_with(
        &mut self,
        stage: &mut Stage,
        fitting: &mut Fitting,
        frame: &frame::Video,
        path: &Path,
        reading: Reading,
    ) -> Result<frame::Video> {
        let wide = vidcut_media::color::is_wide_gamut(frame);
        if stage.reading.replace(reading).is_some_and(|r| r != reading) {
            stage.relayout = Relayout::new();
        }
        if vidcut_media::card::held::of(frame).is_some() {
            let mut made = if self.holds {
                fitting.took(Route::Kept, path);
                vidcut_media::buffers::frame_ref(frame)?
            } else if let Some(shared) = vidcut_media::card::held::shared(frame) {
                fitting.took(Route::Kept, path);
                shared
            } else {
                let down = vidcut_media::card::held::in_memory(frame)?;
                fitting.took(Route::Whole, path);
                vidcut_media::buffers::owned(&stage.relayout.run(&down, reading)?)?
            };
            if wide {
                vidcut_media::color::mark_wide_gamut(&mut made, true);
            }
            return Ok(made);
        }
        let mut facts = Facts {
            keep_failed: stage.unkept,
            ..Facts::of(frame, self.keeps(frame))
        };
        let mut route;
        let mut picture = loop {
            route = plan(&facts);
            let came_down = match route {
                Route::Kept
                    if self.draws
                        && vidcut_media::hw::Kind::of_frame(frame)
                            == Some(vidcut_media::hw::Kind::Nvdec) =>
                {
                    vidcut_media::cuda::share::wait_for(frame)?;
                    break vidcut_media::buffers::frame_ref(frame)?;
                }
                Route::Kept => match vidcut_media::hw::Keeper::keep(&mut stage.keeper, frame) {
                    Ok(kept) => break kept,
                    Err(e) => {
                        eprintln!("vidcut: GPU pictures come down to be shown: {e}");
                        stage.unkept = true;
                        stage.keeper = None;
                        facts.keep_failed = true;
                        continue;
                    }
                },
                Route::Whole => Some(vidcut_media::hw::to_read(frame)?),
                Route::Cpu => None,
            };
            let frame = came_down.as_ref().unwrap_or(frame);
            break vidcut_media::buffers::owned(&stage.relayout.run(frame, reading)?)?;
        };
        if wide {
            vidcut_media::color::mark_wide_gamut(&mut picture, true);
        }
        fitting.took(route, path);
        Ok(picture)
    }
}

pub struct Single {
    pub on: Arc<Offscreen>,
    pub screen: Screen,
    maker: Maker,
    fitting: Fitting,
}

impl Single {
    pub fn new(reading: Reading) -> Result<Self> {
        let on = vidcut_media::card::offscreen().map_err(Error::Invalid)?;
        let keeps = on.card.gpu_pictures();
        let maker = Maker::new((2, 2, format::Pixel::YUV420P), keeps, reading)
            .holding()
            .drawing();
        Ok(Self {
            on,
            screen: Screen::for_export(),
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
        (alpha, lut): (AlphaMode, Option<&Lut>),
    ) -> Result<frame::Video> {
        let made = self.make(frame, path)?;
        let picture = Picture::new(made, rotation, None, None)
            .with_sampling(Sampling::Rounded)
            .with_alpha_mode(alpha)
            .with_lut(lut.cloned());
        let sdr = TimelineSpace::Sdr;
        let gpu = drawing(&self.on);
        let (layers, (w, h)) = ((&[][..], &[][..], sdr), size);
        self.screen
            .draw_pending(gpu, Some(&Arc::new(picture)), &[], layers, w, h);
        let out = self.screen.encoded(gpu, pixel, (sdr, sdr), Sink::Memory);
        self.screen.flush_pending(gpu);
        out
    }

    pub fn make(&mut self, frame: &frame::Video, path: &Path) -> Result<frame::Video> {
        self.maker.make(&mut self.fitting, frame, path)
    }

    pub fn on_offscreen(&self) -> bool {
        vidcut_media::card::offscreen().is_ok_and(|o| Arc::ptr_eq(&self.on, &o))
    }

    pub fn small_luma(&self, picture: &frame::Video) -> Result<Vec<u8>> {
        vidcut_media::card::held::small_luma(
            drawing(&self.on),
            picture,
            vidcut_media::analysis::MEASURE,
        )
    }
}
