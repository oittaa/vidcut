use std::path::PathBuf;

use crate::error::Result;
use crate::screen::held::Held;

type Key = (PathBuf, u64, i64, i64);

const NEEDS: &str = "the frame rate conversion of macOS isn't on this Mac";

pub(super) fn ready() -> Result<()> {
    imp::ready()
}

pub(super) fn formats() -> Result<Vec<String>> {
    imp::formats()
}

pub(super) fn between(key: &Key, pair: (&Held, &Held), size: (u32, u32), t: f64) -> Result<Held> {
    imp::between(key, pair, size, t)
}

pub(super) fn release() {
    imp::release();
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::{Key, NEEDS};
    use crate::error::{Error, Result};
    use crate::screen::held::Held;

    pub(super) fn ready() -> Result<()> {
        Err(Error::Invalid(NEEDS.into()))
    }

    pub(super) fn formats() -> Result<Vec<String>> {
        Err(Error::Invalid(NEEDS.into()))
    }

    pub(super) fn between(
        _key: &Key,
        _pair: (&Held, &Held),
        _size: (u32, u32),
        _t: f64,
    ) -> Result<Held> {
        Err(Error::Invalid(NEEDS.into()))
    }

    pub(super) fn release() {}
}

#[cfg(target_os = "macos")]
mod imp {
    use std::sync::{Mutex, PoisonError};

    use objc2::AllocAnyThread;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, ProtocolObject};
    use objc2_core_foundation::CFRetained;
    use objc2_core_media::CMTime;
    use objc2_core_video::{CVPixelBufferPool, kCVPixelFormatType_TwoComponent16Half};
    use objc2_foundation::{NSArray, NSNumber};
    use objc2_video_toolbox::{
        VTFrameProcessor, VTFrameProcessorFrame, VTFrameProcessorOpticalFlow,
        VTFrameRateConversionConfiguration,
        VTFrameRateConversionConfigurationQualityPrioritization, VTFrameRateConversionParameters,
        VTFrameRateConversionParametersSubmissionMode as Mode, VTOpticalFlowConfiguration,
        VTOpticalFlowConfigurationQualityPrioritization, VTOpticalFlowParameters,
        VTOpticalFlowParametersSubmissionMode as FlowMode,
    };

    use super::{Key, NEEDS};
    use crate::error::{Error, Result};
    use crate::frame_processor::{
        HALF, buffer, failed, format_in, fourcc, frame, merged_pool, numbers, pool,
        pool_from_attributes,
    };
    use crate::screen::held::Held;

    const WHAT: &str = "the frame rate conversion of macOS";
    const WHAT_FLOW: &str = "macOS's optical flow";

    fn available() -> bool {
        AnyClass::get(c"VTFrameRateConversionConfiguration").is_some()
            && AnyClass::get(c"VTOpticalFlowConfiguration").is_some()
            // SAFETY: class methods of classes that exist.
            && unsafe {
                VTFrameRateConversionConfiguration::isSupported()
                    && VTOpticalFlowConfiguration::isSupported()
            }
    }

    fn frc_configuration(size: (u32, u32)) -> Result<Retained<VTFrameRateConversionConfiguration>> {
        // SAFETY: an initializer of plain values; it gives nil for what it can't take.
        unsafe {
            VTFrameRateConversionConfiguration::initWithFrameWidth_frameHeight_usePrecomputedFlow_qualityPrioritization_revision(
                VTFrameRateConversionConfiguration::alloc(),
                size.0 as isize,
                size.1 as isize,
                true,
                VTFrameRateConversionConfigurationQualityPrioritization::Quality,
                VTFrameRateConversionConfiguration::defaultRevision(),
            )
        }
        .ok_or_else(|| Error::Invalid(format!("{WHAT} can't take {}x{}", size.0, size.1)))
    }

    fn flow_configuration(size: (u32, u32)) -> Result<Retained<VTOpticalFlowConfiguration>> {
        // SAFETY: an initializer of plain values; it gives nil for what it can't take.
        unsafe {
            VTOpticalFlowConfiguration::initWithFrameWidth_frameHeight_qualityPrioritization_revision(
                VTOpticalFlowConfiguration::alloc(),
                size.0 as isize,
                size.1 as isize,
                VTOpticalFlowConfigurationQualityPrioritization::Quality,
                VTOpticalFlowConfiguration::defaultRevision(),
            )
        }
        .ok_or_else(|| Error::Invalid(format!("{WHAT} flow can't take {}x{}", size.0, size.1)))
    }

    pub(super) fn formats() -> Result<Vec<String>> {
        if !available() {
            return Err(Error::Invalid(NEEDS.into()));
        }
        let config = frc_configuration((1920, 1080))?;
        // SAFETY: a property of a live configuration.
        let list = unsafe { config.frameSupportedPixelFormats() };
        Ok(numbers(&list).into_iter().map(fourcc).collect())
    }

    pub(super) fn ready() -> Result<()> {
        if available() {
            Ok(())
        } else {
            Err(Error::Invalid(NEEDS.into()))
        }
    }

    struct Pair {
        key: Key,
        source: Retained<VTFrameProcessorFrame>,
        next: Retained<VTFrameProcessorFrame>,
        flow: Retained<VTFrameProcessorOpticalFlow>,
    }

    struct Session {
        flow_processor: Retained<VTFrameProcessor>,
        processor: Retained<VTFrameProcessor>,
        sources: CFRetained<CVPixelBufferPool>,
        flows: CFRetained<CVPixelBufferPool>,
        outputs: CFRetained<CVPixelBufferPool>,
        gpu: crate::compute::Gpu,
        size: (u32, u32),
        pair: Option<Pair>,
    }

    // SAFETY: the session sits behind a mutex, so one thread at a time uses it.
    unsafe impl Send for Session {}

    static SESSION: Mutex<Option<Session>> = Mutex::new(None);

    fn time(value: i64, scale: i32) -> CMTime {
        // SAFETY: a time of plain values.
        unsafe { CMTime::new(value, scale) }
    }

    impl Session {
        fn open(size: (u32, u32)) -> Result<Self> {
            if !available() {
                return Err(Error::Invalid(NEEDS.into()));
            }
            let flow_config = flow_configuration(size)?;
            let frc_config = frc_configuration(size)?;
            // SAFETY: properties of live configurations.
            let (flow_formats, flow_from, flow_to, frc_formats, frc_from, frc_to) = unsafe {
                (
                    flow_config.frameSupportedPixelFormats(),
                    flow_config.sourcePixelBufferAttributes(),
                    flow_config.destinationPixelBufferAttributes(),
                    frc_config.frameSupportedPixelFormats(),
                    frc_config.sourcePixelBufferAttributes(),
                    frc_config.destinationPixelBufferAttributes(),
                )
            };
            let format = format_in(&frc_formats, &HALF, WHAT)?;
            let _ = format_in(&flow_formats, &HALF, WHAT_FLOW)?;
            let sources = merged_pool(size, format, &flow_from, &frc_from, WHAT)?;
            let flows = pool_from_attributes(
                size,
                kCVPixelFormatType_TwoComponent16Half,
                &flow_to,
                WHAT_FLOW,
            )?;
            let outputs = pool(size, format, &frc_to, WHAT)?;
            // SAFETY: new processors of the frame processor class.
            let flow_processor = unsafe { VTFrameProcessor::new() };
            let processor = unsafe { VTFrameProcessor::new() };
            // SAFETY: new processors and live configurations.
            unsafe {
                flow_processor
                    .startSessionWithConfiguration_error(ProtocolObject::from_ref(&*flow_config))
            }
            .map_err(|e| failed(WHAT_FLOW, e))?;
            // SAFETY: new processor and live configuration.
            if let Err(e) = unsafe {
                processor
                    .startSessionWithConfiguration_error(ProtocolObject::from_ref(&*frc_config))
            } {
                // SAFETY: `flow_processor` was started above.
                unsafe { flow_processor.endSession() };
                return Err(failed(WHAT, e));
            }
            crate::interpolate::runs_on("macOS".into());
            crate::debug!(
                "interpolate",
                "macOS: {}x{}, pictures as {}",
                size.0,
                size.1,
                fourcc(format)
            );
            Ok(Self {
                flow_processor,
                processor,
                sources,
                flows,
                outputs,
                gpu: crate::compute::Gpu::start(WHAT, 0).map_err(Error::Invalid)?,
                size,
                pair: None,
            })
        }

        fn upload_frame(&self, held: &Held, at: CMTime) -> Result<Retained<VTFrameProcessorFrame>> {
            let picture = buffer(&self.sources, WHAT)?;
            picture.remove_all_attachments();
            crate::upscale::fix::upload_clamped(&self.gpu, held.buffer(), &picture)?;
            frame(&picture, at, WHAT)
        }

        fn optical_flow(
            &self,
            source: &VTFrameProcessorFrame,
            next: &VTFrameProcessorFrame,
            mode: Mode,
        ) -> Result<Retained<VTFrameProcessorOpticalFlow>> {
            let fwd = buffer(&self.flows, WHAT_FLOW)?;
            let bwd = buffer(&self.flows, WHAT_FLOW)?;
            // SAFETY: live buffers made from the optical flow configuration's attributes.
            let flow = unsafe {
                VTFrameProcessorOpticalFlow::initWithForwardFlow_backwardFlow(
                    VTFrameProcessorOpticalFlow::alloc(),
                    &fwd,
                    &bwd,
                )
            }
            .ok_or_else(|| Error::Invalid(format!("{WHAT_FLOW} refused flow buffers")))?;
            let flow_mode = match mode {
                Mode::Sequential => FlowMode::Sequential,
                _ => FlowMode::Random,
            };
            // SAFETY: live frames and optical flow buffers.
            let parameters = unsafe {
                VTOpticalFlowParameters::initWithSourceFrame_nextFrame_submissionMode_destinationOpticalFlow(
                    VTOpticalFlowParameters::alloc(),
                    source,
                    next,
                    flow_mode,
                    &flow,
                )
            }
            .ok_or_else(|| Error::Invalid(format!("{WHAT_FLOW} refused optical flow inputs")))?;
            // SAFETY: a started session and live parameters.
            unsafe {
                self.flow_processor
                    .processWithParameters_error(ProtocolObject::from_ref(&*parameters))
            }
            .map_err(|e| failed(WHAT_FLOW, e))?;
            Ok(flow)
        }

        fn between(&mut self, key: &Key, (a, b): (&Held, &Held), t: f64) -> Result<Held> {
            let mode = match &self.pair {
                Some(p) if p.key == *key => Mode::SequentialReferencesUnchanged,
                Some(p) if p.key.0 == key.0 && p.key.1 == key.1 && p.key.3 == key.2 => {
                    Mode::Sequential
                }
                _ => Mode::Random,
            };
            let clock = std::time::Instant::now();
            if mode != Mode::SequentialReferencesUnchanged {
                let source = self.upload_frame(a, time(key.2, 1))?;
                let next = self.upload_frame(b, time(key.3, 1))?;
                let flow = self.optical_flow(&source, &next, mode)?;
                self.pair = Some(Pair {
                    key: key.clone(),
                    source,
                    next,
                    flow,
                });
            }
            let pair = self.pair.as_ref().expect("a pair");
            let made = buffer(&self.outputs, WHAT)?;
            let at = time(
                key.2 * 1000 + ((key.3 - key.2) as f64 * t * 1000.0).round() as i64,
                1000,
            );
            let destinations = NSArray::from_retained_slice(&[frame(&made, at, WHAT)?]);
            let phases = NSArray::from_retained_slice(&[NSNumber::new_f32(t as f32)]);
            // SAFETY: live frames and flow of buffers made with the configurations' attributes.
            let parameters = unsafe {
                VTFrameRateConversionParameters::initWithSourceFrame_nextFrame_opticalFlow_interpolationPhase_submissionMode_destinationFrames(
                    VTFrameRateConversionParameters::alloc(),
                    &pair.source,
                    &pair.next,
                    Some(&pair.flow),
                    &phases,
                    mode,
                    &destinations,
                )
            }
            .ok_or_else(|| Error::Invalid(format!("{WHAT} refused a pair of frames")))?;
            let wrote = clock.elapsed();
            // SAFETY: a started session and live parameters.
            unsafe {
                self.processor
                    .processWithParameters_error(ProtocolObject::from_ref(&*parameters))
            }
            .map_err(|e| failed(WHAT, e))?;
            let processed = clock.elapsed();
            // SAFETY: live optical flow holding the buffers uploaded above.
            let (fwd, bwd) = unsafe { (pair.flow.forwardFlow(), pair.flow.backwardFlow()) };
            let out = crate::upscale::fix::warp_macos_retime(
                &self.gpu,
                (a.buffer(), b.buffer()),
                &made,
                (&fwd, &bwd),
                t as f32,
            )?;
            told(wrote, processed, clock);
            Ok(Held::new(
                out,
                (&self.gpu.device, &self.gpu.queue),
                self.gpu.id,
            ))
        }
    }

    fn told(wrote: std::time::Duration, processed: std::time::Duration, clock: std::time::Instant) {
        crate::debug!(
            "interpolate",
            "macOS: pair+flow in {:.1} ms, processed in {:.1} ms, warp in {:.1} ms",
            wrote.as_secs_f64() * 1e3,
            (processed - wrote).as_secs_f64() * 1e3,
            (clock.elapsed() - processed).as_secs_f64() * 1e3
        );
    }

    impl Drop for Session {
        fn drop(&mut self) {
            // SAFETY: the sessions that `open` started.
            unsafe {
                self.processor.endSession();
                self.flow_processor.endSession();
            }
        }
    }

    fn session() -> std::sync::MutexGuard<'static, Option<Session>> {
        SESSION.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn between(
        key: &Key,
        pair: (&Held, &Held),
        size: (u32, u32),
        t: f64,
    ) -> Result<Held> {
        let mut slot = session();
        if slot
            .as_ref()
            .is_none_or(|s| s.size != size || !pair.0.on_id(s.gpu.id) || !pair.1.on_id(s.gpu.id))
        {
            *slot = None;
            *slot = Some(Session::open(size)?);
        }
        slot.as_mut().expect("a session").between(key, pair, t)
    }

    pub(super) fn release() {
        *session() = None;
    }

    #[cfg(test)]
    pub(super) fn can_start_baseline((w, h): (u32, u32)) -> bool {
        if !available() {
            return false;
        }
        // SAFETY: an initializer of plain values; it gives nil for what it can't take.
        let Some(config) = (unsafe {
            VTFrameRateConversionConfiguration::initWithFrameWidth_frameHeight_usePrecomputedFlow_qualityPrioritization_revision(
                VTFrameRateConversionConfiguration::alloc(),
                w as isize,
                h as isize,
                false,
                VTFrameRateConversionConfigurationQualityPrioritization::Quality,
                VTFrameRateConversionConfiguration::defaultRevision(),
            )
        }) else {
            return false;
        };
        // SAFETY: a new processor and a live configuration.
        let processor = unsafe { VTFrameProcessor::new() };
        // SAFETY: a new processor and a live configuration.
        let started = unsafe {
            processor.startSessionWithConfiguration_error(ProtocolObject::from_ref(&*config))
        }
        .is_ok();
        if started {
            // SAFETY: the session that just started above.
            unsafe { processor.endSession() };
        }
        started
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::path::PathBuf;

    use vidcut_core::model::Retime;

    use crate::export::video::rgb_picture;
    use crate::ffmpeg::{format::Pixel, frame};
    use crate::screen::held::{Depth, RGBAF32, tag};
    use crate::upscale::Picture;

    fn float_frame((w, h): (u32, u32), pixel_at: impl Fn(u32, u32) -> f32) -> frame::Video {
        let mut f = frame::Video::new(Pixel::GBRPF32LE, w, h);
        tag(&mut f, None);
        for p in 0..3 {
            let stride = f.stride(p);
            let data = f.data_mut(p);
            for y in 0..h {
                for (x, dst) in data[y as usize * stride..y as usize * stride + w as usize * 4]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .enumerate()
                {
                    *dst = pixel_at(x as u32, y).to_le_bytes();
                }
            }
        }
        f
    }

    #[test]
    fn macos_retime_keeps_float_values() {
        let size = (256_u32, 256_u32);
        if !super::imp::can_start_baseline(size) {
            return;
        }
        const LEVELS: [f32; 4] = [-0.25, 0.5, 4.0, 16.0];
        let mut drawn = None;
        let path = PathBuf::from("macos-retime-test");
        let up = |drawn: &mut _, f: &frame::Video| {
            rgb_picture(drawn, f, &path, size, (0, (Depth::Float, None))).expect("rgb")
        };
        let bands = up(
            &mut drawn,
            &float_frame(size, |_, y| LEVELS[(y as usize / 64).min(3)]),
        );
        let key = (path.clone(), 1, 0, 1);
        let Picture::Held(held) =
            crate::interpolate::between(Retime::Macos, &key, &bands, &bands, size, 0.5)
                .expect("between");
        let raw = held
            .read(size.0 as usize * size.1 as usize * RGBAF32)
            .expect("read");
        for (b, &want) in LEVELS.iter().enumerate() {
            let off = ((b * 64 + 32) * size.0 as usize + 128) * 16;
            let got = f32::from_le_bytes(raw[off..off + 4].try_into().expect("f32"));
            assert!(
                got.is_finite() && (got - want).abs() < 1e-2,
                "{want}: {got}"
            );
        }
        let mov_a = up(
            &mut drawn,
            &float_frame(size, |x, _| {
                if (64..96).contains(&x) {
                    4.0
                } else if (160..192).contains(&x) {
                    -0.25
                } else {
                    0.5
                }
            }),
        );
        let mov_b = up(
            &mut drawn,
            &float_frame(size, |x, _| {
                if (80..112).contains(&x) {
                    4.0
                } else if (176..208).contains(&x) {
                    -0.25
                } else {
                    0.5
                }
            }),
        );
        let Picture::Held(mov_held) =
            crate::interpolate::between(Retime::Macos, &(path, 2, 0, 1), &mov_a, &mov_b, size, 0.5)
                .expect("moving");
        let mov_raw = mov_held
            .read(size.0 as usize * size.1 as usize * RGBAF32)
            .expect("read mov");
        let vals: Vec<f32> = mov_raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect();
        assert!(vals.iter().all(|v| v.is_finite()));
        let min = vals.iter().copied().fold(f32::INFINITY, f32::min);
        let max = vals.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(min <= -0.1 && max >= 3.5, "range [{min}, {max}]");
    }
}
