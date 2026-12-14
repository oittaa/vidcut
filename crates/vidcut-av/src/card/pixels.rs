use std::sync::Arc;

use vidcut_project::export::notes::Decoding;

use super::{Layout, held};
use crate::error::Result;
use crate::ffmpeg::{self, format, frame};

pub struct Pixels {
    frame: frame::Video,
    bytes: usize,
    pooled: Option<usize>,
    decoding: Option<Arc<Decoding>>,
}

impl Pixels {
    pub(crate) fn new(frame: frame::Video, decoding: Option<Arc<Decoding>>) -> Self {
        let bytes = bytes_of(&frame);
        let pooled = crate::hw::pooled(&frame);
        Self {
            frame,
            bytes,
            pooled,
            decoding,
        }
    }

    pub(crate) fn in_memory(&self) -> Result<Self> {
        let frame = match (self.gpu(), held::of(&self.frame)) {
            (Some(_), _) => crate::hw::download(&self.frame)?,
            (None, Some(_)) => held::in_memory(&self.frame)?,
            (None, None) => crate::buffers::frame_ref(&self.frame)?,
        };
        Ok(Self::new(frame, self.decoding.clone()))
    }

    pub fn frame(&self) -> &frame::Video {
        &self.frame
    }

    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    pub(crate) fn pooled(&self) -> Option<usize> {
        self.pooled
    }

    #[cfg(test)]
    pub(crate) fn in_pool(self, pool: usize) -> Self {
        Self {
            pooled: Some(pool),
            ..self
        }
    }

    pub fn decoding(&self) -> Option<&Arc<Decoding>> {
        self.decoding.as_ref()
    }

    pub fn width(&self) -> u32 {
        self.frame.width()
    }

    pub fn height(&self) -> u32 {
        self.frame.height()
    }

    pub fn gpu(&self) -> Option<crate::hw::Kind> {
        crate::hw::Kind::of_frame(&self.frame)
    }

    pub fn held(&self) -> bool {
        held::of(&self.frame).is_some()
    }

    pub fn layout(&self) -> Layout {
        Layout::of(crate::hw::sw_format(&self.frame))
    }

    pub(crate) fn same_data(&self, other: &Self) -> bool {
        let (a, b) = (&self.frame, &other.frame);
        match (held::of(a), held::of(b)) {
            (Some(x), Some(y)) => x.same(y),
            (None, None) => {
                a.format() == b.format()
                    && (a.width(), a.height()) == (b.width(), b.height())
                    && (0..a.planes()).all(|i| a.data(i).as_ptr() == b.data(i).as_ptr())
            }
            _ => false,
        }
    }

    pub fn alpha_plane(&self) -> bool {
        matches!(
            crate::hw::sw_format(&self.frame),
            format::Pixel::YUVA444P12LE
                | format::Pixel::GBRAP16LE
                | format::Pixel::GBRAPF16LE
                | format::Pixel::GBRAPF32LE
        )
    }
}

fn bytes_of(frame: &frame::Video) -> usize {
    if let Some(held) = held::of(frame) {
        return held.buffer().size() as usize;
    }
    // SAFETY: reads the frame's own buffer reference.
    let held = unsafe {
        let buf = (*frame.as_ptr()).buf[0];
        if buf.is_null() { 0 } else { (*buf).size }
    };
    if frame.format() == format::Pixel::CUDA && held > 0 {
        return held;
    }
    if let Some(n) = crate::hw::surface_bytes(frame) {
        return n;
    }
    let (w, h) = (frame.width() as i32, frame.height() as i32);
    // SAFETY: a size computation on plain numbers.
    let n = unsafe {
        ffmpeg::ffi::av_image_get_buffer_size(
            ffmpeg::ffi::AVPixelFormat::from(crate::hw::sw_format(frame)),
            w,
            h,
            1,
        )
    };
    if n > 0 {
        n as usize
    } else {
        (w.max(1) as usize * h.max(1) as usize * 3).div_ceil(2)
    }
}
