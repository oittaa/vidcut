use crate::ffmpeg::format;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Yuv420p,
    Nv12,
    P010,
    Yuv420p10,
    Yuv422p,
    Yuv422p10,
    P210,
    Yuv444p12,
    P416,
    Ayuv64,
    Rgb,
    Rgb48,
    Gbrp16,
    Gbrpf16,
    Gbrpf32,
    Rgbaf32,
}

impl Layout {
    pub const ALL: [Self; 16] = [
        Self::Yuv420p,
        Self::Nv12,
        Self::P010,
        Self::Yuv420p10,
        Self::Yuv422p,
        Self::Yuv422p10,
        Self::P210,
        Self::Yuv444p12,
        Self::P416,
        Self::Ayuv64,
        Self::Rgb,
        Self::Rgb48,
        Self::Gbrp16,
        Self::Gbrpf16,
        Self::Gbrpf32,
        Self::Rgbaf32,
    ];

    pub(crate) fn of(p: format::Pixel) -> Self {
        use format::Pixel as P;
        match p {
            P::NV12 => Self::Nv12,
            P::P010LE => Self::P010,
            P::YUV420P10LE => Self::Yuv420p10,
            P::YUV422P | P::YUVJ422P => Self::Yuv422p,
            P::YUV422P10LE => Self::Yuv422p10,
            P::P210LE => Self::P210,
            P::YUV444P12LE | P::YUVA444P12LE => Self::Yuv444p12,
            P::P416LE => Self::P416,
            P::AYUV64LE => Self::Ayuv64,
            P::RGB24 => Self::Rgb,
            P::RGB48LE => Self::Rgb48,
            P::GBRP16LE | P::GBRAP16LE => Self::Gbrp16,
            P::GBRPF16LE | P::GBRAPF16LE => Self::Gbrpf16,
            P::GBRPF32LE | P::GBRAPF32LE => Self::Gbrpf32,
            P::RGBAF32LE => Self::Rgbaf32,
            _ => Self::Yuv420p,
        }
    }
}

pub(crate) fn per_chroma(layout: Layout) -> (u32, u32) {
    match layout {
        Layout::Yuv420p | Layout::Nv12 | Layout::P010 | Layout::Yuv420p10 => (2, 2),
        Layout::Yuv422p | Layout::Yuv422p10 | Layout::P210 => (2, 1),
        Layout::Yuv444p12
        | Layout::P416
        | Layout::Ayuv64
        | Layout::Rgb
        | Layout::Rgb48
        | Layout::Rgbaf32
        | Layout::Gbrp16
        | Layout::Gbrpf16
        | Layout::Gbrpf32 => (1, 1),
    }
}

pub(crate) fn chroma_size(layout: Layout, w: u32, h: u32) -> (u32, u32) {
    let (across, down) = per_chroma(layout);
    (w.div_ceil(across), h.div_ceil(down))
}

pub(crate) fn chroma_site(
    frame: &crate::ffmpeg::frame::Video,
    (across, down): (u32, u32),
) -> [f64; 2] {
    // SAFETY: a plain field of a live frame.
    let at = unsafe { (*frame.as_ptr()).chroma_location };
    let (mut x, mut y) = (0, 0);
    // SAFETY: two plain out values, which FFmpeg sets only when it knows `at`.
    if unsafe { crate::ffmpeg::ffi::av_chroma_location_enum_to_pos(&mut x, &mut y, at) } < 0 {
        return [0.0; 2];
    }
    let moved = |per: u32, at: i32| {
        if per > 1 {
            0.5 - (0.5 + f64::from(at) / 256.0) / f64::from(per)
        } else {
            0.0
        }
    };
    [moved(across, x), moved(down, y)]
}

pub(crate) fn sixteen(layout: Layout) -> bool {
    match layout {
        Layout::Yuv420p
        | Layout::Nv12
        | Layout::Yuv422p
        | Layout::Rgb
        | Layout::Rgb48
        | Layout::Gbrpf16
        | Layout::Gbrpf32
        | Layout::Rgbaf32 => false,
        Layout::P010
        | Layout::Yuv420p10
        | Layout::Yuv422p10
        | Layout::P210
        | Layout::Yuv444p12
        | Layout::P416
        | Layout::Ayuv64
        | Layout::Gbrp16 => true,
    }
}
