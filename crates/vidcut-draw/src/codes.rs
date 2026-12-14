use std::ffi::c_int;

use exr::prelude::f16;

use vidcut_media::color::{Colors, Matrix};
use vidcut_media::error::{Context as _, Error, Result};
use vidcut_media::ffmpeg::{ffi, format::Pixel, frame, software::scaling};

pub(crate) struct Channel<'a> {
    src: &'a frame::Video,
    form: &'static ffi::AVPixFmtDescriptor,
    index: usize,
    black: f32,
    white: f32,
}

impl<'a> Channel<'a> {
    pub(crate) fn of(src: &'a frame::Video, index: usize) -> Result<Self> {
        let pixel = src.format();
        let form = described(pixel)?;
        let top = most(form.comp[index].depth);
        let limited = index == 0
            && vidcut_media::color::is_gray(pixel)
            && !vidcut_media::color::colors_of(src).full_range;
        let (black, white) = if pixel == Pixel::MonoWhite {
            (top, 0.0)
        } else if limited {
            let step = (top + 1.0) / 256.0;
            (16.0 * step, 235.0 * step)
        } else {
            (0.0, top)
        };
        Ok(Self {
            src,
            form,
            index,
            black,
            white,
        })
    }

    pub(crate) fn read(&self, y: usize, codes: &mut [u32]) {
        let (w, h) = (self.src.width() as usize, self.src.height() as usize);
        assert!(codes.len() == w && y < h);
        // SAFETY: a row of a live frame with its own row sizes, and a u32 for each pixel of it.
        unsafe {
            let f = self.src.as_ptr();
            ffi::av_read_image_line2(
                codes.as_mut_ptr().cast(),
                (&raw const (*f).data).cast::<*const u8>().cast_mut(),
                (&raw const (*f).linesize).cast(),
                self.form,
                0,
                y as c_int,
                self.index as c_int,
                w as c_int,
                0,
                size_of::<u32>() as c_int,
            );
        }
    }

    pub(crate) fn values(&self, codes: &[u32], values: &mut [f32]) {
        let float = flagged(self.form, ffi::AV_PIX_FMT_FLAG_FLOAT);
        let pixels = values.iter_mut().zip(codes);
        match (float, self.form.comp[self.index].depth) {
            (true, 16) => pixels.for_each(|(v, &c)| *v = f16::from_bits(c as u16).to_f32()),
            (true, _) => pixels.for_each(|(v, &c)| *v = f32::from_bits(c)),
            (false, _) => {
                let (black, span) = (self.black, self.white - self.black);
                pixels.for_each(|(v, &c)| *v = (c as f32 - black) / span);
            }
        }
    }
}

pub fn rgba(src: &frame::Video) -> Result<Vec<[f32; 4]>> {
    let pixel = src.format();
    let form = described(pixel)?;
    let rgb = flagged(form, ffi::AV_PIX_FMT_FLAG_RGB);
    let mosaic = flagged(form, ffi::AV_PIX_FMT_FLAG_BAYER);
    if (rgb && !mosaic) || vidcut_media::color::is_gray(pixel) {
        return values(src, form);
    }
    let palette = flagged(form, ffi::AV_PIX_FMT_FLAG_PAL);
    let to = if palette {
        Pixel::RGBA
    } else {
        Pixel::RGBA64LE
    };
    let (w, h) = (src.width(), src.height());
    let context = || format!("converting a {pixel:?} picture to RGB");
    let flags =
        scaling::Flags::BICUBIC | scaling::Flags::ACCURATE_RND | scaling::Flags::FULL_CHR_H_INT;
    let mut scaler = scaling::Context::get(pixel, w, h, to, w, h, flags).ctx(context)?;
    let colors = vidcut_media::color::colors_of(src);
    if !rgb {
        set_matrix(&mut scaler, colors);
    }
    let mut made = frame::Video::empty();
    scaler.run(src, &mut made).ctx(context)?;
    let mut pixels = values(&made, described(to)?)?;
    if !(rgb || palette || flagged(form, ffi::AV_PIX_FMT_FLAG_XYZ)) {
        let scaled = |depth| {
            let top = most(depth);
            top / (top + 1.0) * (65536.0 / 65535.0)
        };
        let white = scaled(if colors.full_range {
            form.comp[0].depth
        } else {
            8
        });
        let opaque = match form.nb_components {
            4 => scaled(form.comp[3].depth),
            _ => 1.0,
        };
        let top = [white, white, white, opaque];
        for pixel in &mut pixels {
            for (value, top) in pixel.iter_mut().zip(top) {
                *value = (*value / top).min(1.0);
            }
        }
    }
    Ok(pixels)
}

fn values(src: &frame::Video, form: &ffi::AVPixFmtDescriptor) -> Result<Vec<[f32; 4]>> {
    let (w, h) = (src.width() as usize, src.height() as usize);
    let gray = form.nb_components <= 2;
    let mut pixels = vec![[1.0; 4]; w * h];
    let (mut codes, mut line) = (vec![0; w], vec![0.0; w]);
    for index in 0..usize::from(form.nb_components) {
        let to = match (gray, index) {
            (true, 0) => 0..3,
            (true, _) => 3..4,
            (false, _) => index..index + 1,
        };
        let channel = Channel::of(src, index)?;
        for (y, row) in pixels.chunks_exact_mut(w.max(1)).enumerate() {
            channel.read(y, &mut codes);
            channel.values(&codes, &mut line);
            for (pixel, &value) in row.iter_mut().zip(&line) {
                pixel[to.clone()].fill(value);
            }
        }
    }
    Ok(pixels)
}

fn described(pixel: Pixel) -> Result<&'static ffi::AVPixFmtDescriptor> {
    let form = (pixel.descriptor())
        .ok_or_else(|| Error::Invalid(format!("unknown pixel format {pixel:?}")))?;
    // SAFETY: FFmpeg's static descriptor of the format.
    Ok(unsafe { &*form.as_ptr() })
}

fn flagged(form: &ffi::AVPixFmtDescriptor, flag: c_int) -> bool {
    form.flags & flag as u64 != 0
}

fn most(depth: c_int) -> f32 {
    ((1u64 << depth) - 1) as f32
}

fn set_matrix(scaler: &mut scaling::Context, colors: Colors) {
    let matrix = match colors.matrix {
        Matrix::Bt709 => ffi::SWS_CS_ITU709,
        Matrix::Bt2020 => ffi::SWS_CS_BT2020,
        Matrix::Bt601 => ffi::SWS_CS_ITU601,
    } as c_int;
    // SAFETY: a live scaler; sws_getCoefficients returns static FFmpeg tables.
    unsafe {
        ffi::sws_setColorspaceDetails(
            scaler.as_mut_ptr(),
            ffi::sws_getCoefficients(matrix),
            c_int::from(colors.full_range),
            ffi::sws_getCoefficients(ffi::SWS_CS_DEFAULT as c_int),
            1,
            0,
            1 << 16,
            1 << 16,
        );
    }
}
