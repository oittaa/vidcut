use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;

use crate::error::Result;
use crate::screen::held::Held;

type Key = (PathBuf, u64, i64, i64);

type Region = (Range<u32>, Range<u32>);

const NEEDS: &str = "the frame rate conversion of macOS isn't on this Mac";

pub(super) fn ready() -> Result<()> {
    imp::ready()
}

pub(super) fn formats() -> Result<Vec<String>> {
    imp::formats()
}

pub(super) fn between(
    key: &Key,
    (a, b): (&Held, &Held),
    size: (u32, u32),
    t: f64,
    flow: bool,
) -> Result<Held> {
    imp::between(key, (a, b), size, t, flow)
}

pub(super) fn flow(region: Region) -> Result<(String, [[f32; 2]; 2])> {
    imp::flow(region)
}

pub(super) fn flow_spent() -> Duration {
    imp::flow_spent()
}

pub(super) fn release() {
    imp::release();
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use std::time::Duration;

    use super::{Key, NEEDS, Region};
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
        _flow: bool,
    ) -> Result<Held> {
        Err(Error::Invalid(NEEDS.into()))
    }

    pub(super) fn flow(_region: Region) -> Result<(String, [[f32; 2]; 2])> {
        Err(Error::Invalid(NEEDS.into()))
    }

    pub(super) fn flow_spent() -> Duration {
        Duration::ZERO
    }

    pub(super) fn release() {}
}

#[cfg(target_os = "macos")]
mod imp {
    use std::sync::{Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use objc2::AllocAnyThread;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, ProtocolObject};
    use objc2_core_foundation::CFRetained;
    use objc2_core_media::CMTime;
    use objc2_core_video::{
        CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
        CVPixelBufferGetHeight, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
        CVPixelBufferLockFlags, CVPixelBufferPool, CVPixelBufferUnlockBaseAddress,
        kCVPixelBufferHeightKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
        kCVPixelFormatType_64RGBAHalf, kCVPixelFormatType_TwoComponent16Half,
        kCVPixelFormatType_TwoComponent32Float, kCVReturnSuccess,
    };
    use objc2_foundation::{NSArray, NSDictionary, NSMutableDictionary, NSNumber, NSString};
    use objc2_metal::MTLPixelFormat;
    use objc2_video_toolbox::{
        VTFrameProcessor, VTFrameProcessorConfiguration, VTFrameProcessorFrame,
        VTFrameProcessorOpticalFlow, VTFrameRateConversionConfiguration,
        VTFrameRateConversionConfigurationQualityPrioritization, VTFrameRateConversionParameters,
        VTFrameRateConversionParametersSubmissionMode as Mode, VTOpticalFlowConfiguration,
        VTOpticalFlowConfigurationQualityPrioritization, VTOpticalFlowParameters,
        VTOpticalFlowParametersSubmissionMode as FlowMode,
    };

    use super::{Key, NEEDS, Region};
    use crate::color::Matrix;
    use crate::error::{Error, Result};
    use crate::frame_processor::{
        HALF_FIRST, RGHA, Transfer, buffer, failed, format_in, fourcc, frame, numbers, pool,
    };
    use crate::screen::held::Held;
    use crate::surface::{Use, fill, imported, imported_as};

    const WHAT: &str = "the frame rate conversion of macOS";
    const FLOW: &str = "the optical flow of macOS";

    type Format = (u32, MTLPixelFormat, wgpu::TextureFormat);

    const FLOWS: [Format; 3] = [
        (
            kCVPixelFormatType_TwoComponent16Half,
            MTLPixelFormat::RG16Float,
            wgpu::TextureFormat::Rg16Float,
        ),
        (
            kCVPixelFormatType_TwoComponent32Float,
            MTLPixelFormat::RG32Float,
            wgpu::TextureFormat::Rg32Float,
        ),
        (
            kCVPixelFormatType_64RGBAHalf,
            MTLPixelFormat::RGBA16Float,
            wgpu::TextureFormat::Rgba16Float,
        ),
    ];

    fn available() -> bool {
        AnyClass::get(c"VTFrameRateConversionConfiguration").is_some()
            && AnyClass::get(c"VTOpticalFlowConfiguration").is_some()
            // SAFETY: class methods of classes that exist.
            && unsafe {
                VTFrameRateConversionConfiguration::isSupported()
                    && VTOpticalFlowConfiguration::isSupported()
            }
    }

    fn configuration(
        size: (u32, u32),
        flow: bool,
    ) -> Result<Retained<VTFrameRateConversionConfiguration>> {
        // SAFETY: an initializer of plain values; it gives nil for what it can't take.
        unsafe {
            VTFrameRateConversionConfiguration::initWithFrameWidth_frameHeight_usePrecomputedFlow_qualityPrioritization_revision(
                VTFrameRateConversionConfiguration::alloc(),
                size.0 as isize,
                size.1 as isize,
                flow,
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
        .ok_or_else(|| Error::Invalid(format!("{FLOW} can't take {}x{}", size.0, size.1)))
    }

    pub(super) fn formats() -> Result<Vec<String>> {
        if !available() {
            return Err(Error::Invalid(NEEDS.into()));
        }
        let config = configuration((1920, 1080), true)?;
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

    fn merged(
        a: &NSDictionary<NSString, AnyObject>,
        b: &NSDictionary<NSString, AnyObject>,
    ) -> Retained<NSMutableDictionary<NSString, AnyObject>> {
        let all = NSMutableDictionary::dictionaryWithDictionary(a);
        all.addEntriesFromDictionary(b);
        all
    }

    fn flow_buffers(
        size: (u32, u32),
        attributes: &NSDictionary<NSString, AnyObject>,
    ) -> Result<(Format, (u32, u32))> {
        // SAFETY: constant keys of CoreVideo, and a CFString is an NSString.
        let [width, height, format] = unsafe {
            [
                kCVPixelBufferWidthKey,
                kCVPixelBufferHeightKey,
                kCVPixelBufferPixelFormatTypeKey,
            ]
            .map(|key| &*std::ptr::from_ref(key).cast::<NSString>())
        };
        let number = |key: &NSString| {
            attributes
                .objectForKey(key)
                .and_then(|o| o.downcast::<NSNumber>().ok())
                .map(|n| n.unsignedIntValue())
        };
        let listed: Vec<u32> = match attributes.objectForKey(format) {
            None => FLOWS.iter().map(|f| f.0).collect(),
            Some(o) => match o.downcast::<NSNumber>() {
                Ok(n) => vec![n.unsignedIntValue()],
                Err(o) => o.downcast::<NSArray>().map_or(Vec::new(), |list| {
                    (0..list.count())
                        .filter_map(|i| list.objectAtIndex(i).downcast::<NSNumber>().ok())
                        .map(|n| n.unsignedIntValue())
                        .collect()
                }),
            },
        };
        let chosen = FLOWS
            .into_iter()
            .find(|f| listed.contains(&f.0))
            .ok_or_else(|| {
                let names: Vec<String> = listed.iter().map(|f| fourcc(*f)).collect();
                Error::Invalid(format!(
                    "{FLOW} gives {}, which vidcut can't read",
                    names.join(", ")
                ))
            })?;
        let size = (
            number(width).unwrap_or(size.0),
            number(height).unwrap_or(size.1),
        );
        Ok((chosen, size))
    }

    struct Started(Retained<VTFrameProcessor>);

    impl Started {
        fn new(
            config: &ProtocolObject<dyn VTFrameProcessorConfiguration>,
            what: &str,
        ) -> Result<Self> {
            // SAFETY: a new processor of the frame processor class.
            let processor = unsafe { VTFrameProcessor::new() };
            // SAFETY: a new processor and a live configuration.
            unsafe { processor.startSessionWithConfiguration_error(config) }
                .map_err(|e| failed(what, e))?;
            Ok(Self(processor))
        }
    }

    impl Drop for Started {
        fn drop(&mut self) {
            // SAFETY: the session that `new` started.
            unsafe { self.0.endSession() };
        }
    }

    struct Flowing {
        processor: Started,
        pool: CFRetained<CVPixelBufferPool>,
        format: Format,
    }

    impl Flowing {
        fn run(
            &self,
            (source, next): (&VTFrameProcessorFrame, &VTFrameProcessorFrame),
            mode: Mode,
        ) -> Result<Retained<VTFrameProcessorOpticalFlow>> {
            let forward = buffer(&self.pool, FLOW)?;
            let backward = buffer(&self.pool, FLOW)?;
            // SAFETY: two live IOSurface buffers of the pool for the flow.
            let flow = unsafe {
                VTFrameProcessorOpticalFlow::initWithForwardFlow_backwardFlow(
                    VTFrameProcessorOpticalFlow::alloc(),
                    &forward,
                    &backward,
                )
            }
            .ok_or_else(|| Error::Invalid(format!("{FLOW} refused its buffers")))?;
            let mode = match mode {
                Mode::Sequential => FlowMode::Sequential,
                _ => FlowMode::Random,
            };
            // SAFETY: live frames and a live flow of buffers made with the configuration's attributes.
            let parameters = unsafe {
                VTOpticalFlowParameters::initWithSourceFrame_nextFrame_submissionMode_destinationOpticalFlow(
                    VTOpticalFlowParameters::alloc(),
                    source,
                    next,
                    mode,
                    &flow,
                )
            }
            .ok_or_else(|| Error::Invalid(format!("{FLOW} refused a pair of frames")))?;
            // SAFETY: a started session and live parameters.
            unsafe {
                self.processor
                    .0
                    .processWithParameters_error(ProtocolObject::from_ref(&*parameters))
            }
            .map_err(|e| failed(FLOW, e))?;
            Ok(flow)
        }
    }

    struct Pair {
        key: Key,
        source: Retained<VTFrameProcessorFrame>,
        next: Retained<VTFrameProcessorFrame>,
        flow: Option<Retained<VTFrameProcessorOpticalFlow>>,
    }

    struct Halves {
        transfer: Transfer,
        pool: CFRetained<CVPixelBufferPool>,
    }

    struct Session {
        pair: Option<Pair>,
        processor: Started,
        flowing: Option<Flowing>,
        sources: CFRetained<CVPixelBufferPool>,
        outputs: CFRetained<CVPixelBufferPool>,
        gpu: crate::compute::Gpu,
        halves: Option<Halves>,
        size: (u32, u32),
        flow_spent: Duration,
    }

    // SAFETY: the session sits behind a mutex, so one thread at a time uses it.
    unsafe impl Send for Session {}

    static SESSION: Mutex<Option<Session>> = Mutex::new(None);

    fn time(value: i64, scale: i32) -> CMTime {
        // SAFETY: a time of plain values.
        unsafe { CMTime::new(value, scale) }
    }

    impl Session {
        fn open(size: (u32, u32), flow: bool) -> Result<Self> {
            if !available() {
                return Err(Error::Invalid(NEEDS.into()));
            }
            let config = configuration(size, flow)?;
            let flow_config = flow.then(|| flow_configuration(size)).transpose()?;
            // SAFETY: properties of a live configuration.
            let (formats, from, to) = unsafe {
                (
                    config.frameSupportedPixelFormats(),
                    config.sourcePixelBufferAttributes(),
                    config.destinationPixelBufferAttributes(),
                )
            };
            let (format, sources) = match &flow_config {
                None => {
                    let format = format_in(&formats, &HALF_FIRST, WHAT)?;
                    (format, pool(size, format, &from, WHAT)?)
                }
                Some(f) => {
                    // SAFETY: properties of a live configuration.
                    let (takes, flow_from) = unsafe {
                        (
                            f.frameSupportedPixelFormats(),
                            f.sourcePixelBufferAttributes(),
                        )
                    };
                    let flow_takes = numbers(&takes);
                    let both: Vec<u32> = HALF_FIRST
                        .into_iter()
                        .filter(|f| flow_takes.contains(f))
                        .collect();
                    let format = match both.is_empty() {
                        true => format_in(&takes, &HALF_FIRST, FLOW)?,
                        false => format_in(&formats, &both, WHAT)?,
                    };
                    (
                        format,
                        pool(size, format, &merged(&from, &flow_from), WHAT)?,
                    )
                }
            };
            let outputs = pool(size, format, &to, WHAT)?;
            let flows = flow_config
                .map(|f| -> Result<_> {
                    // SAFETY: a property of a live configuration.
                    let flow_to = unsafe { f.destinationPixelBufferAttributes() };
                    let (format, at) = flow_buffers(size, &flow_to)?;
                    Ok((f, pool(at, format.0, &flow_to, FLOW)?, format, at))
                })
                .transpose()?;
            let told = flows
                .as_ref()
                .map_or("no flow".into(), |(_, _, format, at)| {
                    format!("flow {}x{} as {}", at.0, at.1, fourcc(format.0))
                });
            let gpu = crate::compute::Gpu::start(WHAT, 0).map_err(Error::Invalid)?;
            let halves = match format == RGHA {
                true => None,
                false => Some(Halves {
                    transfer: Transfer::new(WHAT)?,
                    pool: pool(size, RGHA, &NSDictionary::new(), WHAT)?,
                }),
            };
            let flowing = flows
                .map(|(f, pool, format, _)| -> Result<_> {
                    Ok(Flowing {
                        processor: Started::new(ProtocolObject::from_ref(&*f), FLOW)?,
                        pool,
                        format,
                    })
                })
                .transpose()?;
            let processor = Started::new(ProtocolObject::from_ref(&*config), WHAT)?;
            crate::interpolate::runs_on("macOS".into());
            crate::debug!(
                "interpolate",
                "macOS: {}x{}, pictures as {}, {told}",
                size.0,
                size.1,
                fourcc(format)
            );
            Ok(Self {
                pair: None,
                processor,
                flowing,
                sources,
                outputs,
                gpu,
                halves,
                size,
                flow_spent: Duration::ZERO,
            })
        }

        fn frame(&self, from: &Held, at: CMTime) -> Result<Retained<VTFrameProcessorFrame>> {
            let picture = buffer(&self.sources, WHAT)?;
            let source = (from.buffer(), self.size);
            match &self.halves {
                None => fill(&self.gpu, source, &picture, WHAT)?,
                Some(h) => {
                    let half = buffer(&h.pool, WHAT)?;
                    fill(&self.gpu, source, &half, WHAT)?;
                    h.transfer.run(&half, &picture, Matrix::Bt709, WHAT)?;
                }
            }
            frame(&picture, at, WHAT)
        }

        fn make(
            &mut self,
            key: &Key,
            (a, b): (&Held, &Held),
            t: f64,
        ) -> Result<(CFRetained<CVPixelBuffer>, [Duration; 3])> {
            let mode = match &self.pair {
                Some(p) if p.key == *key => Mode::SequentialReferencesUnchanged,
                Some(p) if p.key.0 == key.0 && p.key.1 == key.1 && p.key.3 == key.2 => {
                    Mode::Sequential
                }
                _ => Mode::Random,
            };
            let clock = Instant::now();
            let mut flowed = Duration::ZERO;
            if mode != Mode::SequentialReferencesUnchanged {
                let source = self.frame(a, time(key.2, 1))?;
                let next = self.frame(b, time(key.3, 1))?;
                let flow = match &self.flowing {
                    None => None,
                    Some(f) => {
                        let started = Instant::now();
                        let flow = f.run((&source, &next), mode)?;
                        flowed = started.elapsed();
                        Some(flow)
                    }
                };
                self.flow_spent += flowed;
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
                    pair.flow.as_deref(),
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
                    .0
                    .processWithParameters_error(ProtocolObject::from_ref(&*parameters))
            }
            .map_err(|e| failed(WHAT, e))?;
            Ok((made, [wrote, flowed, clock.elapsed() - wrote]))
        }

        fn between(&mut self, key: &Key, (a, b): (&Held, &Held), t: f64) -> Result<Held> {
            let (made, spent) = self.make(key, (a, b), t)?;
            let clock = Instant::now();
            let made = match &self.halves {
                None => made,
                Some(h) => {
                    let half = buffer(&h.pool, WHAT)?;
                    h.transfer.run(&made, &half, Matrix::Bt709, WHAT)?;
                    half
                }
            };
            let out = self.rest(&made, (a, b), t)?;
            told(spent, clock);
            Ok(Held::new(
                out,
                (&self.gpu.device, &self.gpu.queue),
                self.gpu.id,
            ))
        }

        fn rest(
            &self,
            made: &CVPixelBuffer,
            (a, b): (&Held, &Held),
            t: f64,
        ) -> Result<wgpu::Buffer> {
            let gpu = &self.gpu;
            let pair = self.pair.as_ref().expect("a pair");
            let flows = match (&pair.flow, &self.flowing) {
                (Some(flow), Some(f)) => {
                    // SAFETY: the live flow of the pair.
                    let both = unsafe { [flow.forwardFlow(), flow.backwardFlow()] };
                    Some((both, (f.format.1, f.format.2)))
                }
                _ => None,
            };
            let (made, flows) = crate::compute::checked(&gpu.device, WHAT, || {
                let made = imported(gpu, made, Use::Read, WHAT)?;
                let flows = match &flows {
                    None => None,
                    Some(([forward, backward], format)) => Some([
                        imported_as(gpu, forward, *format, Use::Read, FLOW)?,
                        imported_as(gpu, backward, *format, Use::Read, FLOW)?,
                    ]),
                };
                Ok((made, flows))
            })?;
            let view = |t: &wgpu::Texture| t.create_view(&Default::default());
            let (w, h) = self.size;
            let (warp, (fw, fh), views) = match &flows {
                None => (0, (w, h), [view(&made), view(&made), view(&made)]),
                Some([f, b]) => (1, (f.width(), f.height()), [view(&made), view(f), view(b)]),
            };
            let count = w * h;
            let out = gpu.buffer(count as usize * crate::screen::held::RGBAF32);
            let pipe = gpu.pipe("retime rest", || include_str!("rest.wgsl").into());
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                let p = gpu.uniform(&[w, h, count, (t as f32).to_bits(), fw, fh, warp]);
                let resources = vec![
                    wgpu::BindingResource::TextureView(&views[0]),
                    wgpu::BindingResource::TextureView(&views[1]),
                    wgpu::BindingResource::TextureView(&views[2]),
                    a.buffer().as_entire_binding(),
                    b.buffer().as_entire_binding(),
                    out.as_entire_binding(),
                ];
                gpu.dispatch_bound(&mut pass, &pipe, p, resources, count.div_ceil(256));
            }
            gpu.flush();
            let done = gpu.queue.submit([encoder.finish()]);
            gpu.wait_for(done)?;
            Ok(out)
        }
    }

    fn told([wrote, flowed, processed]: [Duration; 3], clock: Instant) {
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        crate::debug!(
            "interpolate",
            "macOS: pair in {:.1} ms, of it flow in {:.1} ms, processed in {:.1} ms, rest in {:.1} ms",
            ms(wrote),
            ms(flowed),
            ms(processed),
            ms(clock.elapsed())
        );
    }

    fn mean(
        flow: &CVPixelBuffer,
        (w, h): (u32, u32),
        format: wgpu::TextureFormat,
        (xs, ys): &Region,
    ) -> Result<[f32; 2]> {
        let (fw, fh) = (CVPixelBufferGetWidth(flow), CVPixelBufferGetHeight(flow));
        let scale = [w as f32 / fw as f32, h as f32 / fh as f32];
        let step = format.block_copy_size(None).unwrap_or(4) as usize;
        let read = CVPixelBufferLockFlags::ReadOnly;
        // SAFETY: a live buffer of the flow.
        if unsafe { CVPixelBufferLockBaseAddress(flow, read) } != kCVReturnSuccess {
            return Err(Error::Invalid(format!("{FLOW}: a buffer can't be read")));
        }
        let (base, row) = (
            CVPixelBufferGetBaseAddress(flow).cast::<u8>(),
            CVPixelBufferGetBytesPerRow(flow),
        );
        let half =
            |b: &[u8]| exr::prelude::f16::from_bits(u16::from_le_bytes([b[0], b[1]])).to_f32();
        let single = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let mut sum = [0.0_f64; 2];
        let mut n = 0_u32;
        if !base.is_null() {
            // SAFETY: the locked buffer has `fh` rows of `row` bytes from `base`.
            let bytes = unsafe { std::slice::from_raw_parts(base, row * fh) };
            for y in 0..fh {
                if !ys.contains(&(((y as f32 + 0.5) * scale[1]) as u32)) {
                    continue;
                }
                for x in 0..fw {
                    if !xs.contains(&(((x as f32 + 0.5) * scale[0]) as u32)) {
                        continue;
                    }
                    let p = &bytes[y * row + x * step..];
                    let v = match format {
                        wgpu::TextureFormat::Rg32Float => [single(p), single(&p[4..])],
                        _ => [half(p), half(&p[2..])],
                    };
                    sum[0] += f64::from(v[0] * scale[0]);
                    sum[1] += f64::from(v[1] * scale[1]);
                    n += 1;
                }
            }
        }
        // SAFETY: the lock that this function took above.
        unsafe { CVPixelBufferUnlockBaseAddress(flow, read) };
        if n == 0 {
            return Err(Error::Invalid(format!("{FLOW}: no values in the region")));
        }
        Ok(sum.map(|s| (s / f64::from(n)) as f32))
    }

    fn session() -> std::sync::MutexGuard<'static, Option<Session>> {
        SESSION.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn between(
        key: &Key,
        (a, b): (&Held, &Held),
        size: (u32, u32),
        t: f64,
        flow: bool,
    ) -> Result<Held> {
        let mut slot = session();
        if slot
            .as_ref()
            .is_none_or(|s| s.size != size || s.flowing.is_some() != flow)
        {
            *slot = None;
            *slot = Some(Session::open(size, flow)?);
        }
        slot.as_mut().expect("a session").between(key, (a, b), t)
    }

    pub(super) fn flow(region: Region) -> Result<(String, [[f32; 2]; 2])> {
        let slot = session();
        let (s, flow, flowing) = slot
            .as_ref()
            .and_then(|s| Some((s, s.pair.as_ref()?.flow.as_ref()?, s.flowing.as_ref()?)))
            .ok_or_else(|| Error::Invalid(format!("{FLOW}: no flow of a pair of frames yet")))?;
        // SAFETY: the live flow of the pair.
        let (forward, backward) = unsafe { (flow.forwardFlow(), flow.backwardFlow()) };
        let told = format!(
            "{}x{} as {}",
            CVPixelBufferGetWidth(&forward),
            CVPixelBufferGetHeight(&forward),
            fourcc(flowing.format.0)
        );
        let format = flowing.format.2;
        Ok((
            told,
            [
                mean(&forward, s.size, format, &region)?,
                mean(&backward, s.size, format, &region)?,
            ],
        ))
    }

    pub(super) fn flow_spent() -> Duration {
        session().as_ref().map_or(Duration::ZERO, |s| s.flow_spent)
    }

    pub(super) fn release() {
        *session() = None;
    }
}
