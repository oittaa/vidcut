use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use vidcut_project::export::notes::Decoding;

use crate::error::{Context, Error, Result};
use crate::ffmpeg::{self, codec, filter, format, frame, media, software::scaling};
use vidcut_project::model::{Media, MediaFile};
use vidcut_project::time::Rational;

#[derive(Clone, Copy)]
pub struct Sequence<'a> {
    pub pattern: &'a Path,
    pub first: u64,
    pub rate: Rational,
}

pub mod braw;
pub(crate) mod dng;
mod exr;
mod openexr;
pub use exr::exr_floats;
pub(crate) mod standalone;

pub trait Decoder {
    fn send_packet(&mut self, packet: &ffmpeg::Packet) -> std::result::Result<(), ffmpeg::Error>;
    fn receive_frame(&mut self, frame: &mut frame::Frame)
    -> std::result::Result<(), ffmpeg::Error>;
    fn send_eof(&mut self) -> std::result::Result<(), ffmpeg::Error>;
}

impl Decoder for ffmpeg::decoder::Audio {
    fn send_packet(&mut self, packet: &ffmpeg::Packet) -> std::result::Result<(), ffmpeg::Error> {
        ffmpeg::decoder::Opened::send_packet(self, packet)
    }

    fn receive_frame(
        &mut self,
        frame: &mut frame::Frame,
    ) -> std::result::Result<(), ffmpeg::Error> {
        ffmpeg::decoder::Opened::receive_frame(self, frame)
    }

    fn send_eof(&mut self) -> std::result::Result<(), ffmpeg::Error> {
        ffmpeg::decoder::Opened::send_eof(self)
    }
}

struct CachedDngFrame {
    handle: Arc<dng::BayerPlaneHandle>,
    pts: Option<i64>,
    dts: Option<i64>,
    duration: i64,
}

#[derive(Default)]
struct DngDecodeState {
    raw: Option<vidcut_project::camera_raw::ResolvedCameraRaw>,
    bayer: dng::BayerCache,
    last_meta: Option<dng::DngMeta>,
    last_hash: Option<u64>,
    cached: Option<CachedDngFrame>,
}

impl DngDecodeState {
    fn resolve(
        &self,
        meta: &dng::DngMeta,
    ) -> (
        vidcut_project::camera_raw::RawDecodeQuality,
        vidcut_project::camera_raw::CinemaDngSettings,
    ) {
        if let Some(raw) = &self.raw
            && let vidcut_project::camera_raw::ResolvedRawParams::CinemaDng(s) = &raw.params
        {
            return (raw.decode_quality, s.clone());
        }
        (
            vidcut_project::camera_raw::RawDecodeQuality::Full,
            dng::raw_info_of(meta).default_dng(),
        )
    }
}

const HEVC_HDR10PLUS_KEPT: usize = 256;

struct HevcHdr10PlusState {
    nal_length_size: Option<usize>,
    packets: vidcut_base::lru::Lru<(u8, i64), bool, HEVC_HDR10PLUS_KEPT>,
}

pub struct VideoDecoder {
    decoder: ffmpeg::decoder::Video,
    exr: Option<openexr::Planes>,
    dng: Option<DngDecodeState>,
    hevc_hdr10plus: Option<HevcHdr10PlusState>,
    reshaper: Option<crate::dovi::Reshaper>,
}

impl VideoDecoder {
    pub(crate) fn open(
        ctx: codec::context::Context,
        codec: Option<ffmpeg::Codec>,
    ) -> std::result::Result<Self, ffmpeg::Error> {
        Self::open_with_raw(ctx, codec, None, dng::BayerCache::default())
    }

    pub(crate) fn open_with_raw(
        mut ctx: codec::context::Context,
        codec: Option<ffmpeg::Codec>,
        raw: Option<vidcut_project::camera_raw::ResolvedCameraRaw>,
        bayer: dng::BayerCache,
    ) -> std::result::Result<Self, ffmpeg::Error> {
        let exr = match codec {
            Some(_) => None,
            None => openexr::Planes::take(&mut ctx),
        };
        let is_tiff = codec.is_none() && exr.is_none() && ctx.id() == codec::Id::TIFF;
        let is_hevc = ctx.id() == codec::Id::HEVC;
        let hevc_hdr10plus = is_hevc.then(|| {
            // SAFETY: reads static extradata buffer on the unopened decoder context.
            let extra = unsafe {
                let raw = &*ctx.as_ptr();
                if raw.extradata.is_null() || raw.extradata_size <= 0 {
                    &[][..]
                } else {
                    std::slice::from_raw_parts(raw.extradata, raw.extradata_size as usize)
                }
            };
            HevcHdr10PlusState {
                nal_length_size: crate::hdr::hevc_nal_length_size(extra),
                packets: vidcut_base::lru::Lru::new(),
            }
        });
        let decoder = match codec {
            Some(codec) => ctx.decoder().open_as(codec)?.video()?,
            None => ctx.decoder().video()?,
        };
        let reshaper = crate::hdr::dolby_vision(&codec::Parameters::from(&decoder))
            .is_some_and(vidcut_project::model::DolbyVision::needs_reshaping)
            .then(Default::default);
        let dng = is_tiff.then_some(DngDecodeState {
            raw,
            bayer,
            ..DngDecodeState::default()
        });
        Ok(Self {
            decoder,
            exr,
            dng,
            hevc_hdr10plus,
            reshaper,
        })
    }

    pub(crate) fn whole_frames(mut self) -> Self {
        if let Some(exr) = &mut self.exr {
            exr.whole_frames();
        }
        self
    }

    pub(crate) fn id(&self) -> codec::Id {
        match self.exr {
            Some(_) => codec::Id::EXR,
            None => self.decoder.id(),
        }
    }

    pub fn flush(&mut self) {
        self.decoder.flush();
        if let Some(dng) = &mut self.dng {
            dng.cached = None;
        }
        if let Some(state) = &mut self.hevc_hdr10plus {
            state.packets = vidcut_base::lru::Lru::new();
        }
    }

    pub(crate) fn as_mut_ptr(&mut self) -> *mut ffmpeg::ffi::AVCodecContext {
        // SAFETY: only the pointer; the caller writes through it between packets.
        unsafe { self.decoder.as_mut_ptr() }
    }
}

impl std::ops::Deref for VideoDecoder {
    type Target = ffmpeg::decoder::Video;

    fn deref(&self) -> &Self::Target {
        &self.decoder
    }
}

impl Decoder for VideoDecoder {
    fn send_packet(&mut self, packet: &ffmpeg::Packet) -> std::result::Result<(), ffmpeg::Error> {
        let mut cleaned_dng: Option<ffmpeg::Packet> = None;
        if let Some(dng_state) = &mut self.dng {
            dng_state.cached = None;
            if let Some(bytes) = packet.data() {
                dng_state.last_meta = dng::parse_dng_meta(bytes);
                if dng_state.last_meta.is_some() {
                    let hash = dng::packet_hash(bytes);
                    dng_state.last_hash = Some(hash);
                    if let Some(hit) = dng::cached_bayer_plane(&dng_state.bayer, hash) {
                        dng_state.cached = Some(CachedDngFrame {
                            handle: hit,
                            pts: packet.pts(),
                            dts: packet.dts(),
                            duration: packet.duration(),
                        });
                        return Ok(());
                    }
                    if let Some(stripped) = dng::strip_dng_wb_tags(bytes) {
                        let mut p = ffmpeg::Packet::copy(&stripped);
                        p.set_pts(packet.pts());
                        p.set_dts(packet.dts());
                        p.set_duration(packet.duration());
                        p.set_stream(packet.stream());
                        cleaned_dng = Some(p);
                    }
                } else {
                    dng_state.last_hash = None;
                }
            }
        }
        if let Some(cleaned) = &cleaned_dng {
            return self.decoder.send_packet(cleaned);
        }
        let res = match &self.exr {
            Some(exr) => self.decoder.send_packet(&exr.packet(packet)?),
            None => self.decoder.send_packet(packet),
        };
        if res.is_ok()
            && let Some(state) = &mut self.hevc_hdr10plus
        {
            let has = packet
                .data()
                .is_some_and(|d| crate::hdr::hevc_packet_has_hdr10plus(d, state.nal_length_size));
            if let Some(pts) = packet.pts() {
                state.packets.insert((0, pts), has);
            }
            if let Some(dts) = packet.dts() {
                state.packets.insert((1, dts), has);
            }
        }
        res
    }

    fn receive_frame(
        &mut self,
        frame: &mut frame::Frame,
    ) -> std::result::Result<(), ffmpeg::Error> {
        if let Some(dng_state) = &mut self.dng
            && let Some(cached) = dng_state.cached.take()
            && let Some(meta) = &dng_state.last_meta
        {
            let (quality, settings) = dng_state.resolve(meta);
            if let Some(mut out) = dng::develop_cached(&cached.handle, meta, quality, &settings) {
                // SAFETY: sets timestamp metadata on freshly built frame and moves it into caller's frame.
                unsafe {
                    let o = &mut *out.as_mut_ptr();
                    o.pts = cached.pts.unwrap_or(ffmpeg::ffi::AV_NOPTS_VALUE);
                    o.pkt_dts = cached.dts.unwrap_or(ffmpeg::ffi::AV_NOPTS_VALUE);
                    o.best_effort_timestamp = o.pts;
                    o.duration = cached.duration;
                    ffmpeg::ffi::av_frame_unref(frame.as_mut_ptr());
                    ffmpeg::ffi::av_frame_move_ref(frame.as_mut_ptr(), out.as_mut_ptr());
                }
                return Ok(());
            }
        }
        self.decoder.receive_frame(frame)?;
        if let Some(dng_state) = &self.dng
            && let Some(meta) = &dng_state.last_meta
        {
            // SAFETY: inspects pixel format of decoded video frame.
            let pix = format::Pixel::from(unsafe {
                std::mem::transmute::<i32, ffmpeg::ffi::AVPixelFormat>((*frame.as_ptr()).format)
            });
            if dng::is_bayer_pixel(pix) {
                let mut bayer = frame::Video::empty();
                // SAFETY: moves decoded Bayer frame into temporary Video wrapper for development.
                unsafe {
                    ffmpeg::ffi::av_frame_move_ref(bayer.as_mut_ptr(), frame.as_mut_ptr());
                }
                let (quality, settings) = dng_state.resolve(meta);
                let developed = dng::develop_from_frame(
                    &bayer,
                    meta,
                    quality,
                    &settings,
                    dng_state.last_hash,
                    &dng_state.bayer,
                )
                .unwrap_or(bayer);
                // SAFETY: moves developed RGBAF32LE frame back into caller's frame.
                unsafe {
                    let mut dev = developed;
                    ffmpeg::ffi::av_frame_move_ref(frame.as_mut_ptr(), dev.as_mut_ptr());
                }
            }
        }
        if let Some(state) = &mut self.hevc_hdr10plus
            // SAFETY: checks whether FFmpeg attached dynamic HDR10+ side data on `frame`.
            && unsafe {
                !ffmpeg::ffi::av_frame_get_side_data(
                    frame.as_ptr(),
                    ffmpeg::ffi::AVFrameSideDataType::AV_FRAME_DATA_DYNAMIC_HDR_PLUS,
                )
                .is_null()
            }
        {
            // SAFETY: reads timestamps copied from the source packet onto `frame`.
            let (pts, dts) = unsafe {
                let raw = &*frame.as_ptr();
                (raw.pts, raw.pkt_dts)
            };
            let keep = (pts != ffmpeg::ffi::AV_NOPTS_VALUE)
                .then(|| state.packets.get(&(0, pts)).copied())
                .flatten()
                .or_else(|| {
                    (dts != ffmpeg::ffi::AV_NOPTS_VALUE)
                        .then(|| state.packets.get(&(1, dts)).copied())
                        .flatten()
                });
            if keep == Some(false) {
                // SAFETY: removes stale HDR10+ side data carried over by the HEVC decoder.
                unsafe {
                    ffmpeg::ffi::av_frame_remove_side_data(
                        frame.as_mut_ptr(),
                        ffmpeg::ffi::AVFrameSideDataType::AV_FRAME_DATA_DYNAMIC_HDR_PLUS,
                    );
                }
            }
        }
        if let Some(reshaper) = &mut self.reshaper {
            let mut video = frame::Video::empty();
            // SAFETY: moves the decoded frame into a Video for the reshaping.
            unsafe {
                ffmpeg::ffi::av_frame_move_ref(video.as_mut_ptr(), frame.as_mut_ptr());
            }
            if let Err(err) = reshaper.reshape(&mut video) {
                return Err(match err {
                    Error::Ffmpeg { source, .. } => source,
                    _ => ffmpeg::Error::InvalidData,
                });
            }
            // SAFETY: moves the reshaped frame back into the caller's frame.
            unsafe {
                ffmpeg::ffi::av_frame_move_ref(frame.as_mut_ptr(), video.as_mut_ptr());
            }
        }
        if self.id() == codec::Id::HEVC {
            use ffmpeg::ffi::AVFrameSideDataType as Sd;
            // SAFETY: removes the Dolby Vision data that the HEVC decoder repeats on a frame without an RPU of its own.
            unsafe {
                let raw = frame.as_mut_ptr();
                let own = Sd::AV_FRAME_DATA_DOVI_RPU_BUFFER;
                if ffmpeg::ffi::av_frame_get_side_data(raw, own).is_null() {
                    ffmpeg::ffi::av_frame_remove_side_data(raw, Sd::AV_FRAME_DATA_DOVI_METADATA);
                }
            }
        }
        Ok(())
    }

    fn send_eof(&mut self) -> std::result::Result<(), ffmpeg::Error> {
        self.decoder.send_eof()
    }
}

pub const AUDIO_GAP: f64 = 0.002;

pub(crate) const AUDIO_GAP_BOUND: f64 = 1.0;

pub const DAMAGED_IN_A_ROW: u32 = 100;

const REWIND_SCAN_BYTES: i64 = 8 * 1024 * 1024;

pub(crate) fn file_end(
    start: Option<f64>,
    duration: Option<f64>,
    origin: Option<f64>,
) -> Option<f64> {
    let duration = duration.filter(|d| *d > 0.0)?;
    Some(start.or(origin)? + duration)
}

pub fn audio_gap(next: f64, t: f64, end: Option<f64>) -> f64 {
    let jump = t - next;
    if jump <= AUDIO_GAP {
        return 0.0;
    }
    match end {
        Some(end) if t <= end => jump,
        Some(_) => 0.0,
        None if jump <= AUDIO_GAP_BOUND => jump,
        None => 0.0,
    }
}

pub(crate) fn stream_origin(start_pts: i64, tick: f64) -> Option<f64> {
    (start_pts != ffmpeg::ffi::AV_NOPTS_VALUE).then_some(start_pts as f64 * tick)
}

fn opt_av_time(ts: i64) -> Option<f64> {
    (ts != ffmpeg::ffi::AV_NOPTS_VALUE).then_some(ts as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE))
}

pub fn container_end(input: &format::context::Input, stream_start: i64, tick: f64) -> Option<f64> {
    let (start, duration) = unsafe {
        let ctx = &*input.as_ptr();
        (opt_av_time(ctx.start_time), opt_av_time(ctx.duration))
    };
    file_end(start, duration, stream_origin(stream_start, tick))
}

pub fn send_packet(decoder: &mut impl Decoder, packet: &ffmpeg::Packet) -> Result<()> {
    match decoder.send_packet(packet) {
        Ok(()) | Err(ffmpeg::Error::InvalidData) => Ok(()),
        Err(e) => Err(Error::Ffmpeg {
            context: "sending packet to decoder".into(),
            source: e,
        }),
    }
}

pub fn decode_stream<F, D>(
    input: &mut format::context::Input,
    index: usize,
    decoder: &mut D,
    frame: &mut F,
    mut each: impl FnMut(&F) -> Result<()>,
) -> Result<()>
where
    F: std::ops::DerefMut<Target = frame::Frame>,
    D: Decoder,
{
    let mut damaged = 0;
    let mut drain = |decoder: &mut D, frame: &mut F| loop {
        crate::cancel::stop()?;
        crate::first::wait()?;
        match decoder.receive_frame(frame) {
            Ok(()) => {
                damaged = 0;
                each(frame)?
            }
            Err(ffmpeg::Error::InvalidData) if damaged < DAMAGED_IN_A_ROW => damaged += 1,
            Err(
                ffmpeg::Error::Eof
                | ffmpeg::Error::Other {
                    errno: ffmpeg::util::error::EAGAIN,
                },
            ) => return Ok(()),
            Err(e) => {
                return Err(Error::Ffmpeg {
                    context: "decoding".into(),
                    source: e,
                });
            }
        }
    };
    for (s, packet) in input.packets() {
        crate::cancel::stop()?;
        if s.index() == index {
            send_packet(decoder, &packet)?;
            drain(decoder, frame)?;
        }
    }
    decoder.send_eof().ctx(|| "flushing decoder".into())?;
    drain(decoder, frame)
}

#[derive(Debug, Clone)]
pub struct RawInput(pub vidcut_project::camera_raw::ResolvedCameraRaw);

impl PartialEq for RawInput {
    fn eq(&self, other: &Self) -> bool {
        rmp_serde::to_vec_named(&self.0).ok() == rmp_serde::to_vec_named(&other.0).ok()
    }
}

impl Eq for RawInput {}

impl std::hash::Hash for RawInput {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        if let Ok(bytes) = rmp_serde::to_vec_named(&self.0) {
            bytes.hash(state);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Input {
    File {
        path: MediaFile,
        rate: Option<Rational>,
        raw: Option<RawInput>,
    },
    Sequence {
        pattern: MediaFile,
        first: u64,
        rate: Rational,
        raw: Option<RawInput>,
    },
}

pub fn ffmpeg_rate(rate: Rational) -> ffmpeg::Rational {
    let (mut num, mut den) = (0, 0);
    // SAFETY: av_reduce writes only the two integers that it is given.
    unsafe {
        ffmpeg::ffi::av_reduce(
            &mut num,
            &mut den,
            rate.num(),
            rate.den(),
            i64::from(i32::MAX),
        )
    };
    match num > 0 {
        true => ffmpeg::Rational(num, den),
        false => ffmpeg::Rational(1, i32::MAX),
    }
}

impl Input {
    pub fn file(path: &Path) -> Self {
        Input::File {
            path: path.into(),
            rate: None,
            raw: None,
        }
    }

    pub fn of(file: &MediaFile, sequence: Option<Sequence<'_>>, rate: Option<Rational>) -> Self {
        match sequence {
            Some(seq) => Input::Sequence {
                pattern: MediaFile {
                    path: seq.pattern.to_path_buf(),
                    ..file.clone()
                },
                first: seq.first,
                rate: seq.rate,
                raw: None,
            },
            None => Input::File {
                path: file.clone(),
                rate,
                raw: None,
            },
        }
    }

    pub fn with_raw(mut self, raw: Option<vidcut_project::camera_raw::ResolvedCameraRaw>) -> Self {
        let wrapped = raw.map(RawInput);
        match &mut self {
            Input::File { raw: r, .. } | Input::Sequence { raw: r, .. } => *r = wrapped,
        }
        self
    }

    pub(crate) fn raw(&self) -> Option<&vidcut_project::camera_raw::ResolvedCameraRaw> {
        match self {
            Input::File { raw, .. } | Input::Sequence { raw, .. } => raw.as_ref().map(|r| &r.0),
        }
    }

    pub(crate) fn raw_input(&self) -> Option<RawInput> {
        match self {
            Input::File { raw, .. } | Input::Sequence { raw, .. } => raw.clone(),
        }
    }

    pub fn of_media(m: &Media) -> Self {
        let rate = m.info.video.as_ref().map(|v| v.fps);
        match (m.info.video.as_ref(), m.sequence.as_ref()) {
            (Some(v), Some(s)) => {
                let pattern = m.path.parent().unwrap_or(Path::new("")).join(&s.pattern);
                Self::of(
                    &m.file(),
                    Some(Sequence {
                        pattern: &pattern,
                        first: s.first,
                        rate: v.fps,
                    }),
                    rate,
                )
            }
            _ => Self::of(&m.file(), None, rate),
        }
    }

    pub fn path(&self) -> &Path {
        match self {
            Input::File { path, .. } => path,
            Input::Sequence { pattern, .. } => pattern,
        }
    }

    pub fn rate(&self) -> Option<ffmpeg::Rational> {
        match self {
            Input::File { rate, .. } => rate.map(ffmpeg_rate),
            Input::Sequence { rate, .. } => Some(ffmpeg_rate(*rate)),
        }
    }

    pub fn open(&self) -> Result<format::context::Input> {
        let mut input = self.open_header()?;
        find_stream_info(&mut input, self.path())?;
        Ok(input)
    }

    pub(crate) fn open_header(&self) -> Result<format::context::Input> {
        crate::init();
        match self {
            Input::File { path, .. } => open_file_header(path),
            Input::Sequence {
                pattern,
                first,
                rate,
                ..
            } => open_sequence(pattern, *first, *rate),
        }
    }
}

pub(crate) fn find_stream_info(input: &mut format::context::Input, path: &Path) -> Result<()> {
    // SAFETY: an open input's context.
    let ret =
        unsafe { ffmpeg::ffi::avformat_find_stream_info(input.as_mut_ptr(), std::ptr::null_mut()) };
    if ret < 0 {
        return Err(Error::Ffmpeg {
            context: format!("opening {}", path.display()),
            source: ffmpeg::Error::from(ret),
        });
    }
    Ok(())
}

pub fn open_file(path: &Path) -> Result<format::context::Input> {
    let mut input = open_file_header(path)?;
    find_stream_info(&mut input, path)?;
    Ok(input)
}

fn open_file_header(path: &Path) -> Result<format::context::Input> {
    if vidcut_system::dirs::from_another_system(path) {
        return Err(Error::Invalid(format!(
            "{} is a path on another kind of system: relink the media",
            path.display()
        )));
    }
    let what = || format!("opening {}", path.display());
    let file = std::fs::File::open(path).map_err(|e| Error::Invalid(format!("{}: {e}", what())))?;
    let mut io = format::context::StreamIo::from_read_seek(file).ctx(what)?;
    let name = std::ffi::CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| Error::Invalid(format!("{}: a NUL in the name", path.display())))?;
    // SAFETY: a new context that reads through `io`, which the wrapped input keeps.
    unsafe {
        let mut ctx = ffmpeg::ffi::avformat_alloc_context();
        if ctx.is_null() {
            return Err(Error::Invalid(format!("{}: no memory", what())));
        }
        (*ctx).pb = io.as_mut_ptr();
        (*ctx).flags |= ffmpeg::ffi::AVFMT_FLAG_CUSTOM_IO;
        let ret = ffmpeg::ffi::avformat_open_input(
            &mut ctx,
            name.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
        );
        if ret < 0 {
            return Err(Error::Ffmpeg {
                context: what(),
                source: ffmpeg::Error::from(ret),
            });
        }
        Ok(format::context::Input::wrap_with_custom_io(ctx, io))
    }
}

fn open_sequence(pattern: &Path, first: u64, rate: Rational) -> Result<format::context::Input> {
    let what = || format!("opening {}", pattern.display());
    let mut options = ffmpeg::Dictionary::new();
    options.set("pattern_type", "sequence");
    options.set("start_number", &first.to_string());
    options.set("start_number_range", "1");
    let rate = ffmpeg_rate(rate);
    options.set(
        "framerate",
        &format!("{}/{}", rate.numerator(), rate.denominator()),
    );
    let path = std::ffi::CString::new(pattern.as_os_str().as_encoded_bytes())
        .map_err(|_| Error::Invalid(format!("{}: a NUL in the name", pattern.display())))?;
    unsafe {
        let image2 = ffmpeg::ffi::av_find_input_format(c"image2".as_ptr());
        let mut ctx = std::ptr::null_mut();
        let mut opts = options.disown();
        let ret = ffmpeg::ffi::avformat_open_input(&mut ctx, path.as_ptr(), image2, &mut opts);
        drop(ffmpeg::Dictionary::own(opts));
        if ret < 0 {
            return Err(Error::Ffmpeg {
                context: what(),
                source: ffmpeg::Error::from(ret),
            });
        }
        Ok(format::context::Input::wrap(ctx))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reading {
    Stream,
    Frames,
}

pub struct VideoReader {
    source: Input,
    reading: Reading,
    input: Option<format::context::Input>,
    stream: usize,
    time_base: ffmpeg::Rational,
    start_pts: Option<i64>,
    decoder: Option<VideoDecoder>,
    braw: Option<braw::BrawReader>,
    draining: bool,
    min_pts: Option<i64>,
    pending: Option<frame::Video>,
    packet: Option<ffmpeg::Packet>,
    first_pts: Option<i64>,
    first_dts: Option<i64>,
    rewind_reopens: bool,
    rotation: u16,
    first_props: Option<FrameProps>,
    deinterlacer: Option<Deinterlacer>,
    caches: crate::MediaCaches,
    interlaced: bool,
    skipped: Option<frame::Video>,
    gpu: Option<crate::hw::GpuDecoder>,
    kind: Option<crate::hw::Kind>,
    decoding: Arc<Decoding>,
    standalone: Option<standalone::Standalone>,
    color_space: vidcut_project::model::ColorSpace,
    wide_gamut: bool,
    #[cfg(test)]
    reopens: usize,
    _open: Opened,
}

static OPEN: AtomicUsize = AtomicUsize::new(0);

fn open_readers() -> usize {
    OPEN.load(Ordering::Relaxed)
}

struct Opened(PathBuf);

impl Opened {
    fn new(path: PathBuf) -> Self {
        OPEN.fetch_add(1, Ordering::Relaxed);
        Self(path)
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        let left = OPEN.fetch_sub(1, Ordering::Relaxed) - 1;
        vidcut_log::debug!(
            "closed on {}: {} ({left} readers open)",
            thread_name(),
            self.0.display()
        );
    }
}

fn thread_name() -> String {
    std::thread::current()
        .name()
        .unwrap_or("a thread")
        .to_string()
}

fn c_name(p: *const std::ffi::c_char) -> Option<String> {
    // SAFETY: FFmpeg's static names, or null.
    (!p.is_null()).then(|| {
        unsafe { std::ffi::CStr::from_ptr(p) }
            .to_string_lossy()
            .into_owned()
    })
}

pub(crate) fn deinterlacer(pixel: format::Pixel) -> &'static str {
    match pixel {
        format::Pixel::CUDA => "bwdif_cuda",
        format::Pixel::VULKAN => "bwdif_vulkan",
        _ => "bwdif",
    }
}

pub(crate) fn deinterlacing(
    f: &frame::Video,
    time_base: ffmpeg::Rational,
    reading: Reading,
) -> Result<crate::hw::GpuGraph> {
    let sar = f.aspect_ratio();
    let mut graph = crate::hw::GpuGraph::for_reading(reading);
    let find =
        |name: &str| filter::find(name).ok_or_else(|| Error::Invalid(format!("no {name} filter")));
    if crate::hw::on_gpu(f) {
        // SAFETY: reads the frame's own field.
        let frames = unsafe { (*f.as_ptr()).hw_frames_ctx };
        if frames.is_null() {
            return Err(Error::Invalid("GPU frames without a frames context".into()));
        }
        crate::cuda::add_source(
            &mut graph,
            c"in",
            ffmpeg::ffi::AVPixelFormat::from(f.format()),
            (f.width(), f.height()),
            (time_base.into(), sar),
            frames,
        )?;
    } else {
        let args = format!(
            "video_size={}x{}:pix_fmt={}:time_base={}/{}:pixel_aspect={}/{}",
            f.width(),
            f.height(),
            ffmpeg::ffi::AVPixelFormat::from(f.format()) as i32,
            time_base.numerator(),
            time_base.denominator(),
            sar.numerator().max(1),
            sar.denominator().max(1)
        );
        graph
            .add(&find("buffer")?, "in", &args)
            .ctx(|| "creating deinterlacer source".into())?;
    }
    graph
        .add(&find("buffersink")?, "out", "")
        .ctx(|| "creating deinterlacer sink".into())?;
    let spec = format!(
        "{}=mode=send_frame:parity=auto:deint=interlaced",
        deinterlacer(f.format())
    );
    graph.parse_filters(&spec)?;
    graph.validate().ctx(|| format!("configuring {spec}"))?;
    Ok(graph)
}

struct Deinterlacer {
    graph: Option<crate::hw::GpuGraph>,
    time_base: ffmpeg::Rational,
    reading: Reading,
    verdicts: crate::hw::deinterlace::VerdictCache,
    input: (u32, u32, format::Pixel),
    gpu_failed: bool,
    flushed: bool,
    done: bool,
}

impl Deinterlacer {
    fn new(
        time_base: ffmpeg::Rational,
        reading: Reading,
        verdicts: crate::hw::deinterlace::VerdictCache,
    ) -> Self {
        Self {
            graph: None,
            time_base,
            reading,
            verdicts,
            input: (0, 0, format::Pixel::None),
            gpu_failed: false,
            flushed: false,
            done: false,
        }
    }

    fn takes(&self, f: &frame::Video) -> bool {
        let facts = crate::route::Facts::deinterlacing(f, self.gpu_failed, &self.verdicts);
        crate::route::plan(&facts) != crate::route::Route::Whole
    }

    fn build(&mut self, f: &frame::Video) -> Result<()> {
        self.graph = Some(deinterlacing(f, self.time_base, self.reading)?);
        self.input = (f.width(), f.height(), f.format());
        Ok(())
    }

    fn push(&mut self, f: Option<&frame::Video>) -> Result<()> {
        let Some(f) = f else {
            if let Some(g) = self.graph.as_mut() {
                g.get("in")
                    .expect("source")
                    .source()
                    .flush()
                    .ctx(|| "flushing the deinterlacer".into())?;
            } else {
                self.done = true;
            }
            self.flushed = true;
            return Ok(());
        };
        let down;
        let f = if self.takes(f) {
            f
        } else {
            down = crate::hw::to_read(f)?;
            &down
        };
        if self.graph.is_none() || self.input != (f.width(), f.height(), f.format()) {
            match self.build(f) {
                Err(e) if crate::hw::on_gpu(f) => {
                    vidcut_log::debug!(
                        "{:?} frames come down to be deinterlaced: {} won't build: {e}",
                        f.format(),
                        deinterlacer(f.format())
                    );
                    self.gpu_failed = true;
                    return self.push(Some(f));
                }
                built => built?,
            }
        }
        self.graph
            .as_mut()
            .expect("built")
            .get("in")
            .expect("source")
            .source()
            .add(f)
            .ctx(|| "deinterlacing".into())
    }

    fn pull(&mut self) -> Result<Option<frame::Video>> {
        let Some(g) = self.graph.as_mut() else {
            return Ok(None);
        };
        let mut sink = g.get("out").expect("sink");
        let mut out = frame::Video::empty();
        match sink.sink().frame(&mut out) {
            Ok(()) => {
                let tb = sink.sink().time_base();
                let pts = out.pts().map(|p| unsafe {
                    ffmpeg::ffi::av_rescale_q(p, tb.into(), self.time_base.into())
                });
                out.set_pts(pts);
                Ok(Some(out))
            }
            Err(ffmpeg::Error::Eof) => {
                self.done = true;
                Ok(None)
            }
            Err(ffmpeg::Error::Other {
                errno: ffmpeg::util::error::EAGAIN,
            }) => Ok(None),
            Err(e) => Err(Error::Ffmpeg {
                context: "deinterlacing".into(),
                source: e,
            }),
        }
    }
}

pub(crate) fn gpu_decoder(id: codec::Id, kind: crate::hw::Kind) -> Option<ffmpeg::Codec> {
    use ffmpeg::ffi;
    let id: ffi::AVCodecID = id.into();
    let mut opaque = std::ptr::null_mut();
    // SAFETY: FFmpeg's codecs and their hardware configs are static; both lists end with null.
    unsafe {
        loop {
            let c = ffi::av_codec_iterate(&mut opaque);
            if c.is_null() {
                return None;
            }
            let wrapper = (*c).capabilities & ffi::AV_CODEC_CAP_HARDWARE as i32 != 0;
            if (*c).id != id || ffi::av_codec_is_decoder(c) == 0 || wrapper {
                continue;
            }
            for i in 0.. {
                let cfg = ffi::avcodec_get_hw_config(c, i);
                if cfg.is_null() {
                    break;
                }
                let by_device = ffi::AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as i32;
                if (*cfg).device_type == kind.device_type() && (*cfg).methods & by_device != 0 {
                    return Some(ffmpeg::Codec::wrap(c));
                }
            }
        }
    }
}

unsafe extern "C" fn gpu_format(
    ctx: *mut ffmpeg::ffi::AVCodecContext,
    formats: *const ffmpeg::ffi::AVPixelFormat,
) -> ffmpeg::ffi::AVPixelFormat {
    // SAFETY: FFmpeg's context, its device set before opening; `formats` ends with AV_PIX_FMT_NONE.
    unsafe {
        let wanted = crate::hw::Kind::of_device((*ctx).hw_device_ctx).map(|k| k.pixel().into());
        let mut p = formats;
        while *p != ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_NONE {
            if Some(*p) == wanted {
                #[cfg(target_os = "linux")]
                if *p == ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_VAAPI {
                    crate::hw::vaapi::share_frames(ctx);
                }
                return *p;
            }
            p = p.add(1);
        }
        ffmpeg::ffi::avcodec_default_get_format(ctx, formats)
    }
}

const OPEN_GOP_KEPT: usize = 256;

#[derive(Clone, Default)]
pub struct OpenGopCache(Arc<std::sync::Mutex<vidcut_base::lru::Lru<String, bool, OPEN_GOP_KEPT>>>);

impl OpenGopCache {
    pub fn h264_open_gop(&self, source: &Input) -> bool {
        remembered(&self.0, source, |s| keyframes_not_idr(s).ok().flatten())
    }
}

pub fn h264_open_gop(source: &Input) -> bool {
    keyframes_not_idr(source).ok().flatten().unwrap_or(true)
}

fn remembered(
    cache: &std::sync::Mutex<vidcut_base::lru::Lru<String, bool, OPEN_GOP_KEPT>>,
    source: &Input,
    scan: impl FnOnce(&Input) -> Option<bool>,
) -> bool {
    let known = || cache.lock().unwrap_or_else(|e| e.into_inner());
    let meta = std::fs::metadata(source.path()).ok();
    let mtime = meta.as_ref().and_then(|m| m.modified().ok());
    let key = format!(
        "{}|{:?}|{mtime:?}",
        source.path().display(),
        meta.map(|m| m.len())
    );
    let kept = known().get(&key).copied();
    if let Some(open) = kept {
        return open;
    }
    let Some(open) = scan(source) else {
        return true;
    };
    let mut known = known();
    if let Some(&first) = known.get(&key) {
        return first;
    }
    known.insert(key, open);
    open
}

fn keyframes_not_idr(source: &Input) -> Result<Option<bool>> {
    let mut input = source.open()?;
    let Some(stream) = input.streams().best(media::Type::Video) else {
        return Ok(None);
    };
    let index = stream.index();
    // SAFETY: the stream's parameters, read only.
    let lengths = unsafe {
        let p = &*stream.parameters().as_ptr();
        (p.extradata_size > 4 && *p.extradata == 1)
            .then(|| usize::from(*p.extradata.add(4) & 3) + 1)
    };
    let open = |p: &ffmpeg::Packet| not_idr(p.data().unwrap_or_default(), lengths);
    crate::sound::discard_others(&input, index);
    let mut packet = ffmpeg::Packet::empty();
    if !matches!(next_keyframe(&mut input, index, &mut packet)?, Next::Key) {
        return Ok(None);
    }
    if open(&packet) {
        return Ok(Some(true));
    }
    let first = packet.position();
    let mut told = match next_keyframe(&mut input, index, &mut packet)? {
        Next::Key if open(&packet) => return Ok(Some(true)),
        Next::Key => true,
        Next::End => return Ok(Some(false)),
        Next::Far => false,
    };
    let duration = input.duration();
    // SAFETY: the opened context's own field, read only.
    let start = match unsafe { (*input.as_ptr()).start_time } {
        ffmpeg::ffi::AV_NOPTS_VALUE => 0,
        t => t,
    };
    let size = input.io_size().filter(|&s| s > 0);
    for k in 1..5 {
        let sought = if duration > 0 {
            let ts = start + duration * k / 5;
            input.seek(ts, ..ts).is_ok()
        } else if let Some(size) = size {
            // SAFETY: the opened context; FFmpeg keeps a byte position within the file.
            unsafe {
                ffmpeg::ffi::av_seek_frame(
                    input.as_mut_ptr(),
                    -1,
                    size * k / 5,
                    ffmpeg::ffi::AVSEEK_FLAG_BYTE,
                ) >= 0
            }
        } else {
            false
        };
        if !sought {
            return Ok(None);
        }
        if let Next::Key = next_keyframe(&mut input, index, &mut packet)? {
            if open(&packet) {
                return Ok(Some(true));
            }
            told |= packet.position() > first;
        }
    }
    Ok(told.then_some(false))
}

enum Next {
    Key,
    End,
    Far,
}

fn next_keyframe(
    input: &mut format::context::Input,
    index: usize,
    packet: &mut ffmpeg::Packet,
) -> Result<Next> {
    for _ in 0..1000 {
        match packet.read(input) {
            Ok(()) if packet.stream() == index && packet.is_key() => return Ok(Next::Key),
            Ok(()) => {}
            Err(ffmpeg::Error::Eof) => return Ok(Next::End),
            Err(e) => {
                return Err(Error::Ffmpeg {
                    context: "reading packets".into(),
                    source: e,
                });
            }
        }
    }
    Ok(Next::Far)
}

fn not_idr(data: &[u8], lengths: Option<usize>) -> bool {
    let mut types = Vec::new();
    match lengths {
        Some(n) => {
            let mut at = 0;
            while let Some(len) = data.get(at..at + n) {
                let Some(&header) = data.get(at + n) else {
                    break;
                };
                types.push(header & 0x1f);
                at += n + len.iter().fold(0, |l, &b| l << 8 | usize::from(b));
            }
        }
        None => {
            for w in data.windows(4) {
                if w[..3] == [0, 0, 1] {
                    types.push(w[3] & 0x1f);
                }
            }
        }
    }
    types.contains(&1) && !types.contains(&5)
}

fn on_gpu(
    id: codec::Id,
    gpu: &crate::hw::GpuDecoder,
    open_gop: impl FnOnce() -> bool,
) -> Result<(crate::hw::Kind, crate::hw::Device, ffmpeg::Codec)> {
    if let Some(why) = gpu.why_not(id, open_gop) {
        return Err(Error::Invalid(why.into()));
    }
    let found = gpu
        .kind_for(id)
        .and_then(|kind| Some((kind, gpu_decoder(id, kind)?)));
    let Some((kind, codec)) = found else {
        return Err(Error::Invalid(format!(
            "FFmpeg has no {} decoder for {}",
            gpu.kind().label(),
            id.name()
        )));
    };
    Ok((kind, gpu.device_for(kind)?, codec))
}

pub fn gpu_takes(
    id: codec::Id,
    gpu: &crate::hw::GpuDecoder,
    open_gop: impl FnOnce() -> bool,
) -> bool {
    on_gpu(id, gpu, open_gop).is_ok()
}

pub fn open_video(
    mut ctx: codec::context::Context,
    id: codec::Id,
    gpu: Option<&crate::hw::GpuDecoder>,
    open_gop: impl FnOnce() -> bool,
) -> Result<VideoDecoder> {
    crate::buffers::own(&mut ctx);
    let Some((_, device, codec)) = gpu.and_then(|g| on_gpu(id, g, open_gop).ok()) else {
        return VideoDecoder::open(ctx, None).ctx(|| "opening video decoder".into());
    };
    // SAFETY: the context isn't opened yet; it takes a reference of its own.
    unsafe {
        let raw = ctx.as_mut_ptr();
        let hw = ffmpeg::ffi::av_buffer_ref(device.as_ptr());
        if hw.is_null() {
            return Err(Error::Invalid("no memory for a GPU device".into()));
        }
        (*raw).hw_device_ctx = hw;
        (*raw).get_format = Some(gpu_format);
        (*raw).extra_hw_frames = 8;
        (*raw).thread_count = 1;
    }
    VideoDecoder::open(ctx, Some(codec)).ctx(|| "opening video decoder".into())
}

pub fn in_memory(f: frame::Video) -> Result<frame::Video> {
    if crate::hw::on_gpu(&f) {
        crate::hw::to_read(&f)
    } else {
        Ok(f)
    }
}

pub fn decoder_of(f: &frame::Video) -> Option<crate::hw::Kind> {
    match crate::card::held::of(f) {
        Some(held) => held.decoder(),
        None => crate::hw::Kind::of_frame(f),
    }
}

pub fn decoded_on(f: &frame::Video, gpu: Option<&crate::hw::GpuDecoder>) -> String {
    match (gpu, decoder_of(f)) {
        (Some(gpu), Some(kind)) => gpu.labeled(kind),
        _ => "the CPU".into(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameProps {
    pub top_field_first: Option<bool>,
    pub transfer: ffmpeg::ffi::AVColorTransferCharacteristic,
    pub hdr: crate::hdr::Metadata,
}

impl FrameProps {
    pub fn of(frame: &frame::Video) -> Self {
        let f = unsafe { &*frame.as_ptr() };
        let interlaced = f.flags & ffmpeg::ffi::AV_FRAME_FLAG_INTERLACED != 0;
        let top = f.flags & ffmpeg::ffi::AV_FRAME_FLAG_TOP_FIELD_FIRST != 0;
        Self {
            top_field_first: interlaced.then_some(top),
            transfer: f.color_trc,
            hdr: crate::hdr::of_frame(frame),
        }
    }
}

pub fn stream_rotation(params: &codec::Parameters) -> u16 {
    unsafe {
        let p = &*params.as_ptr();
        let sd = ffmpeg::ffi::av_packet_side_data_get(
            p.coded_side_data,
            p.nb_coded_side_data,
            ffmpeg::ffi::AVPacketSideDataType::AV_PKT_DATA_DISPLAYMATRIX,
        );
        if sd.is_null() || (*sd).size < 9 * 4 {
            return 0;
        }
        let ccw = ffmpeg::ffi::av_display_rotation_get((*sd).data as *const i32);
        if !ccw.is_finite() {
            return 0;
        }
        ((-ccw).rem_euclid(360.0) / 90.0).round() as u16 % 4 * 90
    }
}

impl VideoReader {
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_input(&Input::file(path))
    }

    pub fn open_input(source: &Input) -> Result<Self> {
        Self::open_as(source, None, Reading::Stream)
    }

    pub fn open_as(
        source: &Input,
        gpu: Option<&crate::hw::GpuDecoder>,
        reading: Reading,
    ) -> Result<Self> {
        Self::open_as_cached(source, gpu, reading, &crate::MediaCaches::default())
    }

    pub fn open_as_cached(
        source: &Input,
        gpu: Option<&crate::hw::GpuDecoder>,
        reading: Reading,
        caches: &crate::MediaCaches,
    ) -> Result<Self> {
        if braw::is_braw_path(source.path()) {
            return Self::open_braw(source, gpu, reading, caches);
        }
        if let Some(gpu) = gpu {
            return Self::open_gpu_or_cpu_as(source, gpu, reading, caches);
        }
        let mut reader = Self::open_with(source, None, reading, caches)?;
        reader.opened(None);
        Ok(reader)
    }

    fn open_braw(
        source: &Input,
        gpu: Option<&crate::hw::GpuDecoder>,
        reading: Reading,
        caches: &crate::MediaCaches,
    ) -> Result<Self> {
        let mut reader = braw::BrawReader::open(source.path(), source.raw())?;
        let fps = reader.fps();
        let time_base = ffmpeg::Rational(fps.den() as i32, fps.num() as i32);
        let pending = reader.next_frame()?.map(|(_, f)| f);
        let first_pts = pending.as_ref().and_then(|f| f.pts());
        let first_props = pending.as_ref().map(FrameProps::of);
        let decoding = Arc::new(Decoding {
            codec: "braw".into(),
            fps: Some(fps.as_f64()),
            decoder: "Blackmagic RAW SDK".into(),
            ..Decoding::default()
        });
        let open = Opened::new(source.path().to_path_buf());
        Ok(Self {
            source: source.clone(),
            reading,
            input: None,
            stream: 0,
            time_base,
            start_pts: Some(0),
            decoder: None,
            braw: Some(reader),
            draining: false,
            min_pts: None,
            pending,
            packet: None,
            first_pts,
            first_dts: None,
            rewind_reopens: false,
            rotation: 0,
            first_props,
            deinterlacer: None,
            caches: caches.clone(),
            interlaced: false,
            skipped: None,
            gpu: gpu.cloned(),
            kind: None,
            decoding,
            standalone: None,
            color_space: Default::default(),
            wide_gamut: false,
            #[cfg(test)]
            reopens: 0,
            _open: open,
        })
    }

    pub fn open_on(source: &Input, gpu: &crate::hw::GpuDecoder) -> Result<Self> {
        Self::open_on_as(source, gpu, Reading::Stream, &crate::MediaCaches::default())
    }

    fn open_on_as(
        source: &Input,
        gpu: &crate::hw::GpuDecoder,
        reading: Reading,
        caches: &crate::MediaCaches,
    ) -> Result<Self> {
        let mut reader = Self::open_with(source, Some(gpu), reading, caches)?;
        match reader.pending.as_ref().and_then(decoder_of) {
            Some(kind) if Some(kind) == reader.kind => {
                reader.opened(None);
                Ok(reader)
            }
            _ => Err(Error::Invalid(
                "FFmpeg decoded it in memory: the GPU's decoder wouldn't take the stream \
                 (with VIDCUT_LOG=info,ffmpeg=debug, the log has FFmpeg's reason)"
                    .into(),
            )),
        }
    }

    pub fn open_gpu_or_cpu(source: &Input, gpu: &crate::hw::GpuDecoder) -> Result<Self> {
        Self::open_gpu_or_cpu_as(source, gpu, Reading::Stream, &crate::MediaCaches::default())
    }

    fn open_gpu_or_cpu_as(
        source: &Input,
        gpu: &crate::hw::GpuDecoder,
        reading: Reading,
        caches: &crate::MediaCaches,
    ) -> Result<Self> {
        Self::open_on_as(source, gpu, reading, caches).or_else(|e| {
            let mut reader = Self::open_with(source, None, reading, caches)?;
            reader.opened(Some(&format!("not on {gpu}: {e}")));
            Ok(reader)
        })
    }

    pub fn decoding(&self) -> &Arc<Decoding> {
        &self.decoding
    }

    fn opened(&mut self, why: Option<&str>) {
        let Some(decoder) = &self.decoder else {
            return;
        };
        // SAFETY: the opened decoder's context, read only.
        let profile = unsafe { (*decoder.as_ptr()).profile };
        let id: ffmpeg::ffi::AVCodecID = decoder.id().into();
        self.decoding = Arc::new(Decoding {
            codec: codec::Id::from(id).name().to_string(),
            profile: c_name(unsafe { ffmpeg::ffi::avcodec_profile_name(id, profile) }),
            fps: self
                .frame_rate()
                .map(|r| f64::from(r.numerator()) / f64::from(r.denominator())),
            interlaced: self.interlaced,
            rotation: self.rotation,
            decoder: decoder.codec().map_or("?".into(), |c| c.name().to_string()),
            gpu: self.gpu.as_ref().zip(self.kind).map(|(g, k)| g.labeled(k)),
            why: why.map(String::from),
        });
        vidcut_log::debug!(
            "{}, {}: {}; first frame {}; {}",
            thread_name(),
            self.path().display(),
            self.decoding,
            self.first_frame(),
            self.open_note()
        );
    }

    fn open_note(&self) -> String {
        // SAFETY: the opened decoder's context, read only.
        let threads = self
            .decoder
            .as_ref()
            .map_or(1, |d| unsafe { (*d.as_ptr()).thread_count });
        let threads = match threads {
            _ if self.standalone.is_some() => standalone::Standalone::note(),
            1 => "1 thread".to_string(),
            n => format!("{n} threads"),
        };
        format!("{threads}, {} readers open", open_readers())
    }

    fn first_frame(&self) -> String {
        match self.pending.as_ref() {
            Some(f) => {
                // SAFETY: FFmpeg's names of a frame's own tags.
                let (layout, matrix, range, transfer) = unsafe {
                    let raw = &*f.as_ptr();
                    (
                        c_name(ffmpeg::ffi::av_get_pix_fmt_name(
                            crate::hw::sw_format(f).into(),
                        )),
                        c_name(ffmpeg::ffi::av_color_space_name(raw.colorspace)),
                        c_name(ffmpeg::ffi::av_color_range_name(raw.color_range)),
                        c_name(ffmpeg::ffi::av_color_transfer_name(raw.color_trc)),
                    )
                };
                let unknown = || "unknown".into();
                let at = if crate::hw::on_gpu(f) {
                    "GPU memory"
                } else {
                    "memory"
                };
                format!(
                    "{}x{} {}, matrix {}, {} range, transfer {}, in {at}",
                    f.width(),
                    f.height(),
                    layout.unwrap_or_else(unknown),
                    matrix.unwrap_or_else(unknown),
                    range.unwrap_or_else(unknown),
                    transfer.unwrap_or_else(unknown),
                )
            }
            None => "none".into(),
        }
    }

    fn open_with(
        source: &Input,
        device: Option<&crate::hw::GpuDecoder>,
        reading: Reading,
        caches: &crate::MediaCaches,
    ) -> Result<Self> {
        let mut reader = Self::open_raw(source, device, reading, caches)?;
        reader.packet = reader.first_packet()?;
        reader.first_dts = reader.packet.as_ref().and_then(|p| p.dts());
        reader.pending = reader.decode_one()?;
        reader.first_pts = reader.pending.as_ref().and_then(|f| f.pts());
        reader.first_props = reader.pending.as_ref().map(FrameProps::of);
        use ffmpeg::ffi::AVFieldOrder as F;
        let field_order = unsafe {
            (*reader
                .input
                .as_ref()
                .expect("ffmpeg input")
                .stream(reader.stream)
                .expect("found")
                .parameters()
                .as_ptr())
            .field_order
        };
        let interlaced = matches!(
            field_order,
            F::AV_FIELD_TT | F::AV_FIELD_BB | F::AV_FIELD_TB | F::AV_FIELD_BT
        ) || reader
            .first_props
            .is_some_and(|p| p.top_field_first.is_some());
        reader.interlaced = interlaced;
        if interlaced {
            reader.deinterlacer = Some(Deinterlacer::new(
                reader.time_base,
                reading,
                caches.deinterlace.clone(),
            ));
        }
        Ok(reader)
    }

    fn open_raw(
        source: &Input,
        device: Option<&crate::hw::GpuDecoder>,
        reading: Reading,
        caches: &crate::MediaCaches,
    ) -> Result<Self> {
        let path = source.path();
        let input = source.open()?;
        let stream = input
            .streams()
            .best(media::Type::Video)
            .ok_or_else(|| Error::Invalid(format!("{}: no video stream", path.display())))?;
        let index = stream.index();
        let time_base = stream.time_base();
        let start_pts = Some(stream.start_time()).filter(|&t| t != ffmpeg::ffi::AV_NOPTS_VALUE);
        let rotation = stream_rotation(&stream.parameters());
        let mut ctx = codec::context::Context::from_parameters(stream.parameters())
            .ctx(|| "creating video decoder context".into())?;
        unsafe { (*ctx.as_mut_ptr()).pkt_timebase = time_base.into() };
        crate::buffers::own(&mut ctx);
        let codec_id = stream.parameters().id();
        let on = match device {
            Some(d) => Some(on_gpu(codec_id, d, || {
                caches.open_gop.h264_open_gop(source)
            })?),
            None => None,
        };
        match &on {
            Some((_, device, _)) => unsafe {
                let raw = ctx.as_mut_ptr();
                let hw = ffmpeg::ffi::av_buffer_ref(device.as_ptr());
                if hw.is_null() {
                    return Err(Error::Invalid("no memory for a GPU device".into()));
                }
                (*raw).hw_device_ctx = hw;
                (*raw).get_format = Some(gpu_format);
                (*raw).extra_hw_frames = 8;
                (*raw).thread_count = 1;
            },
            None => ctx.set_threading(codec::threading::Config {
                kind: codec::threading::Type::Frame,
                count: crate::pool::threads_for(reading),
            }),
        }
        let standalone = match on {
            None => standalone::Standalone::for_stream(source, &stream, reading),
            Some(_) => None,
        };
        if standalone.is_some() {
            ctx.set_threading(standalone::one_thread());
        }
        let decoder = match &on {
            Some((_, _, codec)) => VideoDecoder::open(ctx, Some(*codec)),
            None => {
                VideoDecoder::open_with_raw(ctx, None, source.raw().cloned(), caches.bayer.clone())
            }
        };
        let decoder = crate::parts::decoder_opened(decoder, codec_id, "video")?;
        let open = Opened::new(path.to_path_buf());
        crate::sound::discard_others(&input, index);
        Ok(Self {
            source: source.clone(),
            reading,
            input: Some(input),
            stream: index,
            time_base,
            start_pts,
            decoder: Some(decoder),
            braw: None,
            draining: false,
            min_pts: None,
            pending: None,
            skipped: None,
            packet: None,
            first_pts: None,
            first_dts: None,
            rewind_reopens: false,
            rotation,
            first_props: None,
            deinterlacer: None,
            caches: caches.clone(),
            interlaced: false,
            gpu: device.cloned(),
            kind: on.map(|(kind, ..)| kind),
            decoding: Arc::default(),
            standalone,
            color_space: Default::default(),
            wide_gamut: false,
            #[cfg(test)]
            reopens: 0,
            _open: open,
        })
    }

    pub fn gpu(&self) -> Option<crate::hw::Kind> {
        self.kind
    }

    pub fn peek(&self) -> Option<&frame::Video> {
        self.pending.as_ref()
    }

    pub fn time_base(&self) -> ffmpeg::Rational {
        self.time_base
    }

    pub fn path(&self) -> &Path {
        self.source.path()
    }

    pub fn input(&self) -> &Input {
        &self.source
    }

    pub fn rotation(&self) -> u16 {
        self.rotation
    }

    pub fn frame_rate(&self) -> Option<ffmpeg::Rational> {
        self.source.rate().or_else(|| {
            self.braw
                .as_ref()
                .map(|b| ffmpeg::Rational(b.fps().num() as i32, b.fps().den() as i32))
        })
    }

    pub(crate) fn first_props(&self) -> Option<FrameProps> {
        self.first_props
    }

    pub fn start_pts(&self) -> Option<i64> {
        self.start_pts
    }

    pub fn first_pts(&self) -> Option<i64> {
        self.first_pts
    }

    pub fn pending_pts(&self) -> Option<i64> {
        self.pending.as_ref().and_then(|f| f.pts())
    }

    pub fn passes_before(&self) -> Option<i64> {
        self.min_pts
    }

    pub fn from_keyframe(&mut self) {
        if let Some(pts) = self.pending_pts() {
            self.min_pts = Some(pts);
        }
    }

    pub fn keep_fields(&mut self) {
        self.deinterlacer = None;
    }

    pub fn take_skipped(&mut self) -> Option<frame::Video> {
        self.skipped.take()
    }

    pub fn set_color_space(&mut self, space: vidcut_project::model::ColorSpace) {
        self.color_space = space;
        if let Some(f) = self.pending.as_mut() {
            crate::color::retag(f, space);
        }
    }

    pub fn color_space(&self) -> vidcut_project::model::ColorSpace {
        self.color_space
    }

    pub fn set_wide_gamut(&mut self, wide: bool) {
        self.wide_gamut = wide;
        if let Some(f) = self.pending.as_mut() {
            crate::color::mark_wide_gamut(f, wide);
        }
    }

    pub fn wide_gamut(&self) -> bool {
        self.wide_gamut
    }

    pub fn reading(&self) -> Reading {
        self.reading
    }

    pub fn next_frame(&mut self) -> Result<Option<frame::Video>> {
        loop {
            let Some(mut frame) = self.next_progressive()? else {
                return Ok(None);
            };
            match (self.min_pts, frame.pts()) {
                (Some(min), Some(pts)) if pts < min => {
                    if self.interlaced && self.deinterlacer.is_none() {
                        crate::color::retag(&mut frame, self.color_space);
                        if self.wide_gamut {
                            crate::color::mark_wide_gamut(&mut frame, true);
                        }
                        self.skipped = Some(frame);
                    }
                    continue;
                }
                _ => {
                    crate::color::retag(&mut frame, self.color_space);
                    if self.wide_gamut {
                        crate::color::mark_wide_gamut(&mut frame, true);
                    }
                    return Ok(Some(frame));
                }
            }
        }
    }

    fn next_progressive(&mut self) -> Result<Option<frame::Video>> {
        if self.deinterlacer.is_none() {
            return match self.pending.take() {
                Some(f) => Ok(Some(f)),
                None => self.decode_one(),
            };
        }
        loop {
            let d = self.deinterlacer.as_mut().expect("interlaced");
            if let Some(f) = d.pull()? {
                return Ok(Some(f));
            }
            if d.done || d.flushed {
                d.done = true;
                return Ok(None);
            }
            let frame = match self.pending.take() {
                Some(f) => Some(f),
                None => self.decode_one()?,
            };
            let d = self.deinterlacer.as_mut().expect("interlaced");
            d.push(frame.as_ref())?;
        }
    }

    pub fn seek(&mut self, target: i64) -> Result<()> {
        if let Some(braw) = &mut self.braw {
            let secs = target as f64 * f64::from(self.time_base.numerator())
                / f64::from(self.time_base.denominator().max(1));
            braw.seek(secs);
            self.pending = braw.next_frame()?.map(|(_, f)| f);
            self.skipped = None;
            self.min_pts = Some(target);
            return Ok(());
        }
        if self.deinterlacer.is_some() {
            self.deinterlacer = Some(Deinterlacer::new(
                self.time_base,
                self.reading,
                self.caches.deinterlace.clone(),
            ));
        }
        self.pending = None;
        self.skipped = None;
        self.min_pts = None;
        let one_second = (i64::from(self.time_base.denominator())
            / i64::from(self.time_base.numerator().max(1)))
        .max(1);
        let first = self.first_pts.unwrap_or(i64::MIN);
        let mut back = 0i64;
        loop {
            crate::cancel::stop()?;
            let ts = target.saturating_sub(back);
            let seek_broken = back > 3600 * one_second;
            let at_start = ts <= first
                || seek_broken
                || unsafe {
                    ffmpeg::ffi::avformat_seek_file(
                        self.input.as_mut().expect("ffmpeg input").as_mut_ptr(),
                        self.stream as i32,
                        i64::MIN,
                        ts,
                        ts,
                        0,
                    )
                } < 0;
            self.packet = None;
            if !at_start {
                let packet = self.first_packet()?;
                if let Some(p) = &packet
                    && p.is_key()
                    && p.pts().is_some_and(|pts| pts > target)
                    && let Some(dts) = p.dts()
                    && dts <= ts
                {
                    back = back.max(target - dts + 1);
                    continue;
                }
                self.packet = packet;
            }
            self.min_pts = None;
            self.pending = None;
            let frame = if at_start {
                self.rewind(seek_broken)?
            } else {
                self.flush();
                self.decode_one()?
            };
            let past_target = match frame.as_ref() {
                Some(f) => f.pts().is_some_and(|p| p > target),
                None => true,
            };
            if past_target && !at_start {
                back = if back == 0 { one_second } else { back * 2 };
                continue;
            }
            self.pending = frame;
            self.min_pts = Some(target);
            return Ok(());
        }
    }

    fn first_packet(&mut self) -> Result<Option<ffmpeg::Packet>> {
        let input = self.input.as_mut().expect("ffmpeg input");
        loop {
            crate::cancel::stop()?;
            let mut packet = ffmpeg::Packet::empty();
            match packet.read(input) {
                Ok(()) if packet.stream() == self.stream => return Ok(Some(packet)),
                Ok(()) => continue,
                Err(ffmpeg::Error::Eof) => return Ok(None),
                Err(e) => {
                    return Err(Error::Ffmpeg {
                        context: "reading packet".into(),
                        source: e,
                    });
                }
            }
        }
    }

    fn try_seek_start(&mut self) -> Result<Option<frame::Video>> {
        if self.rewind_reopens {
            return Ok(None);
        }
        let Some(first) = self.first_pts else {
            return Ok(None);
        };
        let start = [self.start_pts, self.first_dts, Some(first)]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(first);
        // SAFETY: the input is open and self.stream is a valid stream index.
        let (ret, scanned, entries) = unsafe {
            let ctx = self.input.as_mut().expect("ffmpeg input").as_mut_ptr();
            let pb = (*ctx).pb;
            let before = if pb.is_null() { 0 } else { (*pb).bytes_read };
            let ret = ffmpeg::ffi::avformat_seek_file(
                ctx,
                self.stream as i32,
                i64::MIN,
                start,
                start,
                ffmpeg::ffi::AVSEEK_FLAG_BACKWARD,
            );
            let after = if pb.is_null() { 0 } else { (*pb).bytes_read };
            let st = *(*ctx).streams.add(self.stream);
            let entries = ffmpeg::ffi::avformat_index_get_entries_count(st);
            (ret, after.saturating_sub(before), entries)
        };
        if entries <= 1 && scanned > REWIND_SCAN_BYTES {
            self.rewind_reopens = true;
        }
        if ret < 0 {
            return Ok(None);
        }
        let packet = self.first_packet()?;
        if packet.is_none() {
            return Ok(None);
        }
        self.packet = packet;
        self.flush();
        let frame = self.decode_one()?;
        if frame.as_ref().and_then(|f| f.pts()) == Some(first) {
            return Ok(frame);
        }
        Ok(None)
    }

    fn rewind(&mut self, seek_broken: bool) -> Result<Option<frame::Video>> {
        if !seek_broken && let Some(frame) = self.try_seek_start()? {
            return Ok(Some(frame));
        }
        self.reopen()?;
        self.decode_one()
    }

    fn reopen(&mut self) -> Result<()> {
        let input = self.source.open()?;
        crate::sound::discard_others(&input, self.stream);
        self.input = Some(input);
        self.packet = None;
        self.flush();
        #[cfg(test)]
        {
            self.reopens += 1;
        }
        Ok(())
    }

    fn flush(&mut self) {
        if let Some(decoder) = &mut self.decoder {
            decoder.flush();
        }
        self.draining = false;
        if let Some(s) = self.standalone.as_mut() {
            s.flushed();
        }
    }

    fn decode_one(&mut self) -> Result<Option<frame::Video>> {
        if let Some(braw) = &mut self.braw {
            return Ok(braw.next_frame()?.map(|(_, f)| f));
        }
        if self.standalone.is_some() {
            return standalone::decode_one(self);
        }
        let mut damaged = 0;
        loop {
            crate::cancel::stop()?;
            crate::first::wait()?;
            let mut frame = frame::Video::empty();
            let decoder = self.decoder.as_mut().expect("ffmpeg decoder");
            match decoder.receive_frame(&mut frame) {
                Ok(()) => {
                    let pts = frame.timestamp();
                    frame.set_pts(pts);
                    crate::color::default_site(&mut frame, decoder.id());
                    return Ok(Some(frame));
                }
                Err(ffmpeg::Error::Eof) => return Ok(None),
                Err(ffmpeg::Error::Other {
                    errno: ffmpeg::util::error::EAGAIN,
                }) => {}
                Err(ffmpeg::Error::InvalidData) if damaged < DAMAGED_IN_A_ROW => {
                    damaged += 1;
                    continue;
                }
                Err(e) => {
                    return Err(Error::Ffmpeg {
                        context: "decoding video".into(),
                        source: e,
                    });
                }
            }
            if self.draining {
                return Ok(None);
            }
            if let Some(packet) = self.packet.take() {
                send_packet(self.decoder.as_mut().expect("ffmpeg decoder"), &packet)?;
                continue;
            }
            loop {
                crate::cancel::stop()?;
                let mut packet = ffmpeg::Packet::empty();
                match packet.read(self.input.as_mut().expect("ffmpeg input")) {
                    Ok(()) if packet.stream() == self.stream => {
                        send_packet(self.decoder.as_mut().expect("ffmpeg decoder"), &packet)?;
                        break;
                    }
                    Ok(()) => continue,
                    Err(ffmpeg::Error::Eof) => {
                        self.decoder
                            .as_mut()
                            .expect("ffmpeg decoder")
                            .send_eof()
                            .ctx(|| "flushing decoder".into())?;
                        self.draining = true;
                        break;
                    }
                    Err(e) => {
                        return Err(Error::Ffmpeg {
                            context: "reading packet".into(),
                            source: e,
                        });
                    }
                }
            }
        }
    }
}

pub fn read_barcode(frame: &frame::Video) -> Result<Option<u32>> {
    use format::Pixel;
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    match frame.format() {
        Pixel::YUV420P
        | Pixel::YUV422P
        | Pixel::YUV444P
        | Pixel::YUVJ420P
        | Pixel::YUVJ422P
        | Pixel::YUVJ444P
        | Pixel::NV12
        | Pixel::GRAY8 => Ok(crate::barcode::read(frame.data(0), w, h, frame.stride(0))),
        other => {
            let mut scaler = scaling::Context::get(
                other,
                w as u32,
                h as u32,
                Pixel::GRAY8,
                w as u32,
                h as u32,
                scaling::Flags::POINT,
            )
            .ctx(|| format!("creating {other:?} -> gray converter"))?;
            let mut gray = frame::Video::empty();
            scaler
                .run(frame, &mut gray)
                .ctx(|| "converting frame to gray".into())?;
            Ok(crate::barcode::read(gray.data(0), w, h, gray.stride(0)))
        }
    }
}

pub fn small_luma(
    scaler: &mut Option<ffmpeg::software::scaling::Context>,
    decoded: &frame::Video,
) -> Result<Vec<u8>> {
    let (w, h) = vidcut_project::analysis::MEASURE;
    let down;
    let decoded = if crate::hw::on_gpu(decoded) {
        down = crate::hw::to_read(decoded)?;
        &down
    } else {
        decoded
    };
    let scaler = match scaler {
        Some(s) if s.input().format == decoded.format() => s,
        _ => scaler.insert(
            ffmpeg::software::scaling::Context::get(
                decoded.format(),
                decoded.width(),
                decoded.height(),
                format::Pixel::YUV420P,
                w,
                h,
                ffmpeg::software::scaling::Flags::AREA,
            )
            .ctx(|| "creating the measuring scaler".into())?,
        ),
    };
    let mut small = frame::Video::empty();
    scaler
        .run(decoded, &mut small)
        .ctx(|| "scaling a frame to measure".into())?;
    let stride = small.stride(0);
    Ok((0..h as usize)
        .flat_map(|y| small.data(0)[y * stride..y * stride + w as usize].to_vec())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{Input, OpenGopCache, not_idr, remembered};
    use std::sync::{Arc, Barrier, mpsc};

    fn held(
        cache: &OpenGopCache,
        name: &str,
        open: bool,
    ) -> (std::thread::JoinHandle<bool>, Arc<Barrier>) {
        let barrier = Arc::new(Barrier::new(2));
        let at = barrier.clone();
        let source = Input::file(name.as_ref());
        let cache = cache.clone();
        let thread = std::thread::spawn(move || {
            remembered(&cache.0, &source, |_| {
                at.wait();
                at.wait();
                Some(open)
            })
        });
        barrier.wait();
        (thread, barrier)
    }

    fn meanwhile(
        cache: &OpenGopCache,
        name: &str,
        open: bool,
    ) -> Result<bool, mpsc::RecvTimeoutError> {
        let (tx, rx) = mpsc::channel();
        let source = Input::file(name.as_ref());
        let cache = cache.clone();
        std::thread::spawn(move || tx.send(remembered(&cache.0, &source, |_| Some(open))));
        rx.recv_timeout(std::time::Duration::from_secs(30))
    }

    #[test]
    fn one_files_scan_does_not_hold_up_anothers() {
        let cache = OpenGopCache::default();
        let (first, go) = held(&cache, "held.mp4", false);
        let second = meanwhile(&cache, "free.mp4", true);
        go.wait();
        first.join().unwrap();
        assert_eq!(second, Ok(true));
    }

    #[test]
    fn the_answer_stored_first_stays() {
        let cache = OpenGopCache::default();
        let (late, go) = held(&cache, "twice.mp4", false);
        let stored = meanwhile(&cache, "twice.mp4", true);
        go.wait();
        assert_eq!(stored, Ok(true));
        assert!(late.join().unwrap());
    }

    #[test]
    fn a_slice_of_a_picture_not_idr_makes_it_not_idr() {
        assert!(not_idr(&[0, 0, 0, 2, 0x41, 0x9a], Some(4)));
    }

    #[test]
    fn an_idr_slice_makes_it_idr() {
        assert!(!not_idr(&[0, 0, 0, 2, 0x65, 0x88], Some(4)));
    }

    #[test]
    fn start_codes_lead_to_the_nal_units() {
        assert!(!not_idr(
            &[0, 0, 0, 1, 0x09, 0xf0, 0, 0, 1, 0x65, 0x88],
            None
        ));
    }

    fn read_all_barcodes(reader: &mut super::VideoReader) -> Vec<(Option<i64>, Option<u32>)> {
        let mut out = Vec::new();
        while let Some(frame) = reader.next_frame().unwrap() {
            out.push((frame.pts(), super::read_barcode(&frame).unwrap()));
        }
        out
    }

    fn assert_fast_rewind(spec: &crate::fixture::FixtureSpec) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(spec.file_name());
        crate::fixture::generate(spec, &path).unwrap();
        let mut reader = super::VideoReader::open(&path).unwrap();
        let first = reader.first_pts().unwrap();
        let truth = read_all_barcodes(&mut reader);
        assert_eq!(truth.len(), spec.frames as usize);
        assert_eq!(
            truth.iter().map(|(_, b)| *b).collect::<Vec<_>>(),
            (0..spec.frames).map(Some).collect::<Vec<_>>()
        );

        reader.seek(first).unwrap();
        assert_eq!(read_all_barcodes(&mut reader), truth);

        let mid = truth[truth.len() / 2].0.unwrap();
        reader.seek(mid).unwrap();
        assert_eq!(
            super::read_barcode(&reader.next_frame().unwrap().unwrap()).unwrap(),
            Some((truth.len() / 2) as u32)
        );
        reader.seek(first.saturating_sub(1000)).unwrap();
        assert_eq!(read_all_barcodes(&mut reader), truth);
        assert_eq!(reader.reopens, 0, "reopened on {}", spec.file_name());
    }

    #[test]
    fn rewind_reuses_mp4_bframe_input_without_reopening() {
        let spec = crate::fixture::FixtureSpec::new(
            crate::fixture::VideoCodec::H264,
            crate::fixture::Container::Mp4,
            320,
            240,
            (30, 1),
            12,
        );
        assert_fast_rewind(&spec);
    }

    #[test]
    fn rewind_reuses_standalone_prores_and_offset_containers() {
        let prores = crate::fixture::FixtureSpec::new(
            crate::fixture::VideoCodec::ProRes422Hq,
            crate::fixture::Container::Mov,
            160,
            120,
            (24, 1),
            8,
        );
        assert_fast_rewind(&prores);

        let mut mkv = crate::fixture::FixtureSpec::new(
            crate::fixture::VideoCodec::H264,
            crate::fixture::Container::Mkv,
            320,
            240,
            (30, 1),
            12,
        );
        mkv.start_offset_ms = 500;
        assert_fast_rewind(&mkv);

        let mut ts = crate::fixture::FixtureSpec::new(
            crate::fixture::VideoCodec::H264,
            crate::fixture::Container::MpegTs,
            320,
            240,
            (30, 1),
            12,
        );
        ts.start_offset_ms = 500;
        assert_fast_rewind(&ts);

        let webm = crate::fixture::FixtureSpec::new(
            crate::fixture::VideoCodec::Vp9,
            crate::fixture::Container::Webm,
            160,
            120,
            (30, 1),
            8,
        );
        assert_fast_rewind(&webm);

        let mut vfr = crate::fixture::FixtureSpec::new(
            crate::fixture::VideoCodec::H264,
            crate::fixture::Container::Mp4,
            160,
            120,
            (30, 1),
            12,
        );
        vfr.vfr = true;
        assert_fast_rewind(&vfr);

        let ffv1 = crate::fixture::FixtureSpec::new(
            crate::fixture::VideoCodec::Ffv1,
            crate::fixture::Container::Mkv,
            160,
            120,
            (24, 1),
            8,
        );
        assert_fast_rewind(&ffv1);
    }

    #[test]
    fn rewind_handles_image_sequence_and_still() {
        let dir = tempfile::tempdir().unwrap();
        let (w, h) = (160u32, 32u32);
        let mut luma = vec![0u8; (w * h) as usize];
        for k in 0..5u32 {
            crate::barcode::paint(k, &mut luma, w as usize, h as usize, w as usize);
            let rgba: Vec<u8> = luma.iter().flat_map(|&y| [y, y, y, 255]).collect();
            let png = crate::buffers::png_rgba(w, h, &rgba).unwrap();
            std::fs::write(dir.path().join(format!("img_{:04}.png", 10 + k)), png).unwrap();
        }
        let seq = Input::Sequence {
            pattern: dir.path().join("img_%04d.png").into(),
            first: 10,
            rate: vidcut_project::time::Rational::new(24, 1).unwrap(),
            raw: None,
        };
        let mut reader = super::VideoReader::open_input(&seq).unwrap();
        let first = reader.first_pts().unwrap();
        let truth = read_all_barcodes(&mut reader);
        assert_eq!(truth.len(), 5);
        reader.seek(first).unwrap();
        assert_eq!(read_all_barcodes(&mut reader), truth);
        assert_eq!(reader.reopens, 0);

        let still_path = dir.path().join("img_0010.png");
        let mut still = super::VideoReader::open(&still_path).unwrap();
        let still_first = still.first_pts();
        let still_truth = read_all_barcodes(&mut still);
        assert_eq!(still_truth.len(), 1);
        still.seek(still_first.unwrap_or(0)).unwrap();
        assert_eq!(read_all_barcodes(&mut still), still_truth);
        assert_eq!(still.reopens, 0);
    }

    #[test]
    fn hevc_decoder_strips_stale_hdr10plus_after_it_stops() {
        use crate::ffmpeg::{self, codec, format, frame};
        crate::init();
        let codec = ffmpeg::encoder::find_by_name("libx265").unwrap();
        let mut enc = codec::context::Context::new_with_codec(codec)
            .encoder()
            .video()
            .unwrap();
        enc.set_width(64);
        enc.set_height(64);
        enc.set_format(format::Pixel::YUV420P10LE);
        enc.set_time_base((1, 24));
        enc.set_frame_rate(Some((24, 1)));
        let mut opts = ffmpeg::Dictionary::new();
        opts.set("x265-params", "log-level=none");
        let mut enc = enc.open_with(opts).unwrap();
        let t35 = crate::hdr::Hdr10Plus {
            targeted_max_luminance: 0,
            maxscl: [400.0, 400.0, 400.0],
            average_maxrgb: 100.0,
            percentiles: vec![(50, 80.0)],
        }
        .t35();
        let mut packets = Vec::new();
        let drain = |enc: &mut ffmpeg::encoder::Video, out: &mut Vec<ffmpeg::Packet>| {
            let mut pkt = ffmpeg::Packet::empty();
            while enc.receive_packet(&mut pkt).is_ok() {
                if pkt.pts() == Some(0) {
                    crate::hdr::insert_hdr10plus(&mut pkt, codec::Id::HEVC, &t35).unwrap();
                }
                out.push(pkt);
                pkt = ffmpeg::Packet::empty();
            }
        };
        for j in 0..3i64 {
            let mut f = frame::Video::new(format::Pixel::YUV420P10LE, 64, 64);
            f.set_pts(Some(j));
            for p in 0..3 {
                f.data_mut(p).fill(0);
            }
            enc.send_frame(&f).unwrap();
            drain(&mut enc, &mut packets);
        }
        enc.send_eof().unwrap();
        drain(&mut enc, &mut packets);
        assert_eq!(packets.len(), 3);

        let dec_codec = ffmpeg::decoder::find(codec::Id::HEVC).unwrap();
        let dec_ctx = codec::context::Context::new_with_codec(dec_codec);
        let mut dec = super::VideoDecoder::open(dec_ctx, None).unwrap();
        let mut got = Vec::new();
        let recv = |dec: &mut super::VideoDecoder, got: &mut Vec<(Option<i64>, bool)>| {
            let mut f = frame::Video::empty();
            while super::Decoder::receive_frame(dec, &mut f).is_ok() {
                got.push((f.pts(), crate::hdr::has_hdr10plus(&f)));
            }
        };
        for pkt in &packets {
            super::Decoder::send_packet(&mut dec, pkt).unwrap();
            recv(&mut dec, &mut got);
        }
        super::Decoder::send_eof(&mut dec).unwrap();
        recv(&mut dec, &mut got);
        assert_eq!(
            got,
            vec![(Some(0), true), (Some(1), false), (Some(2), false)]
        );
    }
}
