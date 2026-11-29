use crate::error::{Error, Result};
use crate::ffmpeg::frame::Video;

pub const MOST: (u32, u32) = (1920, 1080);

pub(super) const TOO_LARGE: &str = "pictures over 1920x1080";

const NEEDS: &str = "the AI upscaler of macOS needs macOS 26 or later";

const TITLE: &str = "macOS's super-resolution models";

pub fn needed() -> Vec<crate::models::Need> {
    if !imp::missing() {
        return Vec::new();
    }
    vec![crate::models::Need {
        title: TITLE.into(),
        bytes: None,
        system: true,
    }]
}

pub(super) fn too_large((w, h): (u32, u32)) -> bool {
    w > MOST.0 || h > MOST.1
}

pub fn formats() -> Result<Vec<String>> {
    imp::formats()
}

pub fn get_ready(download: bool) -> Result<()> {
    imp::ready(download)
}

pub(super) fn factor(size: (u32, u32), shown: (u32, u32)) -> u32 {
    let need = super::need(size, shown);
    let factors = imp::factors();
    factors
        .iter()
        .copied()
        .find(|f| f64::from(*f) >= need)
        .or_else(|| factors.last().copied())
        .unwrap_or(1)
}

pub(crate) struct Run {
    scaler: imp::Scaler,
}

impl Run {
    pub(crate) fn open(size: (u32, u32), made: (u32, u32)) -> Result<Self> {
        Ok(Self {
            scaler: imp::Scaler::open(size, made)?,
        })
    }
}

impl super::Run for Run {
    fn push(&mut self, index: i64, pts: Option<i64>, rgb: &Video) -> Result<Vec<super::Out>> {
        if !crate::screen::held::is_float(rgb) {
            return Err(Error::Invalid(
                "the AI upscaler of macOS takes 32-bit float pictures".into(),
            ));
        }
        let made = self.scaler.scale(index, crate::screen::held::held(rgb)?)?;
        Ok(vec![super::Out {
            index,
            pts,
            picture: super::Picture::Held(made),
        }])
    }

    fn finish(&mut self) -> Result<Vec<super::Out>> {
        Ok(Vec::new())
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::NEEDS;
    use crate::error::{Error, Result};

    pub(super) fn factors() -> Vec<u32> {
        Vec::new()
    }

    pub(super) fn missing() -> bool {
        false
    }

    pub(super) fn ready(_download: bool) -> Result<()> {
        Err(Error::Invalid(NEEDS.into()))
    }

    pub(super) fn formats() -> Result<Vec<String>> {
        Err(Error::Invalid(NEEDS.into()))
    }

    pub(super) struct Scaler(std::convert::Infallible);

    impl Scaler {
        pub(super) fn open(_size: (u32, u32), _made: (u32, u32)) -> Result<Self> {
            Err(Error::Invalid(NEEDS.into()))
        }

        pub(super) fn scale(
            &mut self,
            _index: i64,
            _src: &crate::screen::held::Held,
        ) -> Result<crate::screen::held::Held> {
            match self.0 {}
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::sync::OnceLock;

    use block2::RcBlock;
    use objc2::AllocAnyThread;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, ProtocolObject};
    use objc2_core_foundation::CFRetained;
    use objc2_core_media::CMTime;
    use objc2_core_video::{CVPixelBuffer, CVPixelBufferPool};
    use objc2_foundation::NSError;
    use objc2_video_toolbox::{
        VTFrameProcessor, VTFrameProcessorFrame, VTSuperResolutionScalerConfiguration,
        VTSuperResolutionScalerConfigurationInputType,
        VTSuperResolutionScalerConfigurationModelStatus,
        VTSuperResolutionScalerConfigurationQualityPrioritization,
        VTSuperResolutionScalerParameters, VTSuperResolutionScalerParametersSubmissionMode,
    };
    use vidcut_core::model::Upscaler;

    use super::NEEDS;
    use crate::error::{Error, Result};
    use crate::frame_processor::{HALF, buffer, format_in, fourcc, frame, numbers, pool};
    use crate::screen::held::Held;

    const MISSING: &str = "macOS's super-resolution models aren't on this Mac yet: pass \
                           download (--download) to let macOS download them. macOS doesn't give \
                           their size";

    const WHAT: &str = "macOS's super-resolution scaler";

    fn available() -> bool {
        AnyClass::get(c"VTSuperResolutionScalerConfiguration").is_some()
            // SAFETY: a class method of a class that exists.
            && unsafe { VTSuperResolutionScalerConfiguration::isSupported() }
    }

    fn failed(e: Retained<NSError>) -> Error {
        crate::frame_processor::failed(WHAT, e)
    }

    pub(super) fn factors() -> Vec<u32> {
        static FACTORS: OnceLock<Vec<u32>> = OnceLock::new();
        FACTORS
            .get_or_init(|| {
                if !available() {
                    return Vec::new();
                }
                // SAFETY: a class method of a class that exists.
                let list = unsafe { VTSuperResolutionScalerConfiguration::supportedScaleFactors() };
                let mut out = numbers(&list);
                out.sort_unstable();
                out.dedup();
                out
            })
            .clone()
    }

    pub(super) fn formats() -> Result<Vec<String>> {
        let factor = factors()
            .first()
            .copied()
            .ok_or_else(|| Error::Invalid(NEEDS.into()))?;
        let config = configuration((960, 540), factor)?;
        // SAFETY: a property of a live configuration.
        let list = unsafe { config.frameSupportedPixelFormats() };
        Ok(numbers(&list).into_iter().map(fourcc).collect())
    }

    fn configuration(
        size: (u32, u32),
        factor: u32,
    ) -> Result<Retained<VTSuperResolutionScalerConfiguration>> {
        if !available() {
            return Err(Error::Invalid(NEEDS.into()));
        }
        // SAFETY: an initializer of plain values; it gives nil for what it can't take.
        let made = unsafe {
            VTSuperResolutionScalerConfiguration::initWithFrameWidth_frameHeight_scaleFactor_inputType_usePrecomputedFlow_qualityPrioritization_revision(
                VTSuperResolutionScalerConfiguration::alloc(),
                size.0 as isize,
                size.1 as isize,
                factor as isize,
                VTSuperResolutionScalerConfigurationInputType::Video,
                false,
                VTSuperResolutionScalerConfigurationQualityPrioritization::Normal,
                VTSuperResolutionScalerConfiguration::defaultRevision(),
            )
        };
        made.ok_or_else(|| {
            Error::Invalid(format!(
                "macOS's super-resolution scaler can't take {}x{} at {factor}x",
                size.0, size.1
            ))
        })
    }

    fn has_model(config: &VTSuperResolutionScalerConfiguration) -> bool {
        // SAFETY: a property of a live configuration.
        let status = unsafe { config.configurationModelStatus() };
        status == VTSuperResolutionScalerConfigurationModelStatus::Ready
    }

    fn each_factor() -> Result<Vec<Retained<VTSuperResolutionScalerConfiguration>>> {
        let factors = factors();
        if factors.is_empty() {
            return Err(Error::Invalid(NEEDS.into()));
        }
        factors
            .into_iter()
            .map(|f| configuration((1280, 720), f))
            .collect()
    }

    pub(super) fn missing() -> bool {
        each_factor().is_ok_and(|all| all.iter().any(|c| !has_model(c)))
    }

    fn download(config: &VTSuperResolutionScalerConfiguration) -> Result<()> {
        crate::debug!("ai", "macOS: downloads its super-resolution model");
        let (tx, rx) = std::sync::mpsc::channel();
        let done = RcBlock::new(move |error: *mut NSError| {
            let _ = tx.send(error.is_null());
        });
        // SAFETY: a live configuration, and a block that macOS copies.
        unsafe { config.downloadConfigurationModelWithCompletionHandler(&done) };
        match rx.recv() {
            Ok(true) => Ok(()),
            _ => Err(Error::Invalid(
                "macOS could not download its super-resolution model".into(),
            )),
        }
    }

    pub(super) fn ready(allowed: bool) -> Result<()> {
        for config in each_factor()? {
            if has_model(&config) {
                continue;
            }
            if !allowed {
                return Err(Error::Missing(MISSING.into()));
            }
            download(&config)?;
        }
        Ok(())
    }

    fn format_of(config: &VTSuperResolutionScalerConfiguration) -> Result<u32> {
        // SAFETY: a property of a live configuration.
        let list = unsafe { config.frameSupportedPixelFormats() };
        format_in(&list, &HALF, WHAT)
    }

    pub(super) struct Scaler {
        processor: Retained<VTFrameProcessor>,
        sources: CFRetained<CVPixelBufferPool>,
        outputs: CFRetained<CVPixelBufferPool>,
        fix: crate::compute::Gpu,
        size: (u32, u32),
        made: (u32, u32),
        last: Option<(
            Retained<VTFrameProcessorFrame>,
            Retained<VTFrameProcessorFrame>,
        )>,
    }

    // SAFETY: one thread at a time uses a scaler; an AI run moves between threads but is never shared.
    unsafe impl Send for Scaler {}

    impl Scaler {
        pub(super) fn open(size: (u32, u32), made: (u32, u32)) -> Result<Self> {
            let factor = super::factor(size, made);
            let enlarged = (size.0 * factor, size.1 * factor);
            let config = configuration(size, factor)?;
            if !has_model(&config) {
                return Err(Error::Missing(MISSING.into()));
            }
            let format = format_of(&config)?;
            // SAFETY: properties of a live configuration.
            let (from, to) = unsafe {
                (
                    config.sourcePixelBufferAttributes(),
                    config.destinationPixelBufferAttributes(),
                )
            };
            let sources = pool(size, format, &from, WHAT)?;
            let outputs = pool(enlarged, format, &to, WHAT)?;
            // SAFETY: a new processor of the frame processor class.
            let processor = unsafe { VTFrameProcessor::new() };
            // SAFETY: a new processor and a live configuration.
            unsafe {
                processor.startSessionWithConfiguration_error(ProtocolObject::from_ref(&*config))
            }
            .map_err(failed)?;
            crate::upscale::runs_on(Upscaler::Macos, "macOS".into());
            crate::debug!(
                "ai",
                "macOS: {}x{} to {}x{} at {factor}x, then to {}x{}, pictures as {}",
                size.0,
                size.1,
                enlarged.0,
                enlarged.1,
                made.0,
                made.1,
                fourcc(format)
            );
            Ok(Self {
                processor,
                sources,
                outputs,
                fix: crate::compute::Gpu::start(WHAT, 0).map_err(Error::Invalid)?,
                size,
                made,
                last: None,
            })
        }

        pub(super) fn scale(&mut self, index: i64, src: &Held) -> Result<Held> {
            let clock = std::time::Instant::now();
            let source = buffer(&self.sources, WHAT)?;
            source.remove_all_attachments();
            crate::upscale::fix::upload_clamped(&self.fix, src.buffer(), &source)?;
            let wrote = clock.elapsed();
            let enlarged = self.enlarge(index, &source)?;
            let scaled = clock.elapsed();
            let out = crate::upscale::fix::on_macos_buffers(
                &self.fix,
                src.buffer(),
                self.size,
                &enlarged,
                self.made,
            )?;
            told(index, wrote, scaled, clock);
            Ok(Held::new(
                out,
                (&self.fix.device, &self.fix.queue),
                self.fix.id,
            ))
        }

        fn enlarge(
            &mut self,
            index: i64,
            source: &CVPixelBuffer,
        ) -> Result<CFRetained<CVPixelBuffer>> {
            let enlarged = buffer(&self.outputs, WHAT)?;
            // SAFETY: a time of plain values.
            let time = unsafe { CMTime::new(index, 1) };
            let source = frame(source, time, WHAT)?;
            let destination = frame(&enlarged, time, WHAT)?;
            let (previous, previous_out) = match &self.last {
                Some((s, d)) => (Some(&**s), Some(&**d)),
                None => (None, None),
            };
            // SAFETY: live frames of buffers made with the configuration's attributes.
            let parameters = unsafe {
                VTSuperResolutionScalerParameters::initWithSourceFrame_previousFrame_previousOutputFrame_opticalFlow_submissionMode_destinationFrame(
                    VTSuperResolutionScalerParameters::alloc(),
                    &source,
                    previous,
                    previous_out,
                    None,
                    VTSuperResolutionScalerParametersSubmissionMode::Sequential,
                    &destination,
                )
            }
            .ok_or_else(|| {
                Error::Invalid("macOS's super-resolution scaler refused a frame".into())
            })?;
            // SAFETY: a started session and live parameters.
            unsafe {
                self.processor
                    .processWithParameters_error(ProtocolObject::from_ref(&*parameters))
            }
            .map_err(failed)?;
            self.last = Some((source, destination));
            Ok(enlarged)
        }
    }

    fn told(
        index: i64,
        wrote: std::time::Duration,
        scaled: std::time::Duration,
        clock: std::time::Instant,
    ) {
        crate::debug!(
            "ai",
            "macOS: frame {index}: in {:.1} ms, scaled in {:.1} ms, fix+shrink in {:.1} ms",
            wrote.as_secs_f64() * 1e3,
            (scaled - wrote).as_secs_f64() * 1e3,
            (clock.elapsed() - scaled).as_secs_f64() * 1e3
        );
    }

    impl Drop for Scaler {
        fn drop(&mut self) {
            // SAFETY: the session that `open` started.
            unsafe { self.processor.endSession() };
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::path::PathBuf;

    use vidcut_core::model::Upscaler;

    use crate::export::video::rgb_picture;
    use crate::ffmpeg::{format::Pixel, frame};
    use crate::screen::held::{Depth, RGBAF32, tag};
    use crate::upscale::{Picture, made_size, open};

    #[test]
    fn macos_upscale_keeps_float_values() {
        if super::get_ready(false).is_err() {
            return;
        }
        const LEVELS: [f32; 4] = [-0.25, 0.5, 4.0, 16.0];
        let small = (64_u32, 64_u32);
        let to = made_size(Upscaler::Macos, small, (256, 256));
        let mut f = frame::Video::new(Pixel::GBRPF32LE, small.0, small.1);
        tag(&mut f, None);
        for p in 0..3 {
            let stride = f.stride(p);
            let data = f.data_mut(p);
            for y in 0..small.1 as usize {
                let v = LEVELS[y / 16].to_le_bytes();
                for dst in data[y * stride..y * stride + small.0 as usize * 4]
                    .as_chunks_mut::<4>()
                    .0
                {
                    *dst = v;
                }
            }
        }
        let mut drawn = None;
        let gpu_in = rgb_picture(
            &mut drawn,
            &f,
            &PathBuf::from("test"),
            small,
            (0, (Depth::Float, None)),
        )
        .expect("rgb");
        let mut run = open(Upscaler::Macos, small, to, 0, Box::new(|_| {})).expect("open");
        let mut outs = run.push(0, Some(0), &gpu_in).expect("push");
        outs.extend(run.finish().expect("finish"));
        let Picture::Held(held) = outs.pop().expect("out").picture;
        let raw = held
            .read(to.0 as usize * to.1 as usize * RGBAF32)
            .expect("read");
        let band_h = to.1 as usize / 4;
        for (b, &want) in LEVELS.iter().enumerate() {
            let y = b * band_h + band_h / 2;
            let off = (y * to.0 as usize + to.0 as usize / 2) * 16;
            let got = f32::from_le_bytes(raw[off..off + 4].try_into().expect("f32"));
            assert!(
                got.is_finite() && (got - want).abs() < 1e-2,
                "{want}: {got}"
            );
        }
    }
}
