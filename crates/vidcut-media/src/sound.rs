use vidcut_project::model::TrackFormat;

use crate::error::{Error, Result};
use crate::ffmpeg::{self, ffi, format, frame};

pub type Reads = Box<dyn FnMut(usize) -> Result<Vec<f32>>>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChannelMap<'a> {
    pub channels: &'a [u32],
    pub format: TrackFormat,
    pub slots: &'a [u32],
}

pub const DECLICK_MS: u32 = 3;

pub fn sample_format(n: i32) -> Option<ffi::AVSampleFormat> {
    let min = ffi::AVSampleFormat::AV_SAMPLE_FMT_NONE as i32;
    let max = ffi::AVSampleFormat::AV_SAMPLE_FMT_NB as i32;
    if n < min || n > max {
        return None;
    }
    // SAFETY: the discriminants from NONE through NB are contiguous.
    Some(unsafe { std::mem::transmute::<i32, ffi::AVSampleFormat>(n) })
}

pub fn loudness_weights(format: Option<TrackFormat>, channels: u16) -> Vec<f64> {
    use vidcut_project::loudness::SURROUND;
    let count = usize::from(channels.max(1));
    let mask = track_mask(format, channels);
    let lfe = ffi::AV_CH_LOW_FREQUENCY | ffi::AV_CH_LOW_FREQUENCY_2;
    let side = ffi::AV_CH_SIDE_LEFT | ffi::AV_CH_SIDE_RIGHT;
    let back = ffi::AV_CH_BACK_LEFT | ffi::AV_CH_BACK_RIGHT;
    let surround = if mask & side != 0 { side } else { side | back };
    let weights: Vec<f64> = (bits(mask).into_iter())
        .map(|bit| match bit {
            _ if bit & lfe != 0 => 0.0,
            _ if bit & surround != 0 => SURROUND,
            _ => 1.0,
        })
        .collect();
    if weights.len() == count {
        weights
    } else {
        vec![1.0; count]
    }
}

pub fn channel_layout(channels: u16) -> ffmpeg::ChannelLayout {
    let standard = ffmpeg::ChannelLayout::default(i32::from(channels));
    if !standard.is_empty() {
        return standard;
    }
    let mut mask = ffmpeg::ChannelLayout::_22POINT2.bits();
    while mask.count_ones() > u32::from(channels) {
        mask &= !(1 << mask.ilog2());
    }
    let (left, right) = (ffi::AV_CH_TOP_FRONT_LEFT, ffi::AV_CH_TOP_FRONT_RIGHT);
    if mask & (left | right) == left {
        mask ^= left | ffi::AV_CH_TOP_FRONT_CENTER;
    }
    layout_of(mask)
}

fn layout_of(mask: u64) -> ffmpeg::ChannelLayout {
    // SAFETY: the layout is a plain struct that `av_channel_layout_from_mask` fills.
    unsafe {
        let mut layout: ffi::AVChannelLayout = std::mem::zeroed();
        ffi::av_channel_layout_from_mask(&mut layout, mask);
        layout.into()
    }
}

pub fn layout_in_order(speakers: &[u64]) -> ffmpeg::ChannelLayout {
    if speakers.is_sorted() {
        return layout_of(speakers.iter().fold(0, |m, s| m | s));
    }
    let names: Vec<String> = speakers.iter().map(|&s| speaker_names(s)).collect();
    let names = std::ffi::CString::new(names.join("+")).unwrap_or_default();
    // SAFETY: the layout is a plain struct that `av_channel_layout_from_string` fills.
    unsafe {
        let mut layout: ffi::AVChannelLayout = std::mem::zeroed();
        ffi::av_channel_layout_from_string(&mut layout, names.as_ptr());
        layout.into()
    }
}

pub fn bits(mask: u64) -> Vec<u64> {
    (0..64)
        .map(|b| 1u64 << b)
        .filter(|bit| mask & bit != 0)
        .collect()
}

pub fn track_mask(format: Option<TrackFormat>, channels: u16) -> u64 {
    match format {
        Some(f) if f.channels() == usize::from(channels) => mask_of(f),
        _ => channel_layout(channels).bits(),
    }
}

pub fn layout_name(mask: u64) -> String {
    let layout = layout_of(mask).0;
    let mut buf = [0 as std::ffi::c_char; 64];
    // SAFETY: describes the layout into a buffer of its length, which FFmpeg ends with a NUL.
    unsafe {
        match ffi::av_channel_layout_describe(&layout, buf.as_mut_ptr(), buf.len()) {
            n if n > 0 => std::ffi::CStr::from_ptr(buf.as_ptr())
                .to_string_lossy()
                .into(),
            _ => format!("{} channels", mask.count_ones()),
        }
    }
}

pub fn speaker_names(mask: u64) -> String {
    let layout = layout_of(mask).0;
    let names: Vec<String> = (0..layout.nb_channels.max(0) as u32)
        .map(|i| {
            let mut buf = [0 as std::ffi::c_char; 32];
            // SAFETY: names one channel of the layout into a buffer of its length, NUL-ended.
            unsafe {
                let ch = ffi::av_channel_layout_channel_from_index(&layout, i);
                ffi::av_channel_name(buf.as_mut_ptr(), buf.len(), ch);
                std::ffi::CStr::from_ptr(buf.as_ptr())
                    .to_string_lossy()
                    .into()
            }
        })
        .collect();
    names.join("+")
}

pub const MONO_TO_STEREO: [f64; 2] = [1.0, 1.0];

pub struct Resampler {
    swr: *mut ffi::SwrContext,
    channels: usize,
    input: (i32, i32, i32),
}

// SAFETY: the context is only used through `&mut self`.
unsafe impl Send for Resampler {}

impl Drop for Resampler {
    fn drop(&mut self) {
        unsafe { ffi::swr_free(&mut self.swr) };
    }
}

impl Resampler {
    pub fn new(src: &frame::Audio, rate: u32, channels: u16) -> Result<Self> {
        Self::heard(src, rate, channels, ChannelMap::default())
    }

    pub fn heard(
        src: &frame::Audio,
        rate: u32,
        channels: u16,
        heard: ChannelMap<'_>,
    ) -> Result<Self> {
        Self::heard_in(src, rate, channel_layout(channels).bits(), heard)
    }

    pub fn heard_in(
        src: &frame::Audio,
        rate: u32,
        mask: u64,
        heard: ChannelMap<'_>,
    ) -> Result<Self> {
        let channels = mask.count_ones() as u16;
        unsafe {
            let f = &*src.as_ptr();
            let Some(in_fmt) = sample_format(f.format) else {
                return Err(Error::Invalid(format!(
                    "cannot convert audio ({} Hz, {} channels) to {rate} Hz",
                    f.sample_rate, f.ch_layout.nb_channels
                )));
            };
            let mut in_layout: ffi::AVChannelLayout = std::mem::zeroed();
            if f.ch_layout.order == ffi::AVChannelOrder::AV_CHANNEL_ORDER_UNSPEC
                || f.ch_layout.nb_channels == 0
            {
                ffi::av_channel_layout_default(&mut in_layout, f.ch_layout.nb_channels.max(1));
            } else {
                ffi::av_channel_layout_copy(&mut in_layout, &f.ch_layout);
            }
            let mut out_layout: ffi::AVChannelLayout = std::mem::zeroed();
            ffi::av_channel_layout_from_mask(&mut out_layout, mask);
            let mut swr = std::ptr::null_mut();
            let ret = ffi::swr_alloc_set_opts2(
                &mut swr,
                &out_layout,
                ffi::AVSampleFormat::AV_SAMPLE_FMT_FLT,
                rate as i32,
                &in_layout,
                in_fmt,
                f.sample_rate,
                0,
                std::ptr::null_mut(),
            );
            let ins = usize::try_from(in_layout.nb_channels).unwrap_or(1);
            let ret = if ret < 0 {
                ret
            } else if !heard.channels.is_empty() {
                match heard_matrix(heard, ins, &out_layout) {
                    Some(m) => ffi::swr_set_matrix(swr, m.as_ptr(), ins as i32),
                    None => -1,
                }
            } else if in_layout.nb_channels == 1 && channels == 2 {
                ffi::swr_set_matrix(swr, MONO_TO_STEREO.as_ptr(), 1)
            } else {
                ret
            };
            ffi::av_channel_layout_uninit(&mut in_layout);
            ffi::av_channel_layout_uninit(&mut out_layout);
            if ret < 0 || ffi::swr_init(swr) < 0 {
                ffi::swr_free(&mut swr);
                return Err(Error::Invalid(format!(
                    "cannot convert audio ({} Hz, {} channels) to {rate} Hz",
                    f.sample_rate, f.ch_layout.nb_channels
                )));
            }
            Ok(Self {
                swr,
                channels: usize::from(channels),
                input: (f.format, f.sample_rate, f.ch_layout.nb_channels),
            })
        }
    }

    pub fn between(from: u32, to: u32, channels: u16) -> Result<Self> {
        unsafe {
            let mut layout: ffi::AVChannelLayout = channel_layout(channels).into();
            let flt = ffi::AVSampleFormat::AV_SAMPLE_FMT_FLT;
            let mut swr = std::ptr::null_mut();
            let ret = ffi::swr_alloc_set_opts2(
                &mut swr,
                &layout,
                flt,
                to as i32,
                &layout,
                flt,
                from as i32,
                0,
                std::ptr::null_mut(),
            );
            ffi::av_channel_layout_uninit(&mut layout);
            if ret < 0 || ffi::swr_init(swr) < 0 {
                ffi::swr_free(&mut swr);
                return Err(Error::Invalid(format!(
                    "cannot convert audio from {from} Hz to {to} Hz"
                )));
            }
            Ok(Self {
                swr,
                channels: usize::from(channels),
                input: (flt as i32, from as i32, i32::from(channels)),
            })
        }
    }

    pub fn channels_in(&self) -> i32 {
        self.input.2
    }

    pub fn matches(&self, src: &frame::Audio) -> bool {
        let f = unsafe { &*src.as_ptr() };
        self.input == (f.format, f.sample_rate, f.ch_layout.nb_channels)
    }

    pub fn convert_samples(&mut self, input: &[f32], out: &mut Vec<f32>) -> Result<()> {
        let planes = [input.as_ptr() as *const u8];
        let count = (input.len() / self.channels.max(1)) as i32;
        unsafe { self.run(planes.as_ptr(), count, out) }
    }

    pub fn convert(&mut self, src: Option<&frame::Audio>, out: &mut Vec<f32>) -> Result<()> {
        let (inp, in_count) = match src {
            Some(f) => unsafe {
                (
                    (*f.as_ptr()).extended_data as *const *const u8,
                    (*f.as_ptr()).nb_samples,
                )
            },
            None => (std::ptr::null(), 0),
        };
        unsafe { self.run(inp, in_count, out) }
    }

    unsafe fn run(
        &mut self,
        inp: *const *const u8,
        in_count: i32,
        out: &mut Vec<f32>,
    ) -> Result<()> {
        unsafe {
            let room = ffi::swr_get_out_samples(self.swr, in_count).max(0) as usize + 32;
            let start = out.len();
            out.resize(start + room * self.channels, 0.0);
            let dst = out[start..].as_mut_ptr() as *mut u8;
            let n = ffi::swr_convert(self.swr, &dst, room as i32, inp, in_count);
            if n < 0 {
                out.truncate(start);
                return Err(Error::Ffmpeg {
                    context: "converting audio".into(),
                    source: ffmpeg::Error::from(n),
                });
            }
            out.truncate(start + n as usize * self.channels);
        }
        Ok(())
    }
}

pub fn frame_channels(src: &frame::Audio) -> u16 {
    // SAFETY: the frame pointer is valid for the life of `src`.
    let n = unsafe { (*src.as_ptr()).ch_layout.nb_channels };
    u16::try_from(n).unwrap_or(1).max(1)
}

pub fn speakers(format: TrackFormat) -> Vec<u64> {
    let (l, r, c, lfe) = (
        ffi::AV_CH_FRONT_LEFT,
        ffi::AV_CH_FRONT_RIGHT,
        ffi::AV_CH_FRONT_CENTER,
        ffi::AV_CH_LOW_FREQUENCY,
    );
    let (sl, sr, bl, br, bc) = (
        ffi::AV_CH_SIDE_LEFT,
        ffi::AV_CH_SIDE_RIGHT,
        ffi::AV_CH_BACK_LEFT,
        ffi::AV_CH_BACK_RIGHT,
        ffi::AV_CH_BACK_CENTER,
    );
    match format {
        TrackFormat::Mono => vec![c],
        TrackFormat::Stereo => vec![l, r],
        TrackFormat::Lrc => vec![l, r, c],
        TrackFormat::Lcr => vec![l, c, r],
        TrackFormat::Lrcs => vec![l, r, c, bc],
        TrackFormat::Lcrs => vec![l, c, r, bc],
        TrackFormat::Quad => vec![l, r, bl, br],
        TrackFormat::Five => vec![l, r, c, bl, br],
        TrackFormat::FiveFilm => vec![l, c, r, bl, br],
        TrackFormat::FiveOne => vec![l, r, c, lfe, bl, br],
        TrackFormat::FiveOneFilm => vec![l, c, r, bl, br, lfe],
        TrackFormat::Seven => vec![l, r, c, sl, sr, bl, br],
        TrackFormat::SevenFilm => vec![l, c, r, sl, sr, bl, br],
        TrackFormat::SevenOne => vec![l, r, c, lfe, sl, sr, bl, br],
        TrackFormat::SevenOneFilm => vec![l, c, r, sl, sr, bl, br, lfe],
        TrackFormat::Adaptive(n) => bits(channel_layout(u16::from(n)).bits()),
    }
}

const MATRIX_SIDE: usize = 64;

pub fn downmix(speakers: &[u64], out: &ffi::AVChannelLayout) -> Option<Vec<Vec<f64>>> {
    let mask = speakers.iter().fold(0, |m, s| m | s);
    let outs = usize::try_from(out.nb_channels).ok()?;
    // SAFETY: both layouts are valid; the matrix has all the 64 × 64 values that FFmpeg touches.
    unsafe {
        let mut layout: ffi::AVChannelLayout = std::mem::zeroed();
        if ffi::av_channel_layout_from_mask(&mut layout, mask) < 0 {
            return None;
        }
        let mut m = vec![0.0f64; MATRIX_SIDE * MATRIX_SIDE];
        let ret = ffi::swr_build_matrix2(
            &layout,
            out,
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
            0.0,
            f64::from(i32::MAX),
            1.0,
            m.as_mut_ptr(),
            MATRIX_SIDE as isize,
            ffi::AVMatrixEncoding::AV_MATRIX_ENCODING_NONE,
            std::ptr::null_mut(),
        );
        ffi::av_channel_layout_uninit(&mut layout);
        if ret < 0 {
            return None;
        }
        Some(
            speakers
                .iter()
                .map(|&s| (mask & (s - 1)).count_ones() as usize)
                .map(|k| (0..outs).map(|o| m[o * MATRIX_SIDE + k]).collect())
                .collect(),
        )
    }
}

pub fn mask_of(format: TrackFormat) -> u64 {
    speakers(format).iter().fold(0, |m, s| m | s)
}

fn heard_matrix(heard: ChannelMap<'_>, ins: usize, out: &ffi::AVChannelLayout) -> Option<Vec<f64>> {
    let outs = usize::try_from(out.nb_channels).ok()?;
    let one = heard.slots.is_empty() && heard.channels.len() == 1 && heard.format.spreads_mono();
    let spoken = if one {
        vec![ffi::AV_CH_FRONT_CENTER]
    } else {
        speakers(heard.format)
    };
    let columns = if one && outs == 2 {
        vec![MONO_TO_STEREO.to_vec()]
    } else {
        downmix(&spoken, out)?
    };
    let mut m = vec![0.0; outs * ins.max(1)];
    for (i, &ch) in heard.channels.iter().enumerate() {
        let slot = heard.slots.get(i).copied().unwrap_or(i as u32) as usize;
        let Some(weights) = columns.get(slot) else {
            continue;
        };
        let ch = ch as usize;
        if ch >= ins {
            continue;
        }
        for (o, w) in weights.iter().enumerate() {
            m[o * ins + ch] += w;
        }
    }
    Some(m)
}

pub fn discard_others(input: &format::context::Input, keep: usize) {
    unsafe {
        let ctx = &*input.as_ptr();
        for i in 0..ctx.nb_streams as usize {
            if i != keep {
                (**ctx.streams.add(i)).discard = ffi::AVDiscard::AVDISCARD_ALL;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heard_matrix_routes_multistream_slots_independently() {
        let mut out: ffi::AVChannelLayout = unsafe { std::mem::zeroed() };
        unsafe { ffi::av_channel_layout_from_mask(&mut out, channel_layout(2).bits()) };
        let adaptive_slot1 = ChannelMap {
            channels: &[0],
            format: TrackFormat::Adaptive(2),
            slots: &[1],
        };
        let m1 = heard_matrix(adaptive_slot1, 1, &out).unwrap();
        assert_eq!(m1, vec![0.0, 1.0]);
        let stereo_slot0 = ChannelMap {
            channels: &[0],
            format: TrackFormat::Stereo,
            slots: &[0],
        };
        let m0 = heard_matrix(stereo_slot0, 1, &out).unwrap();
        assert_eq!(m0, vec![1.0, 0.0]);
        unsafe { ffi::av_channel_layout_uninit(&mut out) };
    }
}
