use std::path::{Path, PathBuf};
use std::sync::Arc;

use vidcut_core::automation::Curve;
use vidcut_core::dynamics::{Dynamics, DynamicsMeter};
use vidcut_core::equalizer::Filter;
use vidcut_core::leveler::Leveler;
use vidcut_core::model::{
    AudioPlugin, ClipCompressor, EffectsOrder, ElasticWave, Equalizer, Insert, StripStage,
    TrackDynamics, TrackEqualizer, TrackFormat,
};
use vidcut_core::render::{
    AudioPiece, BusMix, Dip, Ducking, Fade, Heard, PanLaw, RenderPlan, SidechainMix, Strip, Submix,
};

use super::ahead::Ahead;
use crate::denoise::Denoiser;
use crate::error::{Error, Result};
use crate::ffmpeg::{self, codec, ffi, format, frame, media};
use crate::isolate::Isolator;
use crate::plugins::HostedPlugin;
use crate::reverb::Reverberator;
use crate::stretch::Stretch;

const PLUGIN_MAX_BLOCK: usize = 4096;

pub(crate) fn sample_format(n: i32) -> Option<ffi::AVSampleFormat> {
    let min = ffi::AVSampleFormat::AV_SAMPLE_FMT_NONE as i32;
    let max = ffi::AVSampleFormat::AV_SAMPLE_FMT_NB as i32;
    if n < min || n > max {
        return None;
    }
    // SAFETY: the discriminants from NONE through NB are contiguous.
    Some(unsafe { std::mem::transmute::<i32, ffi::AVSampleFormat>(n) })
}

pub fn loudness_weights(channels: u16) -> Vec<f64> {
    use vidcut_core::loudness::SURROUND;
    let count = usize::from(channels.max(1));
    let mask = channel_layout(channels).bits();
    let lfe = ffi::AV_CH_LOW_FREQUENCY | ffi::AV_CH_LOW_FREQUENCY_2;
    let side = ffi::AV_CH_SIDE_LEFT | ffi::AV_CH_SIDE_RIGHT;
    let back = ffi::AV_CH_BACK_LEFT | ffi::AV_CH_BACK_RIGHT;
    let surround = if mask & side != 0 { side } else { side | back };
    let weights: Vec<f64> = (0..64)
        .map(|b| 1u64 << b)
        .filter(|bit| mask & bit != 0)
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

pub(crate) fn channel_layout(channels: u16) -> ffmpeg::ChannelLayout {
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
    // SAFETY: the layout is a plain struct that `av_channel_layout_from_mask` fills.
    unsafe {
        let mut layout: ffi::AVChannelLayout = std::mem::zeroed();
        ffi::av_channel_layout_from_mask(&mut layout, mask);
        layout.into()
    }
}

const MONO_TO_STEREO: [f64; 2] = [1.0, 1.0];

pub(crate) struct Resampler {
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

pub(crate) fn frame_channels(src: &frame::Audio) -> u16 {
    // SAFETY: the frame pointer is valid for the life of `src`.
    let n = unsafe { (*src.as_ptr()).ch_layout.nb_channels };
    u16::try_from(n).unwrap_or(1).max(1)
}

fn speakers(format: TrackFormat) -> Vec<u64> {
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
        TrackFormat::Five => vec![l, r, c, sl, sr],
        TrackFormat::FiveFilm => vec![l, c, r, sl, sr],
        TrackFormat::FiveOne => vec![l, r, c, lfe, sl, sr],
        TrackFormat::FiveOneFilm => vec![l, c, r, sl, sr, lfe],
        TrackFormat::Seven => vec![l, r, c, sl, sr, bl, br],
        TrackFormat::SevenFilm => vec![l, c, r, sl, sr, bl, br],
        TrackFormat::SevenOne => vec![l, r, c, lfe, sl, sr, bl, br],
        TrackFormat::SevenOneFilm => vec![l, c, r, sl, sr, bl, br, lfe],
        TrackFormat::Adaptive(n) => {
            let mask = channel_layout(u16::from(n)).bits();
            (0..64)
                .map(|b| 1u64 << b)
                .filter(|bit| mask & bit != 0)
                .collect()
        }
    }
}

const MATRIX_SIDE: usize = 64;

fn downmix(speakers: &[u64], out: &ffi::AVChannelLayout) -> Option<Vec<Vec<f64>>> {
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

fn mask_of(format: TrackFormat) -> u64 {
    speakers(format).iter().fold(0, |m, s| m | s)
}

fn strip_mask(strip: &Strip, routed: bool, mix: u64) -> u64 {
    match strip.format {
        Some(f) if routed => mask_of(f),
        _ => mix,
    }
}

pub fn unheard_reverbs(plan: &RenderPlan) -> Vec<&str> {
    let mix = channel_layout(plan.channels).bits();
    let mut wide = vec![false; plan.audio.len()];
    let mut inserted = vec![false; plan.audio.len()];
    for s in &plan.strips {
        let mask = strip_mask(s, !plan.buses.is_empty(), mix);
        let over = mask.count_ones() as usize > vidcut_core::reverb::MOST_CHANNELS;
        let reverb = s.inserts.iter().any(|i| matches!(i, Insert::Reverb(_)));
        for &lane in &s.lanes {
            if let Some(w) = wide.get_mut(lane) {
                *w = over;
            }
            if let Some(r) = inserted.get_mut(lane) {
                *r = over && reverb;
            }
        }
    }
    let mut out: Vec<&str> = (plan.audio.iter().zip(wide).zip(inserted))
        .flat_map(|((lane, w), r)| lane.iter().map(move |piece| (piece, w, r)))
        .filter_map(|(piece, wide, inserted)| match piece {
            AudioPiece::Source { media, reverb, .. } if inserted || (wide && reverb.is_some()) => {
                Some(&**media)
            }
            _ => None,
        })
        .collect();
    for b in &plan.buses {
        if b.format.channels() > vidcut_core::reverb::MOST_CHANNELS
            && b.inserts.iter().any(|i| matches!(i, Insert::Reverb(_)))
        {
            out.push(b.id.as_str());
        }
    }
    out
}

fn bits(mask: u64) -> Vec<u64> {
    (0..64)
        .map(|b| 1u64 << b)
        .filter(|bit| mask & bit != 0)
        .collect()
}

fn downmix_to(from: &[u64], to: u64) -> Option<Vec<Vec<f64>>> {
    // SAFETY: the layout is a plain struct that `av_channel_layout_from_mask` fills.
    unsafe {
        let mut out: ffi::AVChannelLayout = std::mem::zeroed();
        ffi::av_channel_layout_from_mask(&mut out, to);
        let columns = downmix(from, &out);
        ffi::av_channel_layout_uninit(&mut out);
        columns
    }
}

const HALF: f64 = std::f64::consts::FRAC_1_SQRT_2;
const PAN_STEP: usize = 64;
const FRONT: u64 = ffi::AV_CH_FRONT_LEFT | ffi::AV_CH_FRONT_RIGHT;
const SIDES: u64 = ffi::AV_CH_SIDE_LEFT | ffi::AV_CH_SIDE_RIGHT;
const BACKS: u64 = ffi::AV_CH_BACK_LEFT | ffi::AV_CH_BACK_RIGHT;
const LEFTS: u64 = ffi::AV_CH_FRONT_LEFT | ffi::AV_CH_SIDE_LEFT | ffi::AV_CH_BACK_LEFT;
const RIGHTS: u64 = ffi::AV_CH_FRONT_RIGHT | ffi::AV_CH_SIDE_RIGHT | ffi::AV_CH_BACK_RIGHT;

fn channels_of(mask: u64, speakers: u64) -> u64 {
    bits(mask & speakers)
        .iter()
        .fold(0, |m, s| m | 1 << (mask & (s - 1)).count_ones())
}

fn pan_sides(sum: &mut [f32], mask: u64, (left, right): (f32, f32)) {
    let (lefts, rights) = (channels_of(mask, LEFTS), channels_of(mask, RIGHTS));
    for frame in sum.chunks_exact_mut(mask.count_ones() as usize) {
        for (c, s) in frame.iter_mut().enumerate() {
            if lefts >> c & 1 == 1 {
                *s *= left;
            } else if rights >> c & 1 == 1 {
                *s *= right;
            }
        }
    }
}

fn surround(mask: u64) -> u64 {
    if mask & BACKS == BACKS {
        BACKS
    } else if mask & SIDES == SIDES {
        SIDES
    } else {
        0
    }
}

fn sides(mask: u64) -> u64 {
    if mask & BACKS == BACKS && mask & SIDES == SIDES {
        SIDES
    } else {
        0
    }
}

fn half_of(pair: u64, speaker: u64) -> u64 {
    let low = pair.isolate_lowest_one();
    if speaker & LEFTS != 0 {
        low
    } else {
        pair & !low
    }
}

fn placed(from: u64, to: u64, fold: f64) -> Option<Vec<f32>> {
    if from == to {
        return None;
    }
    let (c, lfe, bc) = (
        ffi::AV_CH_FRONT_CENTER,
        ffi::AV_CH_LOW_FREQUENCY,
        ffi::AV_CH_BACK_CENTER,
    );
    if to == c {
        let n = from.count_ones() as usize;
        let front = placed(from, FRONT, fold).unwrap_or_else(|| vec![1.0, 0.0, 0.0, 1.0]);
        return Some(
            (0..n)
                .map(|i| front[i].powi(2) + front[n + i].powi(2))
                .collect(),
        );
    }
    let deep = if sides(from) != 0 { fold * fold } else { fold };
    let (ins, outs) = (bits(from), bits(to));
    let mut m = vec![0.0f32; ins.len() * outs.len()];
    let mut other = Vec::new();
    {
        let mut put = |i: usize, speakers: u64, w: f64| {
            for (o, _) in outs.iter().enumerate().filter(|(_, s)| **s & speakers != 0) {
                m[o * ins.len() + i] += w as f32;
            }
        };
        for (i, &s) in ins.iter().enumerate() {
            let pair = |p: u64| half_of(p, s);
            if s == lfe || s & FRONT != 0 || (s == c && to & c != 0) {
                put(i, s, 1.0);
            } else if s == c {
                put(i, FRONT, HALF);
            } else if s & surround(from) != 0 {
                match surround(to) {
                    0 => put(i, pair(FRONT), deep),
                    t => put(i, pair(t), 1.0),
                }
            } else if s & sides(from) != 0 {
                match (sides(to), surround(to)) {
                    (0, 0) => put(i, pair(FRONT), 1.0),
                    (0, t) => {
                        put(i, pair(FRONT), HALF);
                        put(i, pair(t), HALF);
                    }
                    (t, _) => put(i, pair(t), 1.0),
                }
            } else if s == bc && to & bc == 0 {
                match surround(to) {
                    0 => put(i, FRONT, HALF),
                    t => put(i, t, HALF),
                }
            } else if to & s != 0 {
                put(i, s, 1.0);
            } else {
                other.push(i);
            }
        }
    }
    if !other.is_empty()
        && let Some(columns) = downmix_to(&ins, to)
    {
        for i in other {
            for (o, w) in columns[i].iter().enumerate() {
                m[o * ins.len() + i] += *w as f32;
            }
        }
    }
    Some(m)
}

fn conversion(from: u64, to: u64) -> Option<Vec<f32>> {
    if from == to {
        return None;
    }
    let (ins, outs) = (from.count_ones() as usize, to.count_ones() as usize);
    if from == ffi::AV_CH_FRONT_CENTER && to == FRONT {
        return Some(MONO_TO_STEREO.iter().map(|&w| w as f32).collect());
    }
    let from = bits(from);
    let columns = downmix_to(&from, to);
    let to = bits(to);
    let mut m = vec![0.0f32; outs * ins];
    match columns {
        Some(columns) => {
            for (i, column) in columns.iter().enumerate() {
                for (o, w) in column.iter().enumerate() {
                    m[o * ins + i] = *w as f32;
                }
            }
        }
        None => {
            for (i, speaker) in from.iter().enumerate() {
                if let Some(o) = to.iter().position(|t| t == speaker) {
                    m[o * ins + i] = 1.0;
                }
            }
        }
    }
    Some(m)
}

fn mono_gains_into(to: u64, law: PanLaw, pan: f64, out: &mut [f32; 64]) -> usize {
    let c = ffi::AV_CH_FRONT_CENTER;
    let none = f64::NEG_INFINITY;
    let (left, right, center) = if to & c == 0 {
        let (left, right) = law.db(pan);
        (left, right, none)
    } else {
        let (center, side) = law.db(2.0 * pan.abs() - 100.0);
        match pan < 0.0 {
            true => (side, none, center),
            false => (none, side, center),
        }
    };
    let mut n = 0;
    let mut rem = to;
    while rem != 0 {
        let bit = rem.isolate_lowest_one();
        rem ^= bit;
        out[n] = if bit == ffi::AV_CH_FRONT_LEFT {
            decibels(left)
        } else if bit == ffi::AV_CH_FRONT_RIGHT {
            decibels(right)
        } else if bit == c {
            decibels(center)
        } else {
            0.0
        };
        n += 1;
    }
    n
}

fn mono_gains(to: u64, law: PanLaw, pan: f64) -> Vec<f32> {
    let mut buf = [0.0f32; 64];
    let n = mono_gains_into(to, law, pan, &mut buf);
    buf[..n].to_vec()
}

fn aimed(from: u64, to: u64, law: PanLaw, pan: f64) -> Option<Vec<f32>> {
    if from == ffi::AV_CH_FRONT_CENTER && to & FRONT == FRONT {
        return Some(mono_gains(to, law, pan));
    }
    let m = placed(from, to, HALF);
    let (left, right) = law.track_gains(pan);
    if from.count_ones() < 2 || to.count_ones() < 2 || (left, right) == (1.0, 1.0) {
        return m;
    }
    let n = from.count_ones() as usize;
    let mut m = m.unwrap_or_else(|| {
        (0..n * n)
            .map(|k| if k / n == k % n { 1.0 } else { 0.0 })
            .collect()
    });
    let (lefts, rights) = (channels_of(from, LEFTS), channels_of(from, RIGHTS));
    for row in m.chunks_exact_mut(n) {
        for (i, w) in row.iter_mut().enumerate() {
            if lefts >> i & 1 == 1 {
                *w *= left;
            } else if rights >> i & 1 == 1 {
                *w *= right;
            }
        }
    }
    Some(m)
}

fn add_converted(from: &[f32], ins: usize, into: &mut [f32], outs: usize, m: Option<&[f32]>) {
    add_converted_scaled(from, ins, into, outs, m, 1.0);
}

fn add_converted_scaled(
    from: &[f32],
    ins: usize,
    into: &mut [f32],
    outs: usize,
    m: Option<&[f32]>,
    gain: f32,
) {
    let Some(m) = m else {
        if gain == 1.0 {
            for (o, s) in into.iter_mut().zip(from) {
                *o += s;
            }
        } else {
            for (o, s) in into.iter_mut().zip(from) {
                *o += s * gain;
            }
        }
        return;
    };
    for (frame, mixed) in from.chunks_exact(ins).zip(into.chunks_exact_mut(outs)) {
        for (o, row) in mixed.iter_mut().zip(m.chunks_exact(ins)) {
            *o += row.iter().zip(frame).map(|(w, s)| w * s).sum::<f32>() * gain;
        }
    }
}

fn bus_send_matrix(
    from: u64,
    to: u64,
    format: TrackFormat,
    bus_pan: f64,
    send_pan: Option<f64>,
) -> Option<Vec<f32>> {
    if from == FRONT && to == ffi::AV_CH_FRONT_CENTER {
        return Some(vec![HALF as f32, HALF as f32]);
    }
    let pan = match format {
        TrackFormat::Mono => send_pan.unwrap_or(0.0),
        _ => bus_pan,
    };
    aimed(from, to, PanLaw::of(format), pan)
}

fn heard_matrix(heard: &Heard, ins: usize, out: &ffi::AVChannelLayout) -> Option<Vec<f64>> {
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

impl Resampler {
    pub(crate) fn new(src: &frame::Audio, rate: u32, channels: u16) -> Result<Self> {
        Self::heard(src, rate, channels, &Heard::default())
    }

    pub(crate) fn heard(
        src: &frame::Audio,
        rate: u32,
        channels: u16,
        heard: &Heard,
    ) -> Result<Self> {
        Self::heard_in(src, rate, channel_layout(channels).bits(), heard)
    }

    fn heard_in(src: &frame::Audio, rate: u32, mask: u64, heard: &Heard) -> Result<Self> {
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

    pub(crate) fn between(from: u32, to: u32, channels: u16) -> Result<Self> {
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

    pub(crate) fn matches(&self, src: &frame::Audio) -> bool {
        let f = unsafe { &*src.as_ptr() };
        self.input == (f.format, f.sample_rate, f.ch_layout.nb_channels)
    }

    pub(crate) fn convert_samples(&mut self, input: &[f32], out: &mut Vec<f32>) -> Result<()> {
        let planes = [input.as_ptr() as *const u8];
        let count = (input.len() / self.channels.max(1)) as i32;
        unsafe { self.run(planes.as_ptr(), count, out) }
    }

    pub(crate) fn convert(&mut self, src: Option<&frame::Audio>, out: &mut Vec<f32>) -> Result<()> {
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

struct SourceAudio {
    path: PathBuf,
    ordinal: u32,
    heard: Heard,
    input: format::context::Input,
    stream: usize,
    tick: f64,
    decoder: ffmpeg::decoder::Audio,
    resampler: Option<Resampler>,
    rate: u32,
    channels: u16,
    mask: u64,
    pending: Vec<f32>,
    cursor: usize,
    skip: usize,
    t0: f64,
    at: i64,
    next_in: Option<f64>,
    gap: usize,
    held: Option<frame::Audio>,
    end: Option<f64>,
    eof: bool,
}

const DECODE_AHEAD: i64 = 1;

impl SourceAudio {
    fn open(
        path: &Path,
        ordinal: u32,
        heard: Heard,
        start: f64,
        rate: u32,
        mask: u64,
    ) -> Result<Self> {
        crate::init();
        let input = crate::decode::open_file(path)?;
        let (index, tb, tick, stream_start, params) = {
            let stream = input
                .streams()
                .filter(|s| s.parameters().medium() == media::Type::Audio)
                .nth(ordinal as usize)
                .ok_or_else(|| {
                    Error::Invalid(format!("{}: no audio stream {ordinal}", path.display()))
                })?;
            let tb = stream.time_base();
            let tick = f64::from(tb.numerator()) / f64::from(tb.denominator());
            (
                stream.index(),
                tb,
                tick,
                stream.start_time(),
                stream.parameters(),
            )
        };
        discard_others(&input, index);
        let end = crate::decode::container_end(&input, stream_start, tick);
        let id = params.id();
        let decoder = crate::parts::decoder_opened(
            codec::context::Context::from_parameters(params).and_then(|mut c| {
                unsafe { (*c.as_mut_ptr()).pkt_timebase = tb.into() };
                c.decoder().audio()
            }),
            id,
            "audio",
        )?;
        let mut s = Self {
            path: path.to_path_buf(),
            ordinal,
            heard,
            input,
            stream: index,
            tick,
            decoder,
            resampler: None,
            rate,
            channels: mask.count_ones() as u16,
            mask,
            pending: Vec::new(),
            cursor: 0,
            skip: 0,
            t0: start,
            at: 0,
            next_in: None,
            gap: 0,
            held: None,
            end,
            eof: false,
        };
        s.seek(start)?;
        Ok(s)
    }

    fn channels_in(&self) -> Option<i32> {
        self.resampler.as_ref().map(|r| r.input.2)
    }

    fn reposition(&mut self, start: f64) -> Result<()> {
        let want = ((start - self.t0) * f64::from(self.rate)).round() as i64;
        let ahead = want - self.at;
        if (0..=DECODE_AHEAD * i64::from(self.rate)).contains(&ahead) {
            self.skip += ahead as usize;
            self.at = want;
            Ok(())
        } else {
            self.seek(start)
        }
    }

    fn seek(&mut self, start: f64) -> Result<()> {
        let mut back = 0.25;
        loop {
            let ts = ((start - back) / self.tick).floor() as i64;
            let at_start = ts <= 0 || back > 60.0;
            let ret = unsafe {
                ffi::avformat_seek_file(
                    self.input.as_mut_ptr(),
                    self.stream as i32,
                    i64::MIN,
                    ts,
                    ts,
                    0,
                )
            };
            if ret < 0 || at_start {
                unsafe {
                    ffi::avformat_seek_file(
                        self.input.as_mut_ptr(),
                        -1,
                        i64::MIN,
                        i64::MIN,
                        i64::MIN,
                        0,
                    )
                };
            }
            self.decoder.flush();
            self.pending.clear();
            self.cursor = 0;
            self.skip = 0;
            self.eof = false;
            self.resampler = None;
            (self.next_in, self.gap, self.held) = (None, 0, None);
            let Some(first) = self.decode()? else {
                self.eof = true;
                (self.t0, self.at) = (start, 0);
                return Ok(());
            };
            let t0 = first.timestamp().unwrap_or(0) as f64 * self.tick;
            if t0 > start + 0.5 / f64::from(self.rate) && !(ret < 0 || at_start) {
                back *= 2.0;
                continue;
            }
            if t0 - start > crate::decode::AUDIO_GAP {
                (self.t0, self.at) = (start, 0);
                self.next_in = Some(start);
            } else {
                self.skip = ((start - t0) * f64::from(self.rate)).round().max(0.0) as usize;
                (self.t0, self.at) = (t0, self.skip as i64);
            }
            self.push(first)?;
            return Ok(());
        }
    }

    fn decode(&mut self) -> Result<Option<frame::Audio>> {
        let mut damaged = 0;
        loop {
            let mut f = frame::Audio::empty();
            match self.decoder.receive_frame(&mut f) {
                Ok(()) => return Ok(Some(f)),
                Err(ffmpeg::Error::Eof) => return Ok(None),
                Err(ffmpeg::Error::Other {
                    errno: ffmpeg::util::error::EAGAIN,
                }) => {}
                Err(ffmpeg::Error::InvalidData) if damaged < crate::decode::DAMAGED_IN_A_ROW => {
                    damaged += 1;
                    continue;
                }
                Err(e) => {
                    return Err(Error::Ffmpeg {
                        context: "decoding audio".into(),
                        source: e,
                    });
                }
            }
            loop {
                let mut packet = ffmpeg::Packet::empty();
                match packet.read(&mut self.input) {
                    Ok(()) if packet.stream() == self.stream => {
                        crate::decode::send_packet(&mut self.decoder, &packet)?;
                        break;
                    }
                    Ok(()) => {}
                    Err(ffmpeg::Error::Eof) => {
                        let _ = self.decoder.send_eof();
                        break;
                    }
                    Err(e) => {
                        return Err(Error::Ffmpeg {
                            context: "reading audio".into(),
                            source: e,
                        });
                    }
                }
            }
        }
    }

    fn push(&mut self, f: frame::Audio) -> Result<()> {
        let start = f.timestamp().map(|t| t as f64 * self.tick);
        let frame_end = start.map(|t| t + f.samples() as f64 / f64::from(f.rate().max(1)));
        if let (Some(t), Some(next)) = (start, std::mem::replace(&mut self.next_in, frame_end)) {
            let gap = crate::decode::audio_gap(next, t, self.end);
            if gap > 0.0 {
                if let Some(mut r) = self.resampler.take() {
                    r.convert(None, &mut self.pending)?;
                }
                self.gap = (gap * f64::from(self.rate)).round() as usize;
                self.held = Some(f);
                return Ok(());
            }
        }
        self.convert(&f)
    }

    fn convert(&mut self, f: &frame::Audio) -> Result<()> {
        if self.resampler.as_ref().is_none_or(|r| !r.matches(f)) {
            if let Some(mut old) = self.resampler.take() {
                old.convert(None, &mut self.pending)?;
            }
            self.resampler = Some(Resampler::heard_in(f, self.rate, self.mask, &self.heard)?);
        }
        self.resampler
            .as_mut()
            .expect("set")
            .convert(Some(f), &mut self.pending)
    }

    fn read(&mut self, n: usize, out: &mut Vec<f32>) -> Result<()> {
        let ch = usize::from(self.channels);
        self.at += n as i64;
        loop {
            let available = (self.pending.len() - self.cursor) / ch;
            let drop = self.skip.min(available);
            self.cursor += drop * ch;
            self.skip -= drop;
            let available = (self.pending.len() - self.cursor) / ch;
            if self.skip == 0 && available >= n {
                out.extend_from_slice(&self.pending[self.cursor..self.cursor + n * ch]);
                self.cursor += n * ch;
                if self.cursor > 1 << 16 {
                    self.pending.drain(..self.cursor);
                    self.cursor = 0;
                }
                return Ok(());
            }
            if self.gap > 0 {
                let fill = self.gap.min(self.rate as usize);
                self.pending.resize(self.pending.len() + fill * ch, 0.0);
                self.gap -= fill;
                continue;
            }
            if let Some(f) = self.held.take() {
                self.convert(&f)?;
                continue;
            }
            if self.eof {
                let take = if self.skip == 0 { available.min(n) } else { 0 };
                out.extend_from_slice(&self.pending[self.cursor..self.cursor + take * ch]);
                self.cursor += take * ch;
                out.resize(out.len() + (n - take) * ch, 0.0);
                return Ok(());
            }
            match self.decode()? {
                Some(f) => self.push(f)?,
                None => {
                    if let Some(r) = self.resampler.as_mut() {
                        r.convert(None, &mut self.pending)?;
                    }
                    self.eof = true;
                }
            }
        }
    }
}

pub(crate) fn discard_others(input: &format::context::Input, keep: usize) {
    unsafe {
        let ctx = &*input.as_ptr();
        for i in 0..ctx.nb_streams as usize {
            if i != keep {
                (**ctx.streams.add(i)).discard = ffi::AVDiscard::AVDISCARD_ALL;
            }
        }
    }
}

const PREROLL_SECS: f64 = 0.02;

const LEAD_READ: i64 = 4096;

const BACK_SECS: f64 = 0.5;

struct Paced {
    speed: f64,
    stretch: Option<Stretch>,
    origin: f64,
    next: i64,
    bound: i64,
    made: Vec<f32>,
    scratch: Vec<f32>,
    cursor: usize,
    drop: usize,
}

impl Paced {
    fn new(
        (speed, wave): (f64, ElasticWave),
        origin: f64,
        (next, bound): (i64, i64),
        drop: usize,
        rate: u32,
        channels: u16,
    ) -> Self {
        let stretch = (speed.abs() != 1.0)
            .then(|| Stretch::mapped(vec![(0.0, 0.0, speed.abs())], wave, rate, channels));
        Self {
            speed,
            stretch,
            origin,
            next,
            bound,
            made: Vec::new(),
            scratch: Vec::new(),
            cursor: 0,
            drop,
        }
    }

    fn mapped(
        (speed, wave): (f64, ElasticWave),
        map: Vec<(f64, f64, f64)>,
        origin: f64,
        (next, bound): (i64, i64),
        drop: usize,
        rate: u32,
        channels: u16,
    ) -> Self {
        Self {
            speed,
            stretch: Some(Stretch::mapped(map, wave, rate, channels)),
            origin,
            next,
            bound,
            made: Vec::new(),
            scratch: Vec::new(),
            cursor: 0,
            drop,
        }
    }

    fn start(&self, rate: u32) -> f64 {
        let first = if self.speed < 0.0 {
            (self.next - back_samples(rate)).max(self.bound)
        } else {
            self.next
        };
        self.origin + first.max(0) as f64 / f64::from(rate)
    }

    fn read(&mut self, source: &mut SourceAudio, n: usize, out: &mut Vec<f32>) -> Result<()> {
        let (rate, channels, origin) = (source.rate, source.channels, self.origin);
        self.read_from(
            source,
            rate,
            channels,
            n,
            out,
            |s, len, buf| s.read(len, buf),
            |s, from| s.reposition(origin + from as f64 / f64::from(rate)),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn read_from<T>(
        &mut self,
        src: &mut T,
        rate: u32,
        channels: u16,
        n: usize,
        out: &mut Vec<f32>,
        mut read_samples: impl FnMut(&mut T, usize, &mut Vec<f32>) -> Result<()>,
        mut seek_sample: impl FnMut(&mut T, i64) -> Result<()>,
    ) -> Result<()> {
        let ch = usize::from(channels);
        if self.speed == 0.0 {
            out.resize(out.len() + n * ch, 0.0);
            return Ok(());
        }
        while (self.made.len() - self.cursor) / ch < n + self.drop {
            self.scratch.clear();
            let chunk = (rate / 10).max(1) as i64;
            if self.speed > 0.0 {
                let len = chunk.min(self.bound - self.next).max(0) as usize;
                read_samples(src, len, &mut self.scratch)?;
                self.next += len as i64;
                self.scratch
                    .resize(self.scratch.len().max(chunk as usize * ch), 0.0);
            } else {
                let from = (self.next - back_samples(rate)).max(self.bound).max(0);
                let len = (self.next - from) as usize;
                if len == 0 {
                    self.scratch.resize(chunk as usize * ch, 0.0);
                } else {
                    seek_sample(src, from)?;
                    read_samples(src, len, &mut self.scratch)?;
                    let count = self.scratch.len() / ch;
                    for i in 0..count / 2 {
                        let (a, b) = (i * ch, (count - 1 - i) * ch);
                        for c in 0..ch {
                            self.scratch.swap(a + c, b + c);
                        }
                    }
                    self.next = from;
                }
            }
            match self.stretch.as_mut() {
                Some(s) => {
                    for block in s.push(&self.scratch) {
                        self.made.extend_from_slice(&block.samples);
                    }
                }
                None => self.made.extend_from_slice(&self.scratch),
            }
        }
        self.cursor += std::mem::take(&mut self.drop) * ch;
        out.extend_from_slice(&self.made[self.cursor..self.cursor + n * ch]);
        self.cursor += n * ch;
        if self.cursor > 1 << 16 {
            self.made.drain(..self.cursor);
            self.cursor = 0;
        }
        Ok(())
    }
}

struct SubmixReader {
    mix: AudioMix,
    in_channels: usize,
    channels: u16,
    rate: u32,
    to_host: Option<Vec<f32>>,
    lead: i64,
    pos: i64,
}

impl SubmixReader {
    fn open(s: &Submix, rate: u32, host_mask: u64, declick: i64) -> Self {
        let mut mix = AudioMix::of(&s.audio, rate, s.channels, declick);
        mix.duck(&s.ducking);
        mix.arrange(&s.strips, &s.buses, s.bus);
        let from_mask = channel_layout(s.channels).bits();
        let to_host = conversion(from_mask, host_mask);
        let channels = host_mask.count_ones() as u16;
        Self {
            mix,
            in_channels: usize::from(s.channels.max(1)),
            channels,
            rate,
            to_host,
            lead: s.lead_samples.max(0),
            pos: 0,
        }
    }

    fn seek_to(&mut self, target: i64) -> Result<()> {
        let target = target.max(0);
        if target == self.pos {
            return Ok(());
        }
        let from = (target - self.lead).max(0);
        self.mix.seek(from);
        let mut skip = (target - from) as usize;
        while skip > 0 {
            let chunk = skip.min(2048);
            let _ = self.mix.read(chunk)?;
            skip -= chunk;
        }
        self.pos = target;
        Ok(())
    }

    fn read(&mut self, n: usize, out: &mut Vec<f32>) -> Result<()> {
        if n == 0 {
            return Ok(());
        }
        let raw = self.mix.read(n)?;
        self.pos += n as i64;
        let host_ch = usize::from(self.channels);
        match self.to_host.as_deref() {
            None => out.extend_from_slice(&raw),
            Some(m) => {
                let ins = self.in_channels;
                let frames = raw.len() / ins;
                out.reserve(frames * host_ch);
                for frame in raw.chunks_exact(ins) {
                    for row in m.chunks_exact(ins) {
                        let v: f32 = row.iter().zip(frame).map(|(w, s)| w * s).sum();
                        out.push(v);
                    }
                }
            }
        }
        Ok(())
    }
}

fn back_samples(rate: u32) -> i64 {
    (f64::from(rate) * BACK_SECS).round() as i64
}

struct Lane {
    pieces: Vec<AudioPiece>,
    piece: usize,
    pos: i64,
    started: bool,
    source: Option<SourceAudio>,
    submix: Option<Box<SubmixReader>>,
    paced: Option<Paced>,
    ahead: Ahead<SourceAudio, (PathBuf, u32, Heard, u64)>,
    declick: i64,
    scratch: Vec<f32>,
    trim: f32,
    bused: bool,
    track_pan: f64,
    track_law: PanLaw,
    isolator: Option<Isolator>,
    filter: Option<Filter<Equalizer>>,
    leveler: Option<Leveler>,
    dynamics: Option<(ClipCompressor, Dynamics)>,
    denoiser: Option<Denoiser>,
    reverb: Option<Reverberator>,
    plugins: Vec<(AudioPlugin, HostedPlugin)>,
    plugin_format: (u32, u16),
    plugin_fed: i64,
    unheard: Option<String>,
    dip: Option<Arc<Dip>>,
    at: i64,
}

impl Lane {
    fn new(pieces: &[AudioPiece], declick: i64) -> Self {
        Self {
            pieces: pieces.to_vec(),
            piece: 0,
            pos: 0,
            started: false,
            source: None,
            submix: None,
            paced: None,
            ahead: Ahead::new(),
            declick,
            scratch: Vec::new(),
            trim: 1.0,
            bused: false,
            track_pan: 0.0,
            track_law: PanLaw::Stereo,
            isolator: None,
            filter: None,
            leveler: None,
            dynamics: None,
            denoiser: None,
            reverb: None,
            plugins: Vec::new(),
            plugin_format: (0, 0),
            plugin_fed: 0,
            unheard: None,
            dip: None,
            at: 0,
        }
    }

    fn sync_plugins(&mut self, specs: &[AudioPlugin], rate: u32, channels: u16, reset: bool) {
        if specs.is_empty() {
            self.plugins.clear();
            self.plugin_format = (0, 0);
            return;
        }
        let same_shape = self.plugin_format == (rate, channels)
            && self.plugins.len() == specs.len()
            && self
                .plugins
                .iter()
                .zip(specs)
                .all(|((_, host), next)| host.can_update(next));
        if same_shape {
            for ((old_spec, host), next) in self.plugins.iter_mut().zip(specs) {
                if old_spec != next {
                    if !host.update(next) {
                        *host = HostedPlugin::open(next, rate, channels, PLUGIN_MAX_BLOCK);
                    } else if reset {
                        host.reset();
                    }
                    *old_spec = next.clone();
                } else if reset {
                    host.reset();
                }
            }
            return;
        }
        self.plugins = specs
            .iter()
            .map(|spec| {
                (
                    spec.clone(),
                    HostedPlugin::open(spec, rate, channels, PLUGIN_MAX_BLOCK),
                )
            })
            .collect();
        self.plugin_format = (rate, channels);
    }

    fn start_piece(
        &mut self,
        path: &Path,
        stream: u32,
        heard: Heard,
        start: f64,
        rate: u32,
        mask: u64,
    ) -> Result<()> {
        let same = |s: &SourceAudio| s.path == path && s.ordinal == stream && s.heard == heard;
        let source = match self.source.take() {
            Some(mut s) if same(&s) && s.mask == mask => {
                s.reposition(start)?;
                s
            }
            _ => match self.ahead.take(self.piece).transpose()? {
                Some(s) if s.mask == mask => s,
                _ => SourceAudio::open(path, stream, heard.clone(), start, rate, mask)?,
            },
        };
        self.source = Some(source);
        self.open_next(path, stream, &heard, rate, mask);
        Ok(())
    }

    fn open_next(
        &mut self,
        current: &Path,
        current_stream: u32,
        current_heard: &Heard,
        rate: u32,
        mask: u64,
    ) {
        let next = self
            .pieces
            .iter()
            .enumerate()
            .skip(self.piece + 1)
            .find_map(|(i, p)| match p {
                AudioPiece::Source {
                    path,
                    stream,
                    heard,
                    origin,
                    source_sample,
                    samples,
                    ..
                } if *samples > 0 => {
                    let heard = heard.as_deref().cloned().unwrap_or_default();
                    Some((i, (**path).clone(), *stream, heard, *origin, *source_sample))
                }
                _ => None,
            });
        let Some((i, path, stream, heard, origin, source_sample)) = next else {
            return;
        };
        if path == current && stream == current_stream && heard == *current_heard {
            return;
        }
        let start = origin + source_sample as f64 / f64::from(rate);
        let key = (path.clone(), stream, heard.clone(), start.to_bits());
        self.ahead.start(i, key, move || {
            SourceAudio::open(&path, stream, heard, start, rate, mask)
        });
    }

    fn seek(&mut self, sample: i64) {
        let mut left = sample.max(0);
        self.at = left;
        self.ahead.forget();
        self.started = false;
        self.submix = None;
        for (i, piece) in self.pieces.iter().enumerate() {
            let n = piece.samples();
            if left < n {
                self.piece = i;
                self.pos = left;
                self.plugin_fed = left;
                return;
            }
            left -= n;
        }
        self.piece = self.pieces.len();
        self.pos = 0;
        self.plugin_fed = 0;
    }

    fn mix_into(&mut self, out: &mut [f32], rate: u32, mask: u64) -> Result<()> {
        let channels = mask.count_ones() as u16;
        let ch = usize::from(channels);
        let mut done = 0usize;
        let n = out.len() / ch;
        let base = self.at;
        self.at += n as i64;
        while done < n {
            let Some(piece) = self.pieces.get(self.piece).cloned() else {
                return Ok(());
            };
            let len = piece.samples();
            let take = ((len - self.pos) as usize).min(n - done);
            if let AudioPiece::Source {
                path,
                stream,
                heard,
                origin,
                source_sample,
                gain_db,
                silent,
                speed,
                fade: cross,
                edges,
                isolation,
                keyed,
                pan,
                pan_keyed,
                equalizer,
                leveler,
                compressor,
                noise_reduction,
                reverb,
                plugins,
                opens: first,
                elastic_wave,
                ..
            } = &piece
            {
                let before = self.piece.checked_sub(1).map(|i| &self.pieces[i]);
                let opens = take > 0 && (self.pos == 0 || !self.started);
                let joined = self.started
                    && before.is_some_and(|b| plays_on(b, &piece) || ramps_on(b, &piece));
                let rings_on =
                    joined && self.filter.as_ref().map(Filter::settings) == equalizer.as_deref();
                let keeps_level =
                    joined && self.dynamics.as_ref().map(|d| d.0) == compressor.as_deref().copied();
                let ramps = self.started
                    && self.paced.is_some()
                    && before.is_some_and(|b| ramps_on(b, &piece));
                let continues = ramps
                    || self.started
                        && (self.isolator.is_some()
                            || self.leveler.is_some()
                            || self.denoiser.is_some()
                            || self.reverb.is_some()
                            || !self.plugins.is_empty())
                        && *speed > 0.0
                        && before.is_some_and(|b| {
                            plays_on(b, &piece)
                                && isolation_of(b) == *isolation
                                && leveler_of(b) == leveler.as_deref().copied()
                                && noise_of(b) == noise_reduction.as_deref().copied()
                                && reverb_of(b) == reverb.as_deref().copied()
                                && plugins_of(b) == plugins.as_ref()
                        });
                if take > 0 && self.pos == 0 && continues {
                    if let Some(paced) = self.paced.as_mut().filter(|_| !ramps) {
                        paced.bound = *source_sample + (len as f64 * speed).round() as i64;
                    }
                    if *first {
                        self.reverb = reverb
                            .as_deref()
                            .and_then(|r| Reverberator::new(*r, rate, channels));
                        self.sync_plugins(plugins, rate, channels, true);
                    }
                } else if take > 0 && (self.pos == 0 || !self.started) {
                    self.paced = None;
                    let run = ramp_run(&self.pieces, self.piece);
                    let start = if *speed == 1.0 && run.len() == 1 {
                        origin + (*source_sample + self.pos) as f64 / f64::from(rate)
                    } else {
                        let preroll = (f64::from(rate) * PREROLL_SECS).round() as i64;
                        let from = (self.pos - preroll).max(0);
                        let at = *source_sample + (from as f64 * speed).round() as i64;
                        let drop = (self.pos - from) as usize;
                        let paced = if run.len() == 1 {
                            let bound = *source_sample + (len as f64 * speed).round() as i64;
                            let pace = (*speed, *elastic_wave);
                            Paced::new(pace, *origin, (at, bound), drop, rate, channels)
                        } else {
                            let mut map = Vec::new();
                            let mut out = -from;
                            let mut bound = at;
                            for (n, s, v) in run {
                                let skip = (-out).max(0);
                                map.push((
                                    (out + skip) as f64,
                                    ((s - at) as f64 + skip as f64 * v).abs(),
                                    v.abs(),
                                ));
                                out += n;
                                bound = s + (n as f64 * v).round() as i64;
                            }
                            let pace = (*speed, *elastic_wave);
                            Paced::mapped(pace, map, *origin, (at, bound), drop, rate, channels)
                        };
                        let start = paced.start(rate);
                        self.paced = Some(paced);
                        start
                    };
                    let heard = heard.as_deref().cloned().unwrap_or_default();
                    self.start_piece(path, *stream, heard, start, rate, mask)?;
                    self.isolator = match isolation {
                        Some(amount) if *amount > 0.0 => match crate::isolate::model() {
                            Ok(model) => {
                                let mono = self
                                    .source
                                    .as_ref()
                                    .and_then(SourceAudio::channels_in)
                                    .is_some_and(|n| n == 1);
                                let shared = mono && channels == 2;
                                Some(Isolator::new(model, *amount, rate, channels, shared)?)
                            }
                            Err(e) => {
                                self.unheard.get_or_insert_with(|| match e {
                                    Error::Missing(_) => format!(
                                        "Voice Isolation isn't heard: its {} model isn't on \
                                         this computer. Download it from a clip's menu or the Mixer.",
                                        crate::models::size(crate::isolate::DPDFNET.bytes)
                                    ),
                                    e => format!("Voice Isolation isn't heard: {e}"),
                                });
                                None
                            }
                        },
                        _ => None,
                    };
                    self.leveler = leveler
                        .as_deref()
                        .map(|l| Leveler::clip(*l, rate, channels));
                    self.denoiser = noise_reduction
                        .as_deref()
                        .map(|n| Denoiser::new(*n, rate, channels));
                    self.reverb = reverb
                        .as_deref()
                        .and_then(|r| Reverberator::new(*r, rate, channels));
                    self.plugin_fed = self.pos;
                    self.sync_plugins(plugins, rate, channels, true);
                    self.started = true;
                }
                if opens && !keeps_level {
                    self.dynamics = compressor
                        .as_deref()
                        .map(|c| (*c, Dynamics::clip(c, rate, channels)));
                }
                if opens && !rings_on {
                    self.filter = equalizer.as_deref().map(|e| Filter::new(e, rate, channels));
                }
                if opens {
                    self.sync_plugins(plugins, rate, channels, false);
                }
                let after = self.pieces.get(self.piece + 1);
                let next_continues = after.is_some_and(|n| {
                    matches!(n, AudioPiece::Source { opens: false, .. })
                        && plays_on(&piece, n)
                        && isolation_of(n) == *isolation
                        && leveler_of(n) == leveler.as_deref().copied()
                        && noise_of(n) == noise_reduction.as_deref().copied()
                        && reverb_of(n) == reverb.as_deref().copied()
                        && plugins_of(n) == plugins.as_ref()
                });
                let source = self.source.as_mut().expect("open");
                let (
                    isolator,
                    paced,
                    denoiser,
                    leveler_fx,
                    reverb_fx,
                    filter_fx,
                    dynamics_fx,
                    plugin_fed,
                ) = (
                    &mut self.isolator,
                    &mut self.paced,
                    &mut self.denoiser,
                    &mut self.leveler,
                    &mut self.reverb,
                    &mut self.filter,
                    &mut self.dynamics,
                    &mut self.plugin_fed,
                );
                let mut pre_plugins = |hop: usize, part: &mut Vec<f32>| -> Result<()> {
                    let live = if next_continues {
                        hop
                    } else {
                        hop.min((len - *plugin_fed).max(0) as usize)
                    };
                    part.clear();
                    if live > 0 {
                        let mut read = |m: usize, dst: &mut Vec<f32>| -> Result<()> {
                            match (isolator.as_mut(), paced.as_mut()) {
                                (Some(iso), Some(paced)) => {
                                    iso.read(m, dst, |m, dst| paced.read(source, m, dst))
                                }
                                (Some(iso), None) => iso.read(m, dst, |m, dst| source.read(m, dst)),
                                (None, Some(paced)) => paced.read(source, m, dst),
                                (None, None) => source.read(m, dst),
                            }
                        };
                        let mut clean = |m: usize, dst: &mut Vec<f32>| -> Result<()> {
                            match denoiser.as_mut() {
                                Some(d) => d.read(m, dst, &mut read),
                                None => read(m, dst),
                            }
                        };
                        match leveler_fx.as_mut() {
                            Some(leveler) => leveler.read(live, part, clean)?,
                            None => clean(live, part)?,
                        }
                        part.resize(live * ch, 0.0);
                        if let Some(reverb) = reverb_fx.as_mut() {
                            reverb.run(&mut part[..live * ch]);
                        }
                        if let Some(filter) = filter_fx.as_mut() {
                            filter.run(&mut part[..live * ch]);
                        }
                        if let Some((_, dynamics)) = dynamics_fx.as_mut() {
                            dynamics.run(&mut part[..live * ch]);
                        }
                        *plugin_fed += live as i64;
                    }
                    if live < hop {
                        part.resize(hop * ch, 0.0);
                    }
                    Ok(())
                };
                self.scratch.clear();
                if self.plugins.is_empty() {
                    pre_plugins(take, &mut self.scratch)?;
                } else {
                    run_clip_plugins(&mut self.plugins, take, &mut self.scratch, &mut pre_plugins)?;
                    for (_, plugin) in &mut self.plugins {
                        if let Some(msg) = plugin.take_warning() {
                            self.unheard.get_or_insert(msg);
                        }
                    }
                }
                let trim = if self.bused { 1.0 } else { self.trim };
                let gain = if *silent && self.trim == 1.0 {
                    0.0
                } else {
                    10f32.powf(*gain_db as f32 / 20.0) * trim
                };
                let (track_pan, law) = (self.track_pan, self.track_law);
                let (lefts, rights) = (channels_of(mask, LEFTS), channels_of(mask, RIGHTS));
                let flat_sides =
                    (ch >= 2 && pan_keyed.is_none()).then(|| law.clip_gains(*pan, track_pan));
                let mut block_sides = flat_sides;
                let fade = self.declick.min(len / 2).max(1);
                let before = self.piece.checked_sub(1).map(|i| &self.pieces[i]);
                let after = self.pieces.get(self.piece + 1);
                let fade_in = before.is_some_and(|b| !plays_on(b, &piece) && !ramps_on(b, &piece))
                    && !cross.as_ref().is_some_and(|f| f.starts_silent())
                    && !edges.iter().any(Fade::starts_silent);
                let fade_out = after.is_some_and(|n| !plays_on(&piece, n) && !ramps_on(&piece, n))
                    && !cross.as_ref().is_some_and(|f| f.ends_silent(len))
                    && !edges.iter().any(|f| f.ends_silent(len));
                for i in 0..take {
                    let p = self.pos + i as i64;
                    let mut g = gain;
                    if let Some(f) = cross {
                        g *= f.gain(p) as f32;
                    }
                    g *= vidcut_core::render::edges_gain(edges, p) as f32;
                    if let Some(k) = keyed {
                        g *= k.gain(k.at + p as f64);
                    }
                    if fade_in && p < fade {
                        g *= (p + 1) as f32 / fade as f32;
                    }
                    if fade_out && p >= len - fade {
                        g *= (len - p) as f32 / fade as f32;
                    }
                    if let Some(dip) = &self.dip {
                        g *= dip.gain(base + (done + i) as i64);
                    }
                    if ch >= 2
                        && let Some(k) = pan_keyed
                        && i.is_multiple_of(PAN_STEP)
                    {
                        block_sides = Some(law.clip_gains(k.pan_at(k.at + p as f64), track_pan));
                    }
                    for c in 0..ch {
                        let side = match block_sides {
                            Some((left, _)) if lefts >> c & 1 == 1 => left,
                            Some((_, right)) if rights >> c & 1 == 1 => right,
                            _ => 1.0,
                        };
                        out[(done + i) * ch + c] += self.scratch[i * ch + c] * g * side;
                    }
                }
            } else if let AudioPiece::Submix(s) = &piece {
                let opens = take > 0 && (self.pos == 0 || !self.started);
                if opens {
                    self.paced = None;
                    self.source = None;
                    let mut reader = SubmixReader::open(s, rate, mask, self.declick);
                    let origin = s.lead_samples + s.start_sample;
                    if s.speed == 1.0 {
                        reader.seek_to(origin + self.pos)?;
                    } else {
                        let preroll = (f64::from(rate) * PREROLL_SECS).round() as i64;
                        let from = (self.pos - preroll).max(0);
                        let at = origin + (from as f64 * s.speed).round() as i64;
                        let bound = origin + (len as f64 * s.speed).round() as i64;
                        let drop = (self.pos - from) as usize;
                        let paced = Paced::new(
                            (s.speed, s.elastic_wave),
                            0.0,
                            (at, bound),
                            drop,
                            rate,
                            channels,
                        );
                        let first = if s.speed < 0.0 {
                            (at - back_samples(rate)).max(bound)
                        } else {
                            at
                        };
                        reader.seek_to(first.max(0))?;
                        self.paced = Some(paced);
                    }
                    self.submix = Some(Box::new(reader));
                    self.isolator = match s.isolation {
                        Some(amount) if amount > 0.0 => match crate::isolate::model() {
                            Ok(model) => {
                                let shared = s.channels == 1 && channels == 2;
                                Some(Isolator::new(model, amount, rate, channels, shared)?)
                            }
                            Err(e) => {
                                self.unheard.get_or_insert_with(|| match e {
                                    Error::Missing(_) => format!(
                                        "Voice Isolation isn't heard: its {} model isn't on \
                                         this computer. Download it from a clip's menu or the Mixer.",
                                        crate::models::size(crate::isolate::DPDFNET.bytes)
                                    ),
                                    e => format!("Voice Isolation isn't heard: {e}"),
                                });
                                None
                            }
                        },
                        _ => None,
                    };
                    self.leveler = s
                        .leveler
                        .as_deref()
                        .map(|l| Leveler::clip(*l, rate, channels));
                    self.denoiser = s
                        .noise_reduction
                        .as_deref()
                        .map(|n| Denoiser::new(*n, rate, channels));
                    self.reverb = s
                        .reverb
                        .as_deref()
                        .and_then(|r| Reverberator::new(*r, rate, channels));
                    self.dynamics = s
                        .compressor
                        .as_deref()
                        .map(|c| (*c, Dynamics::clip(c, rate, channels)));
                    self.filter = s
                        .equalizer
                        .as_deref()
                        .map(|e| Filter::new(e, rate, channels));
                    self.plugin_fed = self.pos;
                    self.sync_plugins(&s.plugins, rate, channels, true);
                    self.started = true;
                }
                let sub = self.submix.as_mut().expect("open");
                let (
                    isolator,
                    paced,
                    denoiser,
                    leveler_fx,
                    reverb_fx,
                    filter_fx,
                    dynamics_fx,
                    plugin_fed,
                ) = (
                    &mut self.isolator,
                    &mut self.paced,
                    &mut self.denoiser,
                    &mut self.leveler,
                    &mut self.reverb,
                    &mut self.filter,
                    &mut self.dynamics,
                    &mut self.plugin_fed,
                );
                let mut pre_plugins = |hop: usize, part: &mut Vec<f32>| -> Result<()> {
                    let live = hop.min((len - *plugin_fed).max(0) as usize);
                    part.clear();
                    if live > 0 {
                        let mut read = |m: usize, dst: &mut Vec<f32>| -> Result<()> {
                            let mut pull = |m: usize, dst: &mut Vec<f32>| -> Result<()> {
                                match paced.as_mut() {
                                    Some(p) => {
                                        let (r, chs) = (sub.rate, sub.channels);
                                        p.read_from(
                                            &mut **sub,
                                            r,
                                            chs,
                                            m,
                                            dst,
                                            |s, len, buf| s.read(len, buf),
                                            |s, from| s.seek_to(from),
                                        )
                                    }
                                    None => sub.read(m, dst),
                                }
                            };
                            match isolator.as_mut() {
                                Some(iso) => iso.read(m, dst, pull),
                                None => pull(m, dst),
                            }
                        };
                        let mut clean = |m: usize, dst: &mut Vec<f32>| -> Result<()> {
                            match denoiser.as_mut() {
                                Some(d) => d.read(m, dst, &mut read),
                                None => read(m, dst),
                            }
                        };
                        match leveler_fx.as_mut() {
                            Some(leveler) => leveler.read(live, part, clean)?,
                            None => clean(live, part)?,
                        }
                        part.resize(live * ch, 0.0);
                        if let Some(reverb) = reverb_fx.as_mut() {
                            reverb.run(&mut part[..live * ch]);
                        }
                        if let Some(filter) = filter_fx.as_mut() {
                            filter.run(&mut part[..live * ch]);
                        }
                        if let Some((_, dynamics)) = dynamics_fx.as_mut() {
                            dynamics.run(&mut part[..live * ch]);
                        }
                        *plugin_fed += live as i64;
                    }
                    if live < hop {
                        part.resize(hop * ch, 0.0);
                    }
                    Ok(())
                };
                self.scratch.clear();
                if self.plugins.is_empty() {
                    pre_plugins(take, &mut self.scratch)?;
                } else {
                    run_clip_plugins(&mut self.plugins, take, &mut self.scratch, &mut pre_plugins)?;
                    for (_, plugin) in &mut self.plugins {
                        if let Some(msg) = plugin.take_warning() {
                            self.unheard.get_or_insert(msg);
                        }
                    }
                }
                if let Some(msg) = self.submix.as_mut().and_then(|r| r.mix.unheard()) {
                    self.unheard.get_or_insert_with(|| msg.to_string());
                }
                let trim = if self.bused { 1.0 } else { self.trim };
                let gain = if s.silent && self.trim == 1.0 {
                    0.0
                } else {
                    10f32.powf(s.gain_db as f32 / 20.0) * trim
                };
                let (track_pan, law) = (self.track_pan, self.track_law);
                let (lefts, rights) = (channels_of(mask, LEFTS), channels_of(mask, RIGHTS));
                let flat_sides =
                    (ch >= 2 && s.pan_keyed.is_none()).then(|| law.clip_gains(s.pan, track_pan));
                let mut block_sides = flat_sides;
                let fade = self.declick.min(len / 2).max(1);
                let before = self.piece.checked_sub(1).map(|i| &self.pieces[i]);
                let after = self.pieces.get(self.piece + 1);
                let continued_in = !s.opens && matches!(before, Some(AudioPiece::Submix(_)));
                let continued_out = matches!(after, Some(AudioPiece::Submix(n)) if !n.opens);
                let fade_in = before.is_some()
                    && !continued_in
                    && !s.fade.as_ref().is_some_and(|f| f.starts_silent())
                    && !s.edges.iter().any(Fade::starts_silent);
                let fade_out = after.is_some()
                    && !continued_out
                    && !s.fade.as_ref().is_some_and(|f| f.ends_silent(len))
                    && !s.edges.iter().any(|f| f.ends_silent(len));
                for i in 0..take {
                    let p = self.pos + i as i64;
                    let mut g = gain;
                    if let Some(f) = &s.fade {
                        g *= f.gain(p) as f32;
                    }
                    g *= vidcut_core::render::edges_gain(&s.edges, p) as f32;
                    if let Some(k) = &s.keyed {
                        g *= k.gain(k.at + p as f64);
                    }
                    if fade_in && p < fade {
                        g *= (p + 1) as f32 / fade as f32;
                    }
                    if fade_out && p >= len - fade {
                        g *= (len - p) as f32 / fade as f32;
                    }
                    if let Some(dip) = &self.dip {
                        g *= dip.gain(base + (done + i) as i64);
                    }
                    if ch >= 2
                        && let Some(k) = &s.pan_keyed
                        && i.is_multiple_of(PAN_STEP)
                    {
                        block_sides = Some(law.clip_gains(k.pan_at(k.at + p as f64), track_pan));
                    }
                    for c in 0..ch {
                        let side = match block_sides {
                            Some((left, _)) if lefts >> c & 1 == 1 => left,
                            Some((_, right)) if rights >> c & 1 == 1 => right,
                            _ => 1.0,
                        };
                        out[(done + i) * ch + c] += self.scratch[i * ch + c] * g * side;
                    }
                }
            }
            done += take;
            self.pos += take as i64;
            if self.pos >= len {
                self.piece += 1;
                self.pos = 0;
                self.plugin_fed = (self.plugin_fed - len).max(0);
            }
        }
        Ok(())
    }

    fn pan_at(&self, sample: i64) -> Option<f64> {
        let mut left = sample;
        if left < 0 {
            return None;
        }
        for piece in &self.pieces {
            let n = piece.samples();
            if left < n {
                return match piece {
                    AudioPiece::Source { pan, pan_keyed, .. } => Some(match pan_keyed {
                        Some(k) => k.pan_at(k.at + left as f64),
                        None => *pan,
                    }),
                    AudioPiece::Submix(s) => Some(match &s.pan_keyed {
                        Some(k) => k.pan_at(k.at + left as f64),
                        None => s.pan,
                    }),
                    _ => None,
                };
            }
            left -= n;
        }
        None
    }
}

fn leveler_of(piece: &AudioPiece) -> Option<vidcut_core::model::DialogueLeveler> {
    match piece {
        AudioPiece::Source { leveler, .. } => leveler.as_deref().copied(),
        AudioPiece::Submix(s) => s.leveler.as_deref().copied(),
        AudioPiece::Silence { .. } => None,
    }
}

fn noise_of(piece: &AudioPiece) -> Option<vidcut_core::model::NoiseReduction> {
    match piece {
        AudioPiece::Source {
            noise_reduction, ..
        } => noise_reduction.as_deref().copied(),
        AudioPiece::Submix(s) => s.noise_reduction.as_deref().copied(),
        AudioPiece::Silence { .. } => None,
    }
}

fn reverb_of(piece: &AudioPiece) -> Option<vidcut_core::model::Reverb> {
    match piece {
        AudioPiece::Source { reverb, .. } => reverb.as_deref().copied(),
        AudioPiece::Submix(s) => s.reverb.as_deref().copied(),
        AudioPiece::Silence { .. } => None,
    }
}

fn plugins_of(piece: &AudioPiece) -> &[AudioPlugin] {
    match piece {
        AudioPiece::Source { plugins, .. } => plugins,
        AudioPiece::Submix(s) => &s.plugins,
        AudioPiece::Silence { .. } => &[],
    }
}

fn run_clip_plugins(
    plugins: &mut [(AudioPlugin, HostedPlugin)],
    n: usize,
    out: &mut Vec<f32>,
    pull: &mut impl FnMut(usize, &mut Vec<f32>) -> Result<()>,
) -> Result<()> {
    let Some(((_, last), rest)) = plugins.split_last_mut() else {
        return pull(n, out);
    };
    last.read(n, out, |hop, part| run_clip_plugins(rest, hop, part, pull))
}

fn isolation_of(piece: &AudioPiece) -> Option<f64> {
    match piece {
        AudioPiece::Source { isolation, .. } => *isolation,
        AudioPiece::Submix(s) => s.isolation,
        AudioPiece::Silence { .. } => None,
    }
}

fn ramps_on(piece: &AudioPiece, next: &AudioPiece) -> bool {
    match (piece, next) {
        (
            AudioPiece::Source {
                path,
                stream,
                speed,
                ..
            },
            AudioPiece::Source {
                path: p2,
                stream: s2,
                speed: sp2,
                joined: true,
                ..
            },
        ) => path == p2 && stream == s2 && speed * sp2 > 0.0,
        _ => false,
    }
}

fn ramp_run(pieces: &[AudioPiece], i: usize) -> Vec<(i64, i64, f64)> {
    let mut run = Vec::new();
    for (j, piece) in pieces.iter().enumerate().skip(i) {
        if j > i && !ramps_on(&pieces[j - 1], piece) {
            break;
        }
        if let AudioPiece::Source {
            samples,
            source_sample,
            speed,
            ..
        } = piece
        {
            run.push((*samples, *source_sample, *speed));
        }
    }
    run
}

fn plays_on(piece: &AudioPiece, next: &AudioPiece) -> bool {
    match (piece, next) {
        (
            AudioPiece::Source {
                path,
                stream,
                source_sample,
                samples,
                speed,
                fade,
                edges,
                ..
            },
            AudioPiece::Source {
                path: p2,
                stream: s2,
                source_sample: n2,
                speed: sp2,
                fade: f2,
                edges: e2,
                ..
            },
        ) => {
            let read = (*samples as f64 * speed).round() as i64;
            (fade.is_some() || f2.is_some() || !edges.is_empty() || !e2.is_empty())
                && path == p2
                && stream == s2
                && speed == sp2
                && (source_sample + read - n2).abs() <= 1
        }
        _ => false,
    }
}

enum Placing {
    Matrix(Option<Vec<f32>>),
    Panned(u64),
}

struct Fed {
    to: usize,
    placing: Placing,
    sides: bool,
    channels: usize,
}

impl Fed {
    fn new(to: usize, from: u64, into: u64) -> Self {
        let placing = match from == ffi::AV_CH_FRONT_CENTER && into & FRONT == FRONT {
            true => Placing::Panned(into),
            false => Placing::Matrix(placed(from, into, 1.0)),
        };
        Self {
            to,
            placing,
            sides: from.count_ones() >= 2 && into.count_ones() >= 2,
            channels: into.count_ones() as usize,
        }
    }

    fn adaptive(to: usize, from: u64, into: TrackFormat) -> Self {
        let (ins, mask) = (from.count_ones() as usize, mask_of(into));
        let outs = mask.count_ones() as usize;
        let mut m = vec![0.0f32; outs * ins];
        for (k, s) in speakers(into).into_iter().take(ins).enumerate() {
            let o = (mask & (s - 1)).count_ones() as usize;
            m[o * ins + k] = 1.0;
        }
        Self {
            to,
            placing: Placing::Matrix(Some(m)),
            sides: ins >= 2 && outs >= 2,
            channels: outs,
        }
    }
}

struct Sent {
    fed: Fed,
    gain: f32,
    pan: Option<f64>,
    pre: bool,
}

impl Sent {
    fn aim<'a>(&'a self, strip: &'a [f64], clips: &'a [f64]) -> (&'a [f64], &'a [f64]) {
        match &self.pan {
            Some(own) => (std::slice::from_ref(own), &[]),
            None => (strip, clips),
        }
    }
}

enum Fx {
    Denoise(Box<Denoiser>),
    Reverb(Box<Reverberator>, Vec<f32>),
    Plugin(Box<HostedPlugin>),
}

struct Inserted {
    settings: Insert,
    rate: u32,
    channels: u16,
    adc: bool,
    run: Option<Fx>,
}

impl Inserted {
    fn new(settings: Insert, rate: u32, channels: u16, adc: bool) -> Self {
        let run = match &settings {
            Insert::NoiseReduction(n) => {
                let mut d = Denoiser::new(*n, rate, channels);
                d.set_adc(adc);
                Some(Fx::Denoise(Box::new(d)))
            }
            Insert::Reverb(r) => {
                Reverberator::new(*r, rate, channels).map(|r| Fx::Reverb(Box::new(r), Vec::new()))
            }
            Insert::Plugin(p) => {
                let mut h = HostedPlugin::open(p, rate, channels, PLUGIN_MAX_BLOCK);
                h.set_adc(adc);
                Some(Fx::Plugin(Box::new(h)))
            }
        };
        Self {
            settings,
            rate,
            channels,
            adc,
            run,
        }
    }

    fn restart(&mut self) {
        if let Some(Fx::Plugin(p)) = self.run.as_mut() {
            p.reset();
            return;
        }
        *self = Self::new(self.settings.clone(), self.rate, self.channels, self.adc);
    }

    fn can_update(&self, next: &Insert) -> bool {
        if self.settings == *next {
            return true;
        }
        match (&self.run, next) {
            (Some(Fx::Plugin(p)), Insert::Plugin(next_p)) => p.can_update(next_p),
            _ => false,
        }
    }

    fn update(&mut self, next: &Insert) {
        if self.settings == *next {
            return;
        }
        if let (Some(Fx::Plugin(p)), Insert::Plugin(next_p)) = (self.run.as_mut(), next)
            && p.update(next_p)
        {
            self.settings = next.clone();
            return;
        }
        *self = Self::new(next.clone(), self.rate, self.channels, self.adc);
    }

    fn reads_ahead(&self) -> bool {
        if !self.adc {
            return false;
        }
        match &self.run {
            Some(Fx::Denoise(_)) => true,
            Some(Fx::Plugin(p)) => p.latency_samples() > 0,
            _ => false,
        }
    }

    fn process_slice(&mut self, samples: &mut [f32]) {
        match self.run.as_mut() {
            Some(Fx::Denoise(d)) => d.process_slice(samples),
            Some(Fx::Reverb(r, _)) => r.run(samples),
            Some(Fx::Plugin(p)) => p.process(samples),
            None => {}
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StripMeter {
    pub id: String,
    pub input: f32,
    pub output: f32,
    pub gr_db: [f32; 3],
    pub sidechain: f32,
    pub post_fader: f32,
    pub post_fader_left: f32,
}

impl StripMeter {
    pub fn merge(&mut self, other: &Self) {
        self.input = self.input.max(other.input);
        self.output = self.output.max(other.output);
        for (a, b) in self.gr_db.iter_mut().zip(other.gr_db) {
            *a = a.min(b);
        }
        self.sidechain = self.sidechain.max(other.sidechain);
        self.post_fader = self.post_fader.max(other.post_fader);
        self.post_fader_left = self.post_fader_left.max(other.post_fader_left);
    }
}

pub struct Metered {
    pub samples: Vec<f32>,
    pub lanes: Vec<f32>,
    pub strips: Vec<StripMeter>,
}

fn trim_of(strip: &Strip) -> f32 {
    let g = decibels(strip.trim_db);
    if strip.polarity { -g } else { g }
}

fn split_at_fx(order: EffectsOrder) -> (&'static [StripStage], &'static [StripStage]) {
    match order {
        EffectsOrder::FxDyEq => (&[], &[StripStage::Dy, StripStage::Eq]),
        EffectsOrder::FxEqDy => (&[], &[StripStage::Eq, StripStage::Dy]),
        EffectsOrder::DyEqFx => (&[StripStage::Dy, StripStage::Eq], &[]),
        EffectsOrder::DyFxEq => (&[StripStage::Dy], &[StripStage::Eq]),
        EffectsOrder::EqDyFx => (&[StripStage::Eq, StripStage::Dy], &[]),
        EffectsOrder::EqFxDy => (&[StripStage::Eq], &[StripStage::Dy]),
    }
}

fn peak_all(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |a, s| a.max(s.abs()))
}

fn peak_channel(samples: &[f32], channels: usize, channel: usize) -> f32 {
    let ch = channels.max(1);
    if channel >= ch {
        return 0.0;
    }
    samples
        .iter()
        .skip(channel)
        .step_by(ch)
        .fold(0.0f32, |a, s| a.max(s.abs()))
}

fn merge_dynamics_meter(dst: &mut DynamicsMeter, src: DynamicsMeter) {
    for (a, b) in dst.gr_db.iter_mut().zip(src.gr_db) {
        *a = a.min(b);
    }
    dst.key_peak = dst.key_peak.max(src.key_peak);
}

struct Mixed {
    track: Option<String>,
    lanes: Vec<usize>,
    into: Option<usize>,
    outputs: Vec<Fed>,
    sends: Vec<Sent>,
    up: Option<Fed>,
    routed: bool,
    muted: bool,
    silent: bool,
    at: i64,
    top: usize,
    leveler: Option<Leveler>,
    effects_order: EffectsOrder,
    trim: f32,
    inserts: Vec<Inserted>,
    dynamics: Option<(TrackDynamics, Dynamics)>,
    key: Option<(SidechainMix, AudioMix)>,
    filter: Option<Filter<TrackEqualizer>>,
    pan: f64,
    law: PanLaw,
    mask: u64,
    channels: usize,
    gain_db: f64,
    gain: f32,
    fader: Option<Curve>,
    pan_curve: Option<Curve>,
    mute: Option<Curve>,
    vca_faders: Vec<Curve>,
    vca_mutes: Vec<Curve>,
    adc: bool,
    last_in_peak: f32,
    last_out_peak: f32,
    last_meter: DynamicsMeter,
    last_pre_fader: f32,
}

impl Mixed {
    fn of(bus: &Strip, rate: u32, mask: u64, declick: i64) -> Self {
        let channels = mask.count_ones() as u16;
        Self {
            track: bus.track.clone(),
            lanes: bus.lanes.clone(),
            into: bus.into,
            outputs: Vec::new(),
            sends: Vec::new(),
            up: None,
            routed: false,
            muted: false,
            silent: false,
            at: 0,
            top: 0,
            leveler: bus.leveler.map(|l| Leveler::track(l, rate, channels)),
            effects_order: bus.effects_order,
            trim: trim_of(bus),
            inserts: (bus.inserts.iter())
                .map(|i| Inserted::new(i.clone(), rate, channels, bus.adc))
                .collect(),
            dynamics: bus.dynamics.clone().map(|d| {
                let run = Dynamics::track(&d, rate, channels);
                (d, run)
            }),
            key: bus
                .key
                .as_ref()
                .map(|k| (k.clone(), AudioMix::keyed(k, rate, channels, declick))),
            filter: bus
                .equalizer
                .as_ref()
                .map(|e| Filter::new(e, rate, channels)),
            pan: bus.pan,
            law: bus.law,
            mask,
            channels: usize::from(channels),
            gain_db: bus.gain_db,
            gain: decibels(bus.gain_db),
            fader: bus.fader.clone(),
            pan_curve: bus.pan_curve.clone(),
            mute: bus.mute.clone(),
            vca_faders: bus.vca_faders.clone(),
            vca_mutes: bus.vca_mutes.clone(),
            adc: bus.adc,
            last_in_peak: 0.0,
            last_out_peak: 0.0,
            last_meter: DynamicsMeter::default(),
            last_pre_fader: 0.0,
        }
    }

    fn fill_pans(&self, from: i64, n: usize, out: &mut Vec<f64>) {
        out.clear();
        match &self.pan_curve {
            Some(c) => {
                out.extend((0..n.div_ceil(PAN_STEP)).map(|k| c.at(from + (k * PAN_STEP) as i64)))
            }
            None => out.push(self.pan),
        }
    }

    fn automate(&self, sum: &mut [f32], from: i64) {
        let has_fader = self.fader.is_some() || !self.vca_faders.is_empty();
        let has_mute = self.mute.is_some() || !self.vca_mutes.is_empty();
        if !has_fader && !has_mute {
            return;
        }
        let ch = self.channels.max(1);
        let n = sum.len() / ch;
        let mut faders = self.fader.as_ref().map(|f| f.values(from, n));
        let mut vca_faders: Vec<_> = (self.vca_faders.iter())
            .map(|c| c.values(from, n))
            .collect();
        let mut mutes = self.mute.as_ref().map(|m| m.values(from, n));
        let mut vca_mutes: Vec<_> = (self.vca_mutes.iter()).map(|c| c.values(from, n)).collect();
        let mut last = (f64::NAN, 1.0f32);
        for frame in sum.chunks_exact_mut(ch) {
            let mut g = 1.0f32;
            if has_fader {
                let mut db = self.gain_db;
                if let Some(v) = faders.as_mut().and_then(Iterator::next) {
                    db += v;
                }
                for vf in &mut vca_faders {
                    if let Some(v) = vf.next() {
                        db += v;
                    }
                }
                if db != last.0 {
                    let silent = vidcut_core::validate::fader_silent(db);
                    last = (db, if silent { 0.0 } else { decibels(db) });
                }
                g = last.1;
            }
            let mut muted = mutes.as_mut().and_then(Iterator::next) == Some(1.0);
            for vm in &mut vca_mutes {
                if vm.next() == Some(1.0) {
                    muted = true;
                }
            }
            if muted {
                g = 0.0;
            }
            if g != 1.0 {
                frame.iter_mut().for_each(|s| *s *= g);
            }
        }
    }

    fn same(&self, bus: &Strip, mask: u64) -> bool {
        self.mask == mask
            && self.lanes == bus.lanes
            && self.into == bus.into
            && self.effects_order == bus.effects_order
            && self.leveler.as_ref().map(Leveler::settings) == bus.leveler
            && self.inserts.len() == bus.inserts.len()
            && self
                .inserts
                .iter()
                .zip(&bus.inserts)
                .all(|(old, new)| old.can_update(new))
            && self.dynamics.as_ref().map(|d| &d.0) == bus.dynamics.as_ref()
            && self.key.as_ref().map(|k| &k.0) == bus.key.as_ref()
            && self.filter.as_ref().map(Filter::settings) == bus.equalizer.as_ref()
            && self.adc == bus.adc
    }

    fn seek_key(&mut self, sample: i64) {
        if let Some((_, key)) = self.key.as_mut() {
            key.seek(sample);
        }
    }

    fn restart_look_ahead(&mut self) {
        if let Some(leveler) = self.leveler.as_mut() {
            leveler.restart();
        }
        for i in self.inserts.iter_mut().filter(|i| i.reads_ahead()) {
            i.restart();
        }
    }

    fn clear(&mut self, rate: u32) {
        self.restart_look_ahead();
        for i in &mut self.inserts {
            i.restart();
        }
        if let Some((settings, dynamics)) = self.dynamics.as_mut() {
            *dynamics = Dynamics::track(settings, rate, self.channels as u16);
        }
        if let Some(filter) = self.filter.as_mut() {
            filter.clear();
        }
        self.reset_meter();
    }

    fn reset_meter(&mut self) {
        self.last_in_peak = 0.0;
        self.last_out_peak = 0.0;
        self.last_meter = DynamicsMeter::default();
        self.last_pre_fader = 0.0;
    }

    fn run_stages(&mut self, sum: &mut [f32], stages: &[StripStage]) -> Result<()> {
        for &stage in stages {
            match stage {
                StripStage::Fx => {}
                StripStage::Dy => {
                    let key = match self.key.as_mut() {
                        Some((_, key)) => Some(key.read_slice(sum.len() / self.channels.max(1))?),
                        None => None,
                    };
                    if let Some((_, dynamics)) = self.dynamics.as_mut() {
                        self.last_in_peak = self.last_in_peak.max(peak_all(sum));
                        dynamics.run_keyed(sum, key);
                        self.last_out_peak = self.last_out_peak.max(peak_all(sum));
                        merge_dynamics_meter(&mut self.last_meter, dynamics.take_meter());
                    } else {
                        let peak = peak_all(sum);
                        self.last_in_peak = self.last_in_peak.max(peak);
                        self.last_out_peak = self.last_out_peak.max(peak);
                    }
                }
                StripStage::Eq => {
                    if let Some(filter) = self.filter.as_mut() {
                        filter.run(sum);
                    }
                }
            }
        }
        Ok(())
    }

    fn finish_pan(&mut self, sum: &mut [f32]) {
        self.last_pre_fader = peak_all(sum);
        let (left, right) = self.law.track_gains(self.pan);
        if !self.routed && self.channels >= 2 && (left, right) != (1.0, 1.0) {
            pan_sides(sum, self.mask, (left, right));
        }
    }
}

fn scale(sum: &mut [f32], gain: f32) {
    if gain != 1.0 {
        for s in sum.iter_mut() {
            *s *= gain;
        }
    }
}

fn feed_into(
    sum: &[f32],
    strip: &Mixed,
    fed: &Fed,
    pan: (&[f64], &[f64]),
    gain: f32,
    into: &mut [f32],
) {
    let (track, pans) = pan;
    let track_at = |k: usize| track.get(k).or(track.last()).copied().unwrap_or(0.0);
    let ch = strip.channels;
    match &fed.placing {
        Placing::Panned(mask) => {
            let mut gains = [0.0f32; 64];
            let blocks = sum
                .chunks(PAN_STEP)
                .zip(into.chunks_mut(PAN_STEP * fed.channels));
            for (k, (block, out)) in blocks.enumerate() {
                let at = track_at(k) + pans.get(k).copied().unwrap_or(0.0);
                let count = mono_gains_into(*mask, strip.law, at, &mut gains);
                let gains = &gains[..count];
                for (s, frame) in block.iter().zip(out.chunks_exact_mut(fed.channels)) {
                    let s = s * gain;
                    for (o, g) in frame.iter_mut().zip(gains) {
                        *o += s * g;
                    }
                }
            }
        }
        Placing::Matrix(m) => {
            let (lefts, rights) = match fed.sides {
                true => (
                    channels_of(strip.mask, LEFTS),
                    channels_of(strip.mask, RIGHTS),
                ),
                false => (0, 0),
            };
            let blocks = sum
                .chunks(PAN_STEP * ch)
                .zip(into.chunks_mut(PAN_STEP * fed.channels));
            for (k, (block, out)) in blocks.enumerate() {
                let pan = track_at(k);
                let (left, right) = match ch >= 2 && !pans.is_empty() {
                    true => strip.law.clip_gains(pan, pans[k.min(pans.len() - 1)]),
                    false => strip.law.track_gains(pan),
                };
                let frames = block
                    .chunks_exact(ch)
                    .zip(out.chunks_exact_mut(fed.channels));
                for (frame, mixed) in frames {
                    let at = |c: usize| match (lefts >> c & 1, rights >> c & 1) {
                        (1, _) => frame[c] * gain * left,
                        (_, 1) => frame[c] * gain * right,
                        _ => frame[c] * gain,
                    };
                    match m.as_deref() {
                        None => (mixed.iter_mut().enumerate()).for_each(|(c, o)| *o += at(c)),
                        Some(m) => {
                            for (o, row) in mixed.iter_mut().zip(m.chunks_exact(ch)) {
                                *o += row.iter().enumerate().map(|(c, w)| w * at(c)).sum::<f32>();
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct StripScratch {
    sum: Vec<f32>,
    pans: Vec<f64>,
}

#[derive(Default)]
struct MixScratch {
    unrouted: Vec<f32>,
    lane_out: Vec<f32>,
    trims: Vec<f32>,
    tops: Vec<f32>,
    sums: Vec<Vec<f32>>,
    strips: Vec<StripScratch>,
    track_pans: Vec<f64>,
    tracks: Vec<Vec<f32>>,
}

struct Feed<'a> {
    lanes: &'a mut [Lane],
    strips: &'a mut [Mixed],
    strip_of: &'a [Option<usize>],
    trims: &'a [f32],
    scratch: &'a mut [StripScratch],
    rate: u32,
}

impl Feed<'_> {
    fn gather(&mut self, b: usize, n: usize, sum: &mut Vec<f32>) -> Result<()> {
        let mask = self.strips[b].mask;
        sum.clear();
        sum.resize(n * self.strips[b].channels, 0.0);
        for (lane, bus) in self.lanes.iter_mut().zip(self.strip_of) {
            if *bus == Some(b) {
                lane.mix_into(sum, self.rate, mask)?;
            }
        }
        for c in b + 1..self.strips.len() {
            if self.strips[c].into == Some(b) {
                let gain = self.pull(c, n)?;
                scale(&mut self.scratch[c].sum, gain);
                let inner = &self.scratch[c].sum;
                let pans = &self.scratch[c].pans;
                let strip = &self.strips[c];
                match &strip.up {
                    Some(fed) => {
                        let own = std::slice::from_ref(&strip.pan);
                        feed_into(inner, strip, fed, (own, pans), 1.0, sum);
                    }
                    None => {
                        for (o, s) in sum.iter_mut().zip(inner) {
                            *o += *s;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn fill_pans(&self, b: usize, n: usize, out: &mut Vec<f64>) {
        out.clear();
        let strip = &self.strips[b];
        if !strip.routed {
            return;
        }
        out.extend((0..n.div_ceil(PAN_STEP)).map(|k| {
            let at = strip.at + (k * PAN_STEP) as i64;
            (strip.lanes.iter())
                .find_map(|&l| self.lanes.get(l)?.pan_at(at))
                .unwrap_or(0.0)
        }));
    }

    fn levelled(&mut self, b: usize, n: usize, sum: &mut Vec<f32>) -> Result<()> {
        match self.strips[b].leveler.take() {
            Some(mut leveler) => {
                let read = leveler.read(n, sum, |hop, part| self.gather(b, hop, part));
                self.strips[b].leveler = Some(leveler);
                read
            }
            None => self.gather(b, n, sum),
        }
    }

    fn pre_fx(&mut self, b: usize, n: usize, out: &mut Vec<f32>) -> Result<()> {
        let start = out.len();
        self.levelled(b, n, out)?;
        let slice = &mut out[start..];
        let trim = self.strips[b].trim;
        scale(slice, trim);
        let (before, _) = split_at_fx(self.strips[b].effects_order);
        self.strips[b].run_stages(slice, before)
    }

    fn inserted(
        &mut self,
        b: usize,
        fx: &mut [Inserted],
        n: usize,
        out: &mut Vec<f32>,
    ) -> Result<()> {
        let Some((last, rest)) = fx.split_last_mut() else {
            return self.pre_fx(b, n, out);
        };
        match last.run.as_mut() {
            Some(Fx::Denoise(d)) => d.read(n, out, |hop, part| self.inserted(b, rest, hop, part)),
            Some(Fx::Reverb(r, part)) => {
                part.clear();
                self.inserted(b, rest, n, part)?;
                r.run(part);
                out.extend_from_slice(part);
                Ok(())
            }
            Some(Fx::Plugin(p)) => p.read(n, out, |hop, part| self.inserted(b, rest, hop, part)),
            None => self.inserted(b, rest, n, out),
        }
    }

    fn pull(&mut self, b: usize, n: usize) -> Result<f32> {
        let mut pans = std::mem::take(&mut self.scratch[b].pans);
        self.fill_pans(b, n, &mut pans);
        self.strips[b].at += n as i64;
        self.strips[b].reset_meter();
        let mut sum = std::mem::take(&mut self.scratch[b].sum);
        sum.clear();
        let mut inserts = std::mem::take(&mut self.strips[b].inserts);
        let read = self.inserted(b, &mut inserts, n, &mut sum);
        self.strips[b].inserts = inserts;
        let (_, after) = split_at_fx(self.strips[b].effects_order);
        let processed = read.and_then(|()| {
            self.strips[b].run_stages(&mut sum, after)?;
            self.strips[b].finish_pan(&mut sum);
            Ok(())
        });
        self.scratch[b].sum = sum;
        self.scratch[b].pans = pans;
        processed?;
        let trim = if self.strips[b].top == b {
            self.trims[b]
        } else {
            1.0
        };
        Ok(self.strips[b].gain * trim)
    }
}

fn decibels(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

struct BusSent {
    to: usize,
    matrix: Option<Vec<f32>>,
    gain: f32,
    pre: bool,
}

struct Routed {
    id: String,
    format: TrackFormat,
    mask: u64,
    channels: usize,
    silent: bool,
    gain_db: f64,
    gain: f32,
    preview_db: Option<f64>,
    outputs: Vec<(usize, Option<Vec<f32>>)>,
    sends: Vec<BusSent>,
    vca_faders: Vec<Curve>,
    vca_mutes: Vec<Curve>,
    at: i64,
    effects_order: EffectsOrder,
    inserts: Vec<Inserted>,
    dynamics: Option<(TrackDynamics, Dynamics)>,
    key: Option<(SidechainMix, AudioMix)>,
    key_bus: Option<usize>,
    last_in_peak: f32,
    last_out_peak: f32,
    last_meter: DynamicsMeter,
    last_post_fader: f32,
    last_post_fader_left: f32,
}

impl Routed {
    fn of(b: &BusMix, rate: u32, mask: u64, declick: i64, index: usize, count: usize) -> Self {
        let channels = mask.count_ones() as u16;
        Self {
            id: b.id.clone(),
            format: b.format,
            mask,
            channels: usize::from(channels),
            silent: b.silent,
            gain_db: b.gain_db,
            gain: if b.silent { 0.0 } else { decibels(b.gain_db) },
            preview_db: None,
            outputs: Vec::new(),
            sends: Vec::new(),
            vca_faders: b.vca_faders.clone(),
            vca_mutes: b.vca_mutes.clone(),
            at: 0,
            effects_order: b.effects_order,
            inserts: (b.inserts.iter())
                .map(|i| Inserted::new(i.clone(), rate, channels, true))
                .collect(),
            dynamics: b.dynamics.clone().map(|d| {
                let run = Dynamics::bus(&d, rate, channels);
                (d, run)
            }),
            key: b
                .key
                .as_ref()
                .map(|k| (k.clone(), AudioMix::keyed(k, rate, channels, declick))),
            key_bus: b.key_bus.filter(|&src| src < count && src != index),
            last_in_peak: 0.0,
            last_out_peak: 0.0,
            last_meter: DynamicsMeter::default(),
            last_post_fader: 0.0,
            last_post_fader_left: 0.0,
        }
    }

    fn apply_level(&self, sum: &mut [f32], from: i64) {
        if self.silent {
            sum.fill(0.0);
            return;
        }
        let has_fader = self.preview_db.is_none() && !self.vca_faders.is_empty();
        if !has_fader && self.vca_mutes.is_empty() {
            scale(sum, self.gain);
            return;
        }
        let ch = self.channels.max(1);
        let n = sum.len() / ch;
        let mut vca_faders: Vec<_> = match has_fader {
            true => (self.vca_faders.iter())
                .map(|c| c.values(from, n))
                .collect(),
            false => Vec::new(),
        };
        let mut vca_mutes: Vec<_> = (self.vca_mutes.iter()).map(|c| c.values(from, n)).collect();
        let mut last = (f64::NAN, self.gain);
        for frame in sum.chunks_exact_mut(ch) {
            let mut g = self.gain;
            if has_fader {
                let mut db = self.gain_db;
                for vf in &mut vca_faders {
                    if let Some(v) = vf.next() {
                        db += v;
                    }
                }
                if db != last.0 {
                    let silent = vidcut_core::validate::fader_silent(db);
                    last = (db, if silent { 0.0 } else { decibels(db) });
                }
                g = last.1;
            }
            let mut muted = false;
            for vm in &mut vca_mutes {
                if vm.next() == Some(1.0) {
                    muted = true;
                }
            }
            if muted {
                g = 0.0;
            }
            if g != 1.0 {
                frame.iter_mut().for_each(|s| *s *= g);
            }
        }
    }

    fn same(&self, b: &BusMix, mask: u64) -> bool {
        self.id == b.id
            && self.format == b.format
            && self.mask == mask
            && self.effects_order == b.effects_order
            && self.inserts.len() == b.inserts.len()
            && self
                .inserts
                .iter()
                .zip(&b.inserts)
                .all(|(old, new)| old.can_update(new))
            && self.dynamics.as_ref().map(|d| &d.0) == b.dynamics.as_ref()
            && self.key.as_ref().map(|k| &k.0) == b.key.as_ref()
    }

    fn seek_key(&mut self, sample: i64) {
        if let Some((_, key)) = self.key.as_mut() {
            key.seek(sample);
        }
    }

    fn clear(&mut self, rate: u32) {
        for i in &mut self.inserts {
            i.restart();
        }
        if let Some((settings, dynamics)) = self.dynamics.as_mut() {
            *dynamics = Dynamics::bus(settings, rate, self.channels as u16);
        }
        self.last_in_peak = 0.0;
        self.last_out_peak = 0.0;
        self.last_meter = DynamicsMeter::default();
        self.last_post_fader = 0.0;
        self.last_post_fader_left = 0.0;
    }
}

struct Extra {
    bus: usize,
    channels: u16,
    to: Option<Vec<f32>>,
    gain: f32,
}

pub struct AudioMix {
    lanes: Vec<Lane>,
    strips: Vec<Mixed>,
    strip_of: Vec<Option<usize>>,
    buses: Vec<Routed>,
    order: Vec<usize>,
    out: usize,
    from_mix: Option<Vec<f32>>,
    to_mix: Option<Vec<f32>>,
    extras: Vec<Extra>,
    rate: u32,
    channels: u16,
    gain: f32,
    declick: i64,
    scratch: MixScratch,
}

impl AudioMix {
    pub fn new(lanes: &[Vec<AudioPiece>], rate: u32, channels: u16, declick_ms: u32) -> Self {
        let declick = i64::from(rate) * i64::from(declick_ms) / 1000;
        Self::of(lanes, rate, channels, declick)
    }

    fn keyed(key: &SidechainMix, rate: u32, channels: u16, declick: i64) -> Self {
        let mut mix = Self::of(&key.audio, rate, channels, declick);
        mix.duck(&key.ducking);
        mix.arrange(&key.strips, &[], 0);
        mix
    }

    fn of(lanes: &[Vec<AudioPiece>], rate: u32, channels: u16, declick: i64) -> Self {
        Self {
            lanes: lanes.iter().map(|l| Lane::new(l, declick)).collect(),
            strips: Vec::new(),
            strip_of: vec![None; lanes.len()],
            buses: Vec::new(),
            order: Vec::new(),
            out: 0,
            from_mix: None,
            to_mix: None,
            extras: Vec::new(),
            rate,
            channels,
            gain: 1.0,
            declick,
            scratch: MixScratch::default(),
        }
    }

    pub fn ducked(mut self, ducking: &[Ducking]) -> Self {
        self.duck(ducking);
        self
    }

    pub fn planned(plan: &RenderPlan, rate: u32, channels: u16, declick_ms: u32) -> Self {
        let mut mix = Self::new(&plan.audio, rate, channels, declick_ms);
        mix.duck(&plan.ducking);
        mix.arrange(&plan.strips, &plan.buses, plan.bus);
        mix
    }

    pub fn skip_lead(&mut self, plan: &RenderPlan) -> Result<()> {
        let mut left = plan.fps.frame_to_sample(plan.lead, self.rate);
        while left > 0 {
            let n = left.min(LEAD_READ);
            self.mix(n as usize, None, None)?;
            left -= n;
        }
        Ok(())
    }

    pub fn bused(mut self, strips: &[Strip]) -> Self {
        self.arrange(strips, &[], 0);
        self
    }

    fn route(&mut self, buses: &[BusMix], out: usize) {
        let mix = channel_layout(self.channels).bits();
        let mut old = std::mem::take(&mut self.buses);
        self.buses = (buses.iter().enumerate())
            .map(|(k, b)| {
                let mask = mask_of(b.format);
                match old.iter().position(|r| r.same(b, mask)) {
                    Some(i) => {
                        let mut kept = old.swap_remove(i);
                        for (ins, next) in kept.inserts.iter_mut().zip(&b.inserts) {
                            ins.update(next);
                        }
                        kept.silent = b.silent;
                        kept.gain_db = b.gain_db;
                        kept.gain = if b.silent { 0.0 } else { decibels(b.gain_db) };
                        kept.preview_db = None;
                        kept.vca_faders.clone_from(&b.vca_faders);
                        kept.vca_mutes.clone_from(&b.vca_mutes);
                        kept.key_bus = b.key_bus.filter(|&src| src < buses.len() && src != k);
                        kept.outputs.clear();
                        kept.sends.clear();
                        kept
                    }
                    None => Routed::of(b, self.rate, mask, self.declick, k, buses.len()),
                }
            })
            .collect();
        for (k, b) in buses.iter().enumerate() {
            self.buses[k].outputs = (b.outputs.iter())
                .filter(|&&t| t < buses.len() && t != k)
                .map(|&t| {
                    let (from, to) = (self.buses[k].mask, self.buses[t].mask);
                    (t, aimed(from, to, PanLaw::of(b.format), b.pan))
                })
                .collect();
            self.buses[k].sends = (b.sends.iter())
                .filter(|s| s.bus < buses.len() && s.bus != k)
                .map(|s| {
                    let (from, to) = (self.buses[k].mask, self.buses[s.bus].mask);
                    BusSent {
                        to: s.bus,
                        matrix: bus_send_matrix(from, to, b.format, b.pan, s.pan),
                        gain: decibels(s.gain_db),
                        pre: s.pre,
                    }
                })
                .collect();
        }
        let mut targets: Vec<Vec<usize>> = (self.buses.iter())
            .map(|b| {
                let mut list: Vec<usize> = b
                    .outputs
                    .iter()
                    .map(|o| o.0)
                    .chain(b.sends.iter().map(|s| s.to))
                    .collect();
                list.sort_unstable();
                list.dedup();
                list
            })
            .collect();
        for (k, b) in self.buses.iter().enumerate() {
            if let Some(src) = b.key_bus
                && src < targets.len()
                && src != k
                && !targets[src].contains(&k)
            {
                targets[src].push(k);
            }
        }
        self.order = vidcut_core::render::bus_order(&targets)
            .unwrap_or_else(|| (0..self.buses.len()).collect());
        self.out = if out < self.buses.len() { out } else { 0 };
        self.from_mix = (self.buses.get(self.out)).and_then(|b| conversion(mix, b.mask));
        self.to_mix = (self.buses.get(self.out)).and_then(|b| conversion(b.mask, mix));
        self.convert_extras();
    }

    pub fn add_tracks(&mut self, tracks: &[(usize, u16)]) {
        self.extras = (tracks.iter())
            .map(|&(bus, channels)| Extra {
                bus,
                channels,
                to: None,
                gain: 1.0,
            })
            .collect();
        self.convert_extras();
    }

    fn convert_extras(&mut self) {
        for e in &mut self.extras {
            let to = channel_layout(e.channels).bits();
            e.to = (self.buses.get(e.bus)).and_then(|b| conversion(b.mask, to));
        }
    }

    pub fn set_track_gain_db(&mut self, track: usize, db: f64) {
        match track.checked_sub(1) {
            None => self.set_gain_db(db),
            Some(k) => {
                if let Some(e) = self.extras.get_mut(k) {
                    e.gain = 10f64.powf(db / 20.0) as f32;
                }
            }
        }
    }

    fn run_bus_dynamics(&mut self, k: usize, n: usize, sum: &mut [f32]) -> Result<()> {
        let in_peak = peak_all(sum);
        let key_bus = self.buses[k]
            .key_bus
            .filter(|&src| src < self.buses.len() && src != k);
        if self.buses[k].dynamics.is_some() {
            let (out_peak, meter) = if let Some(src) = key_bus {
                let src_ch = self.buses[src].channels;
                let left_only = self.buses[src].format == TrackFormat::Stereo;
                let src_sum = &self.scratch.sums[src];
                let (_, dynamics) = self.buses[k].dynamics.as_mut().expect("checked above");
                dynamics.run_keyed_with(sum, Some((src_sum, src_ch, left_only)));
                (peak_all(sum), dynamics.take_meter())
            } else {
                let ch = self.buses[k].channels;
                let key = match self.buses[k].key.as_mut() {
                    Some((_, key)) => Some(key.read_slice(n)?.to_vec()),
                    None => None,
                };
                let (_, dynamics) = self.buses[k].dynamics.as_mut().expect("checked above");
                dynamics.run_keyed_with(sum, key.as_deref().map(|s| (s, ch, false)));
                (peak_all(sum), dynamics.take_meter())
            };
            self.buses[k].last_in_peak = in_peak;
            self.buses[k].last_out_peak = out_peak;
            self.buses[k].last_meter = meter;
        } else {
            self.buses[k].last_in_peak = in_peak;
            self.buses[k].last_out_peak = in_peak;
            self.buses[k].last_meter = DynamicsMeter::default();
        }
        Ok(())
    }

    fn through_buses(&mut self, n: usize) -> Result<()> {
        let ch = usize::from(self.channels);
        let out_ch = self.buses[self.out].channels;
        add_converted(
            &self.scratch.unrouted,
            ch,
            &mut self.scratch.sums[self.out],
            out_ch,
            self.from_mix.as_deref(),
        );
        let order = std::mem::take(&mut self.order);
        let res = (|| -> Result<()> {
            for &k in &order {
                let mut sum = std::mem::take(&mut self.scratch.sums[k]);
                let fx_first = self.buses[k].effects_order.fx_before_dy();
                if fx_first {
                    for ins in &mut self.buses[k].inserts {
                        ins.process_slice(&mut sum);
                    }
                    self.run_bus_dynamics(k, n, &mut sum)?;
                } else {
                    self.run_bus_dynamics(k, n, &mut sum)?;
                    for ins in &mut self.buses[k].inserts {
                        ins.process_slice(&mut sum);
                    }
                }
                let bus_ch = self.buses[k].channels;
                for i in 0..self.buses[k].sends.len() {
                    if !self.buses[k].sends[i].pre {
                        continue;
                    }
                    let t = self.buses[k].sends[i].to;
                    let gain = self.buses[k].sends[i].gain;
                    let into = self.buses[t].channels;
                    let m = self.buses[k].sends[i].matrix.as_deref();
                    add_converted_scaled(&sum, bus_ch, &mut self.scratch.sums[t], into, m, gain);
                }
                let from = self.buses[k].at;
                self.buses[k].at += n as i64;
                self.buses[k].apply_level(&mut sum, from);
                self.buses[k].last_post_fader = peak_all(&sum);
                self.buses[k].last_post_fader_left = peak_channel(&sum, self.buses[k].channels, 0);
                for i in 0..self.buses[k].outputs.len() {
                    let t = self.buses[k].outputs[i].0;
                    let into = self.buses[t].channels;
                    let m = self.buses[k].outputs[i].1.as_deref();
                    add_converted(&sum, bus_ch, &mut self.scratch.sums[t], into, m);
                }
                for i in 0..self.buses[k].sends.len() {
                    if self.buses[k].sends[i].pre {
                        continue;
                    }
                    let t = self.buses[k].sends[i].to;
                    let gain = self.buses[k].sends[i].gain;
                    let into = self.buses[t].channels;
                    let m = self.buses[k].sends[i].matrix.as_deref();
                    add_converted_scaled(&sum, bus_ch, &mut self.scratch.sums[t], into, m, gain);
                }
                self.scratch.sums[k] = sum;
            }
            Ok(())
        })();
        self.order = order;
        res?;
        let tracks = &mut self.scratch.tracks;
        tracks[0].clear();
        tracks[0].resize(self.scratch.unrouted.len(), 0.0);
        add_converted(
            &self.scratch.sums[self.out],
            out_ch,
            &mut tracks[0],
            ch,
            self.to_mix.as_deref(),
        );
        for (track, e) in tracks[1..].iter_mut().zip(&self.extras) {
            let into = usize::from(e.channels);
            track.clear();
            track.resize(n * into, 0.0);
            if let Some(b) = self.buses.get(e.bus) {
                add_converted(
                    &self.scratch.sums[e.bus],
                    b.channels,
                    track,
                    into,
                    e.to.as_deref(),
                );
            }
        }
        Ok(())
    }

    fn arrange(&mut self, strips: &[Strip], buses: &[BusMix], out: usize) {
        self.route(buses, out);
        let mix = channel_layout(self.channels).bits();
        let masks: Vec<u64> = (strips.iter())
            .map(|s| strip_mask(s, !self.buses.is_empty(), mix))
            .collect();
        let mut old = std::mem::take(&mut self.strips);
        self.strips = (strips.iter().zip(&masks))
            .map(
                |(b, &mask)| match old.iter().position(|m| m.same(b, mask)) {
                    Some(i) => {
                        let mut kept = old.swap_remove(i);
                        for (ins, next) in kept.inserts.iter_mut().zip(&b.inserts) {
                            ins.update(next);
                        }
                        kept.track.clone_from(&b.track);
                        kept.trim = trim_of(b);
                        kept.gain_db = b.gain_db;
                        kept.gain = decibels(b.gain_db);
                        kept.pan = b.pan;
                        kept.law = b.law;
                        kept.fader.clone_from(&b.fader);
                        kept.pan_curve.clone_from(&b.pan_curve);
                        kept.mute.clone_from(&b.mute);
                        kept.vca_faders.clone_from(&b.vca_faders);
                        kept.vca_mutes.clone_from(&b.vca_mutes);
                        kept
                    }
                    None => Mixed::of(b, self.rate, mask, self.declick),
                },
            )
            .collect();
        let routed = !self.buses.is_empty();
        for (m, b) in self.strips.iter_mut().zip(strips) {
            m.routed = routed;
            m.muted = b.muted;
            m.silent = b.fader.is_none()
                && b.vca_faders.is_empty()
                && vidcut_core::validate::fader_silent(b.gain_db);
            let adaptive = matches!(b.format, Some(TrackFormat::Adaptive(_)));
            m.outputs = (b.outputs.iter())
                .filter_map(|&k| match adaptive {
                    true => Some(Fed::adaptive(k, m.mask, buses.get(k)?.format)),
                    false => Some(Fed::new(k, m.mask, self.buses.get(k)?.mask)),
                })
                .collect();
            m.sends = (b.sends.iter())
                .filter_map(|s| {
                    let fed = match adaptive {
                        true => Fed::adaptive(s.bus, m.mask, buses.get(s.bus)?.format),
                        false => Fed::new(s.bus, m.mask, self.buses.get(s.bus)?.mask),
                    };
                    Some(Sent {
                        fed,
                        gain: decibels(s.gain_db),
                        pan: s.pan,
                        pre: s.pre,
                    })
                })
                .collect();
        }
        for i in 0..self.strips.len() {
            let (top, up) = match self.strips[i].into {
                Some(h) if h < i => {
                    let fed = Fed::new(h, self.strips[i].mask, self.strips[h].mask);
                    (self.strips[h].top, routed.then_some(fed))
                }
                _ => (i, None),
            };
            self.strips[i].top = top;
            self.strips[i].up = up;
        }
        self.strip_of = vec![None; self.lanes.len()];
        for (i, bus) in self.strips.iter().enumerate() {
            for &lane in &bus.lanes {
                if let Some(slot) = self.strip_of.get_mut(lane) {
                    *slot = Some(i);
                }
            }
        }
        for (lane, bus) in self.lanes.iter_mut().zip(&self.strip_of) {
            lane.bused = bus.is_some();
            lane.track_pan = bus.filter(|_| !routed).map_or(0.0, |b| self.strips[b].pan);
            lane.track_law = bus.map_or(PanLaw::Stereo, |b| self.strips[b].law);
        }
    }

    fn clear_strips(&mut self) {
        for bus in &mut self.strips {
            bus.clear(self.rate);
        }
        for bus in &mut self.buses {
            bus.clear(self.rate);
        }
    }

    fn duck(&mut self, ducking: &[Ducking]) {
        for lane in &mut self.lanes {
            lane.dip = None;
        }
        for d in ducking.iter().filter(|d| !d.dip.active.is_empty()) {
            let dip = Arc::new(d.dip.clone());
            for &i in &d.lanes {
                if let Some(lane) = self.lanes.get_mut(i) {
                    lane.dip = Some(dip.clone());
                }
            }
        }
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    pub fn lanes(&self) -> usize {
        self.lanes.len()
    }

    pub fn set_gain_db(&mut self, db: f64) {
        self.gain = 10f64.powf(db / 20.0) as f32;
    }

    pub fn set_lane_db(&mut self, lane: usize, db: f64) -> Result<()> {
        let Some(lane) = self.lanes.get_mut(lane) else {
            return Err(Error::Invalid(format!("no audio lane {lane}")));
        };
        lane.trim = 10f64.powf(db / 20.0) as f32;
        Ok(())
    }

    pub fn set_bus_db(&mut self, bus: usize, db: f64) -> Result<()> {
        let Some(b) = self.buses.get_mut(bus) else {
            return Err(Error::Invalid(format!("no bus {bus}")));
        };
        b.preview_db = Some(db);
        b.gain = match b.silent || vidcut_core::validate::fader_silent(db) {
            true => 0.0,
            false => decibels(db),
        };
        Ok(())
    }

    pub fn clear_bus_db(&mut self, bus: usize) {
        let Some(b) = self.buses.get_mut(bus) else {
            return;
        };
        b.preview_db = None;
        b.gain = match b.silent || vidcut_core::validate::fader_silent(b.gain_db) {
            true => 0.0,
            false => decibels(b.gain_db),
        };
    }

    pub fn buses(&self) -> usize {
        self.buses.len()
    }

    pub fn seek(&mut self, sample: i64) {
        for lane in &mut self.lanes {
            lane.seek(sample);
        }
        for bus in &mut self.strips {
            bus.seek_key(sample);
            bus.at = sample;
        }
        for bus in &mut self.buses {
            bus.seek_key(sample);
            bus.at = sample;
        }
        self.clear_strips();
    }

    pub fn unheard(&mut self) -> Option<String> {
        if let Some(msg) = self.lanes.iter_mut().find_map(|l| l.unheard.take()) {
            return Some(msg);
        }
        for s in &mut self.strips {
            for ins in &mut s.inserts {
                if let Some(Fx::Plugin(p)) = ins.run.as_mut()
                    && let Some(msg) = p.take_warning()
                {
                    return Some(msg);
                }
            }
        }
        for b in &mut self.buses {
            for ins in &mut b.inserts {
                if let Some(Fx::Plugin(p)) = ins.run.as_mut()
                    && let Some(msg) = p.take_warning()
                {
                    return Some(msg);
                }
            }
        }
        None
    }

    pub fn replan(&mut self, plan: &RenderPlan, sample: i64) {
        let lanes = &plan.audio;
        let declick = self.declick;
        let at = self.lanes.first().map(|l| l.at);
        let mut old: Vec<_> = self
            .lanes
            .iter_mut()
            .map(|l| {
                (
                    l.source.take(),
                    std::mem::take(&mut l.plugins),
                    l.plugin_format,
                )
            })
            .collect();
        self.lanes = lanes
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let mut lane = Lane::new(l, declick);
                if let Some((src, plugins, fmt)) = old.get_mut(i) {
                    lane.source = src.take();
                    lane.plugins = std::mem::take(plugins);
                    lane.plugin_format = *fmt;
                }
                lane
            })
            .collect();
        self.duck(&plan.ducking);
        self.arrange(&plan.strips, &plan.buses, plan.bus);
        for lane in &mut self.lanes {
            lane.seek(sample);
        }
        for bus in &mut self.strips {
            bus.seek_key(sample);
            bus.at = sample;
        }
        for bus in &mut self.buses {
            bus.seek_key(sample);
            bus.at = sample;
        }
        if at != Some(sample) {
            self.clear_strips();
        }
        for bus in &mut self.strips {
            bus.restart_look_ahead();
        }
    }

    fn mix(
        &mut self,
        n: usize,
        mut peaks: Option<&mut [f32]>,
        meters: Option<&mut Vec<StripMeter>>,
    ) -> Result<()> {
        let ch = usize::from(self.channels);
        let mask = channel_layout(self.channels).bits();
        let out_len = n * ch;
        self.scratch.unrouted.clear();
        self.scratch.unrouted.resize(out_len, 0.0);
        if peaks.is_some() {
            self.scratch.lane_out.resize(out_len, 0.0);
        }
        for (i, lane) in self.lanes.iter_mut().enumerate() {
            if self.strip_of.get(i).copied().flatten().is_some() {
                continue;
            }
            match peaks.as_deref_mut() {
                None => lane.mix_into(&mut self.scratch.unrouted, self.rate, mask)?,
                Some(peaks) => {
                    self.scratch.lane_out.fill(0.0);
                    lane.mix_into(&mut self.scratch.lane_out, self.rate, mask)?;
                    add_peaked(
                        &self.scratch.lane_out,
                        &mut self.scratch.unrouted,
                        &mut peaks[i * ch..(i + 1) * ch],
                    );
                }
            }
        }
        self.scratch.trims.clear();
        self.scratch.trims.resize(self.strips.len(), 1.0);
        for (lane, bus) in self.lanes.iter().zip(&self.strip_of) {
            if let Some(b) = *bus {
                self.scratch.trims[self.strips[b].top] = lane.trim;
            }
        }
        self.scratch.tops.clear();
        self.scratch.tops.resize(self.strips.len() * ch, 0.0);
        self.scratch.sums.resize_with(self.buses.len(), Vec::new);
        for (sum, b) in self.scratch.sums.iter_mut().zip(&self.buses) {
            sum.clear();
            sum.resize(n * b.channels, 0.0);
        }
        self.scratch
            .strips
            .resize_with(self.strips.len(), StripScratch::default);
        let mut feed = Feed {
            lanes: &mut self.lanes,
            strips: &mut self.strips,
            strip_of: &self.strip_of,
            trims: &self.scratch.trims,
            scratch: &mut self.scratch.strips,
            rate: self.rate,
        };
        for b in 0..feed.strips.len() {
            if feed.strips[b].into.is_some_and(|up| up < b) {
                continue;
            }
            let gain = feed.pull(b, n)?;
            let strip = &feed.strips[b];
            let sum = &mut feed.scratch[b].sum;
            let pans = &feed.scratch[b].pans;
            let from = strip.at - n as i64;
            strip.fill_pans(from, n, &mut self.scratch.track_pans);
            let track = &self.scratch.track_pans;
            for sent in strip.sends.iter().filter(|s| s.pre) {
                feed_into(
                    sum,
                    strip,
                    &sent.fed,
                    sent.aim(track, pans),
                    sent.gain,
                    &mut self.scratch.sums[sent.fed.to],
                );
            }
            if strip.muted || (strip.silent && self.scratch.trims[strip.top] == 1.0) {
                continue;
            }
            if strip.fader.is_none() && strip.vca_faders.is_empty() {
                scale(sum, gain);
            } else {
                scale(sum, self.scratch.trims[strip.top]);
            }
            strip.automate(sum, from);
            let strip_peaks = &mut self.scratch.tops[b * ch..(b + 1) * ch];
            if self.scratch.sums.is_empty() {
                add_peaked(sum, &mut self.scratch.unrouted, strip_peaks);
                continue;
            }
            peaked(sum, strip.channels, strip_peaks);
            for fed in &strip.outputs {
                feed_into(
                    sum,
                    strip,
                    fed,
                    (track, pans),
                    1.0,
                    &mut self.scratch.sums[fed.to],
                );
            }
            for sent in strip.sends.iter().filter(|s| !s.pre) {
                feed_into(
                    sum,
                    strip,
                    &sent.fed,
                    sent.aim(track, pans),
                    sent.gain,
                    &mut self.scratch.sums[sent.fed.to],
                );
            }
        }
        self.scratch
            .tracks
            .resize_with(1 + self.extras.len(), Vec::new);
        if self.buses.is_empty() {
            std::mem::swap(&mut self.scratch.tracks[0], &mut self.scratch.unrouted);
            for (track, e) in self.scratch.tracks[1..].iter_mut().zip(&self.extras) {
                track.clear();
                track.resize(n * usize::from(e.channels), 0.0);
            }
        } else {
            self.through_buses(n)?;
        }
        if let Some(peaks) = peaks {
            for bus in &self.strips {
                let top = &self.scratch.tops[bus.top * ch..(bus.top + 1) * ch];
                for &lane in &bus.lanes {
                    peaks[lane * ch..(lane + 1) * ch].copy_from_slice(top);
                }
            }
        }
        if let Some(meters) = meters {
            meters.clear();
            for s in &self.strips {
                if let Some(id) = &s.track {
                    meters.push(StripMeter {
                        id: id.clone(),
                        input: s.last_in_peak,
                        output: s.last_out_peak,
                        gr_db: s.last_meter.gr_db,
                        sidechain: s.last_meter.key_peak,
                        post_fader: s.last_pre_fader,
                        post_fader_left: s.last_pre_fader,
                    });
                }
            }
            for b in &self.buses {
                meters.push(StripMeter {
                    id: b.id.clone(),
                    input: b.last_in_peak,
                    output: b.last_out_peak,
                    gr_db: b.last_meter.gr_db,
                    sidechain: b.last_meter.key_peak,
                    post_fader: b.last_post_fader,
                    post_fader_left: b.last_post_fader_left,
                });
            }
        }
        let gains = std::iter::once(self.gain).chain(self.extras.iter().map(|e| e.gain));
        for (track, gain) in self.scratch.tracks.iter_mut().zip(gains) {
            scale(track, gain);
        }
        Ok(())
    }

    fn read_slice(&mut self, n: usize) -> Result<&[f32]> {
        self.mix(n, None, None)?;
        Ok(&self.scratch.tracks[0])
    }

    pub fn read_metered(&mut self, n: usize) -> Result<Metered> {
        let mut peaks = vec![0.0f32; self.lanes.len() * usize::from(self.channels)];
        let mut strips = Vec::new();
        self.mix(n, Some(&mut peaks), Some(&mut strips))?;
        Ok(Metered {
            samples: self.scratch.tracks[0].clone(),
            lanes: peaks,
            strips,
        })
    }

    pub fn read(&mut self, n: usize) -> Result<Vec<f32>> {
        self.mix(n, None, None)?;
        Ok(self.scratch.tracks[0].clone())
    }

    pub fn read_tracks(&mut self, n: usize) -> Result<Vec<Vec<f32>>> {
        self.mix(n, None, None)?;
        Ok(self.scratch.tracks.clone())
    }
}

fn peaked(from: &[f32], channels: usize, peaks: &mut [f32]) {
    for frame in from.chunks(channels.max(1)) {
        for (s, p) in frame.iter().zip(peaks.iter_mut()) {
            *p = p.max(s.abs());
        }
    }
}

fn add_peaked(from: &[f32], into: &mut [f32], peaks: &mut [f32]) {
    let ch = peaks.len().max(1);
    for (frame, mixed) in from.chunks(ch).zip(into.chunks_mut(ch)) {
        for ((s, m), p) in frame.iter().zip(mixed.iter_mut()).zip(peaks.iter_mut()) {
            *m += s;
            *p = p.max(s.abs());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use vidcut_core::model::{AudioPlugin, Compressor, TrackDynamics, TrackFormat};
    use vidcut_core::render::{AudioPiece, BusMix, PanLaw, RenderPlan, SidechainMix, Strip};

    use super::{AudioMix, HALF, mask_of, placed, sample_format};
    use crate::ffmpeg::ffi;

    const RATE: u32 = 48_000;

    fn wav(path: &Path, channels: u16, value: f32) {
        let data = RATE * u32::from(channels) * 2;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&channels.to_le_bytes());
        b.extend_from_slice(&RATE.to_le_bytes());
        b.extend_from_slice(&(RATE * u32::from(channels) * 2).to_le_bytes());
        b.extend_from_slice(&(channels * 2).to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data.to_le_bytes());
        let sample = ((value * 32768.0) as i16).to_le_bytes();
        for _ in 0..RATE * u32::from(channels) {
            b.extend_from_slice(&sample);
        }
        std::fs::write(path, b).unwrap();
    }

    fn piece(path: &Path) -> AudioPiece {
        serde_json::from_value(serde_json::json!({
            "kind": "source",
            "media": "m",
            "path": path,
            "stream": 0,
            "origin": 0.0,
            "source_sample": 0,
            "samples": RATE,
            "gain_db": 0.0,
        }))
        .unwrap()
    }

    #[test]
    fn a_mono_sidechain_source_keys_the_compressor_at_its_own_level() {
        let dir = tempfile::tempdir().unwrap();
        let (target, key) = (dir.path().join("target.wav"), dir.path().join("key.wav"));
        wav(&target, 2, 0.25);
        wav(&key, 1, 0.5);
        let base = vidcut_core::dynamics::first();
        let dynamics = TrackDynamics {
            compressor: Compressor {
                on: true,
                threshold_db: -30.0,
                ratio: 4.0,
                ..base.compressor
            },
            ..base
        };
        let strip = Strip {
            track: None,
            lanes: vec![0],
            into: None,
            leveler: None,
            inserts: Vec::new(),
            dynamics: Some(dynamics),
            key: Some(SidechainMix::of_lanes(vec![vec![piece(&key)]])),
            equalizer: None,
            effects_order: Default::default(),
            trim_db: 0.0,
            polarity: false,
            pan: 0.0,
            law: PanLaw::Stereo,
            gain_db: 0.0,
            format: None,
            outputs: Vec::new(),
            sends: Vec::new(),
            muted: false,
            fader: None,
            pan_curve: None,
            mute: None,
            vca_faders: Vec::new(),
            vca_mutes: Vec::new(),
            adc: true,
        };
        let mut mix = AudioMix::new(&[vec![piece(&target)]], RATE, 2, 0).bused(&[strip]);
        let out = mix.read(RATE as usize).unwrap();
        let gain = 20.0 * f64::from(out[out.len() - 1] / 0.25).log10();
        assert_eq!((gain * 1000.0).round() / 1000.0, -17.985);
    }

    fn routed(format: TrackFormat, outputs: Vec<usize>) -> Strip {
        Strip {
            track: None,
            lanes: vec![0],
            into: None,
            leveler: None,
            inserts: Vec::new(),
            dynamics: None,
            key: None,
            equalizer: None,
            effects_order: Default::default(),
            trim_db: 0.0,
            polarity: false,
            pan: 0.0,
            law: PanLaw::of(format),
            gain_db: 0.0,
            format: Some(format),
            outputs,
            sends: Vec::new(),
            muted: false,
            fader: None,
            pan_curve: None,
            mute: None,
            vca_faders: Vec::new(),
            vca_mutes: Vec::new(),
            adc: true,
        }
    }

    fn bus(format: TrackFormat, gain_db: f64, silent: bool, outputs: Vec<usize>) -> BusMix {
        BusMix {
            id: String::new(),
            format,
            gain_db,
            silent,
            outputs,
            sends: Vec::new(),
            pan: 0.0,
            vca_faders: Vec::new(),
            vca_mutes: Vec::new(),
            inserts: Vec::new(),
            effects_order: Default::default(),
            dynamics: None,
            key: None,
            key_bus: None,
        }
    }

    fn last_frame(source: &Path, strip: Strip, buses: &[BusMix], out: usize) -> Vec<f32> {
        let mut mix = AudioMix::new(&[vec![piece(source)]], RATE, 2, 0);
        mix.arrange(&[strip], buses, out);
        let sound = mix.read(RATE as usize).unwrap();
        (sound[sound.len() - 2..].iter())
            .map(|s| (s * 10_000.0).round() / 10_000.0)
            .collect()
    }

    #[test]
    fn the_fader_of_a_bus_sets_its_level() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("s.wav");
        wav(&source, 2, 0.25);
        let buses = [bus(TrackFormat::Stereo, -6.0, false, vec![])];
        let heard = last_frame(&source, routed(TrackFormat::Stereo, vec![0]), &buses, 0);
        assert_eq!(heard, [0.1253, 0.1253]);
    }

    #[test]
    fn a_muted_bus_gives_no_sound_to_its_outputs() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("s.wav");
        wav(&source, 2, 0.25);
        let buses = [
            bus(TrackFormat::Stereo, 0.0, false, vec![]),
            bus(TrackFormat::Stereo, 0.0, true, vec![0]),
        ];
        let heard = last_frame(&source, routed(TrackFormat::Stereo, vec![1]), &buses, 0);
        assert_eq!(heard, [0.0, 0.0]);
    }

    #[test]
    fn a_mono_bus_goes_to_both_sides_of_a_stereo_bus() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("s.wav");
        wav(&source, 1, 0.5);
        let buses = [
            bus(TrackFormat::Stereo, 0.0, false, vec![]),
            bus(TrackFormat::Mono, 0.0, false, vec![0]),
        ];
        let heard = last_frame(&source, routed(TrackFormat::Mono, vec![1]), &buses, 0);
        assert_eq!(heard, [0.354, 0.354]);
    }

    #[test]
    fn a_mono_track_pans_into_a_stereo_bus_with_the_mono_law() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("s.wav");
        wav(&source, 1, 0.5);
        let buses = [bus(TrackFormat::Stereo, 0.0, false, vec![])];
        let strip = Strip {
            pan: -50.0,
            ..routed(TrackFormat::Mono, vec![0])
        };
        assert_eq!(last_frame(&source, strip, &buses, 0), [0.4775, 0.1285]);
    }

    #[test]
    fn the_pan_of_a_mono_track_does_not_act_on_a_mono_bus() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("s.wav");
        wav(&source, 1, 0.5);
        let buses = [bus(TrackFormat::Mono, 0.0, false, vec![])];
        let strip = Strip {
            pan: -50.0,
            ..routed(TrackFormat::Mono, vec![0])
        };
        assert_eq!(last_frame(&source, strip, &buses, 0), [0.5, 0.5]);
    }

    #[test]
    fn the_pan_of_a_stereo_track_acts_on_a_five_one_bus() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("s.wav");
        wav(&source, 2, 0.25);
        let buses = [bus(TrackFormat::FiveOne, 0.0, false, vec![])];
        let strip = Strip {
            pan: -50.0,
            ..routed(TrackFormat::Stereo, vec![0])
        };
        assert_eq!(last_frame(&source, strip, &buses, 0), [0.3741, 0.1253]);
    }

    #[test]
    fn the_sound_is_the_bus_that_the_plan_names() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("s.wav");
        wav(&source, 2, 0.25);
        let buses = [
            bus(TrackFormat::Stereo, 0.0, false, vec![]),
            bus(TrackFormat::Stereo, 0.0, false, vec![]),
        ];
        let heard = last_frame(&source, routed(TrackFormat::Stereo, vec![1]), &buses, 1);
        assert_eq!(heard, [0.25, 0.25]);
    }

    fn two_tracks(source: &Path, gain_db: f64) -> Vec<Vec<f32>> {
        let buses = [
            bus(TrackFormat::Stereo, 0.0, false, vec![]),
            bus(TrackFormat::Stereo, -6.0, false, vec![]),
        ];
        let mut mix = AudioMix::new(&[vec![piece(source)]], RATE, 2, 0);
        mix.arrange(&[routed(TrackFormat::Stereo, vec![0, 1])], &buses, 0);
        mix.add_tracks(&[(1, 2)]);
        mix.set_track_gain_db(1, gain_db);
        let tracks = mix.read_tracks(RATE as usize).unwrap();
        (tracks.iter())
            .map(|t| {
                (t[t.len() - 2..].iter())
                    .map(|s| (s * 10_000.0).round() / 10_000.0)
                    .collect()
            })
            .collect()
    }

    #[test]
    fn each_output_track_is_the_sound_of_its_bus() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("s.wav");
        wav(&source, 2, 0.25);
        assert_eq!(
            two_tracks(&source, 0.0),
            [vec![0.25, 0.25], vec![0.1253, 0.1253]]
        );
    }

    #[test]
    fn the_gain_of_a_track_changes_only_that_track() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("s.wav");
        wav(&source, 2, 0.25);
        assert_eq!(
            two_tracks(&source, 6.0),
            [vec![0.25, 0.25], vec![0.25, 0.25]]
        );
    }

    fn thousandths(from: TrackFormat, to: TrackFormat, fold: f64) -> Vec<Vec<i32>> {
        let m = placed(mask_of(from), mask_of(to), fold).unwrap();
        let ins = mask_of(from).count_ones() as usize;
        (m.chunks(ins))
            .map(|row| row.iter().map(|w| (w * 1000.0).round() as i32).collect())
            .collect()
    }

    #[test]
    fn a_five_one_bus_folds_down_into_a_stereo_bus() {
        assert_eq!(
            thousandths(TrackFormat::FiveOne, TrackFormat::Stereo, HALF),
            [[1000, 0, 707, 0, 707, 0], [0, 1000, 707, 0, 0, 707]]
        );
    }

    #[test]
    fn a_five_one_track_keeps_its_surrounds_whole_in_a_stereo_bus() {
        assert_eq!(
            thousandths(TrackFormat::FiveOne, TrackFormat::Stereo, 1.0),
            [[1000, 0, 707, 0, 1000, 0], [0, 1000, 707, 0, 0, 1000]]
        );
    }

    #[test]
    fn a_stereo_track_adds_both_sides_into_a_mono_bus() {
        assert_eq!(
            thousandths(TrackFormat::Stereo, TrackFormat::Mono, 1.0),
            [[1000, 1000]]
        );
    }

    #[test]
    fn a_five_one_track_goes_to_the_backs_of_a_seven_one_bus() {
        assert_eq!(
            thousandths(TrackFormat::FiveOne, TrackFormat::SevenOne, 1.0),
            [
                [1000, 0, 0, 0, 0, 0],
                [0, 1000, 0, 0, 0, 0],
                [0, 0, 1000, 0, 0, 0],
                [0, 0, 0, 1000, 0, 0],
                [0, 0, 0, 0, 1000, 0],
                [0, 0, 0, 0, 0, 1000],
                [0, 0, 0, 0, 0, 0],
                [0, 0, 0, 0, 0, 0],
            ]
        );
    }

    #[test]
    fn the_sides_of_a_seven_one_track_split_into_a_five_one_bus() {
        assert_eq!(
            thousandths(TrackFormat::SevenOne, TrackFormat::FiveOne, 1.0),
            [
                [1000, 0, 0, 0, 0, 0, 707, 0],
                [0, 1000, 0, 0, 0, 0, 0, 707],
                [0, 0, 1000, 0, 0, 0, 0, 0],
                [0, 0, 0, 1000, 0, 0, 0, 0],
                [0, 0, 0, 0, 1000, 0, 707, 0],
                [0, 0, 0, 0, 0, 1000, 0, 707],
            ]
        );
    }

    #[test]
    fn a_sample_format_past_the_list_is_refused() {
        let past = ffi::AVSampleFormat::AV_SAMPLE_FMT_NB as i32 + 1;
        assert_eq!(sample_format(past), None);
    }

    #[test]
    fn float_is_a_sample_format() {
        assert_eq!(
            sample_format(ffi::AVSampleFormat::AV_SAMPLE_FMT_FLT as i32),
            Some(ffi::AVSampleFormat::AV_SAMPLE_FMT_FLT)
        );
    }

    #[test]
    fn missing_clip_and_insert_plugins_bypass_dry_and_report_unheard() {
        crate::plugins::with_test_catalog(vidcut_core::plugins::PluginCatalog::default(), || {
            let dir = tempfile::tempdir().unwrap();
            let src = dir.path().join("tone.wav");
            wav(&src, 2, 0.25);
            let missing = vidcut_core::model::AudioPlugin::new(
                vidcut_core::model::PluginFormat::Clap,
                "missing.plugin.id",
                "Missing FX",
            );
            let clip_piece: AudioPiece = serde_json::from_value(serde_json::json!({
                "kind": "source",
                "media": "m",
                "path": src,
                "stream": 0,
                "origin": 0.0,
                "source_sample": 0,
                "samples": 512,
                "gain_db": 0.0,
                "plugins": [missing],
            }))
            .unwrap();
            let strip = Strip {
                track: None,
                lanes: vec![0],
                into: None,
                leveler: None,
                inserts: vec![vidcut_core::model::Insert::Plugin(
                    vidcut_core::model::AudioPlugin::new(
                        vidcut_core::model::PluginFormat::Clap,
                        "missing.insert.id",
                        "Missing Insert",
                    ),
                )],
                dynamics: None,
                key: None,
                equalizer: None,
                effects_order: Default::default(),
                trim_db: 0.0,
                polarity: false,
                pan: 0.0,
                law: PanLaw::Stereo,
                gain_db: 0.0,
                format: Some(TrackFormat::Stereo),
                outputs: vec![],
                sends: vec![],
                muted: false,
                fader: None,
                pan_curve: None,
                mute: None,
                vca_faders: Vec::new(),
                vca_mutes: Vec::new(),
                adc: true,
            };
            let mut dry = AudioMix::new(&[vec![piece(&src)]], RATE, 2, 0);
            let dry_out = dry.read(512).unwrap();
            let mut mix = AudioMix::new(&[vec![clip_piece]], RATE, 2, 0).bused(&[strip]);
            let wet_out = mix.read(512).unwrap();
            assert_eq!(wet_out, dry_out);
            let w1 = mix.unheard().unwrap();
            let w2 = mix.unheard().unwrap();
            assert!(w1.contains("Missing FX"));
            assert!(w2.contains("Missing Insert"));
            assert_eq!(mix.unheard(), None);
        });
    }

    #[test]
    fn track_insert_plugin_lookahead_stays_aligned_with_dry_track() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("impulse.wav");
        let data = RATE * 2 * 2;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&RATE.to_le_bytes());
        b.extend_from_slice(&(RATE * 4).to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data.to_le_bytes());
        for i in 0..RATE {
            let v: i16 = if i == 100 { 16_384 } else { 0 };
            b.extend_from_slice(&v.to_le_bytes());
            b.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(&src, b).unwrap();
        let strip = Strip {
            track: None,
            lanes: vec![0],
            into: None,
            leveler: None,
            inserts: Vec::new(),
            dynamics: None,
            key: None,
            equalizer: None,
            effects_order: Default::default(),
            trim_db: 0.0,
            polarity: false,
            pan: 0.0,
            law: PanLaw::Stereo,
            gain_db: 0.0,
            format: Some(TrackFormat::Stereo),
            outputs: vec![],
            sends: vec![],
            muted: false,
            fader: None,
            pan_curve: None,
            mute: None,
            vca_faders: Vec::new(),
            vca_mutes: Vec::new(),
            adc: true,
        };
        let mut mix = AudioMix::new(&[vec![piece(&src)]], RATE, 2, 0).bused(&[strip]);
        mix.strips[0].inserts.push(super::Inserted {
            settings: vidcut_core::model::Insert::Plugin(vidcut_core::model::AudioPlugin::new(
                vidcut_core::model::PluginFormat::Clap,
                "test.delay",
                "Delay",
            )),
            rate: RATE,
            channels: 2,
            adc: true,
            run: Some(super::Fx::Plugin(Box::new(
                crate::plugins::HostedPlugin::test_delay(64, 2),
            ))),
        });
        let out = mix.read(512).unwrap();
        let peak_frame = out
            .as_chunks::<2>()
            .0
            .iter()
            .enumerate()
            .max_by(|a, b| a.1[0].abs().total_cmp(&b.1[0].abs()))
            .unwrap()
            .0;
        assert_eq!(peak_frame, 100);
    }

    #[test]
    fn track_insert_plugin_with_adc_off_keeps_plugin_delay_uncompensated() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("impulse_noadc.wav");
        let data = RATE * 2 * 2;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&RATE.to_le_bytes());
        b.extend_from_slice(&(RATE * 4).to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data.to_le_bytes());
        for i in 0..RATE {
            let v: i16 = if i == 100 { 16_384 } else { 0 };
            b.extend_from_slice(&v.to_le_bytes());
            b.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(&src, b).unwrap();
        let strip = Strip {
            adc: false,
            ..routed(TrackFormat::Stereo, vec![])
        };
        let mut mix = AudioMix::new(&[vec![piece(&src)]], RATE, 2, 0).bused(&[strip]);
        let mut plugin = crate::plugins::HostedPlugin::test_delay(64, 2);
        plugin.set_adc(false);
        mix.strips[0].inserts.push(super::Inserted {
            settings: vidcut_core::model::Insert::Plugin(vidcut_core::model::AudioPlugin::new(
                vidcut_core::model::PluginFormat::Clap,
                "test.delay",
                "Delay",
            )),
            rate: RATE,
            channels: 2,
            adc: false,
            run: Some(super::Fx::Plugin(Box::new(plugin))),
        });
        let out = mix.read(512).unwrap();
        let peak_frame = out
            .as_chunks::<2>()
            .0
            .iter()
            .enumerate()
            .max_by(|a, b| a.1[0].abs().total_cmp(&b.1[0].abs()))
            .unwrap()
            .0;
        assert_eq!(peak_frame, 164);
    }

    #[test]
    fn reused_scratch_buffers_match_single_read_across_varying_chunk_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let mono = dir.path().join("mono.wav");
        let stereo = dir.path().join("stereo.wav");
        wav(&mono, 1, 0.25);
        wav(&stereo, 2, 0.5);
        let mk_strip = |lane: usize, format: TrackFormat, pan: f64| Strip {
            track: None,
            lanes: vec![lane],
            into: None,
            leveler: None,
            inserts: Vec::new(),
            dynamics: None,
            key: None,
            equalizer: None,
            effects_order: Default::default(),
            trim_db: 0.0,
            polarity: false,
            pan,
            law: PanLaw::Stereo,
            gain_db: 0.0,
            format: Some(format),
            outputs: vec![0],
            sends: vec![],
            muted: false,
            fader: None,
            pan_curve: None,
            mute: None,
            vca_faders: Vec::new(),
            vca_mutes: Vec::new(),
            adc: true,
        };
        let buses = [bus(TrackFormat::Stereo, 0.0, false, vec![])];
        let strips = [
            mk_strip(0, TrackFormat::Mono, -50.0),
            mk_strip(1, TrackFormat::Stereo, 0.0),
        ];
        let mk = || {
            let mut m = AudioMix::new(&[vec![piece(&mono)], vec![piece(&stereo)]], RATE, 2, 0);
            m.arrange(&strips, &buses, 0);
            m.add_tracks(&[(0, 2)]);
            m
        };
        let whole = mk().read_tracks(1024).unwrap();
        let mut chunked = mk();
        let mut got = vec![Vec::new(), Vec::new()];
        for n in [137, 512, 375] {
            let part = chunked.read_tracks(n).unwrap();
            got[0].extend_from_slice(&part[0]);
            got[1].extend_from_slice(&part[1]);
        }
        assert_eq!(got, whole);
    }

    #[test]
    fn heard_matrix_routes_multistream_slots_independently() {
        let mut out: ffi::AVChannelLayout = unsafe { std::mem::zeroed() };
        unsafe { ffi::av_channel_layout_from_mask(&mut out, super::channel_layout(2).bits()) };
        let adaptive_slot1 = super::Heard {
            channels: vec![0],
            format: TrackFormat::Adaptive(2),
            slots: vec![1],
        };
        let m1 = super::heard_matrix(&adaptive_slot1, 1, &out).unwrap();
        assert_eq!(m1, vec![0.0, 1.0]);
        let stereo_slot0 = super::Heard {
            channels: vec![0],
            format: TrackFormat::Stereo,
            slots: vec![0],
        };
        let m0 = super::heard_matrix(&stereo_slot0, 1, &out).unwrap();
        assert_eq!(m0, vec![1.0, 0.0]);
        unsafe { ffi::av_channel_layout_uninit(&mut out) };
    }

    fn wav_lr(path: &Path, left: f32, right: f32) {
        let data = RATE * 2 * 2;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&RATE.to_le_bytes());
        b.extend_from_slice(&(RATE * 4).to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data.to_le_bytes());
        let l = ((left * 32768.0) as i16).to_le_bytes();
        let r = ((right * 32768.0) as i16).to_le_bytes();
        for _ in 0..RATE {
            b.extend_from_slice(&l);
            b.extend_from_slice(&r);
        }
        std::fs::write(path, b).unwrap();
    }

    #[test]
    fn track_trim_inverts_polarity_and_scales_level() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("t.wav");
        wav(&src, 2, 0.25);
        let strip = Strip {
            trim_db: 6.0,
            polarity: true,
            ..routed(TrackFormat::Stereo, vec![0])
        };
        let buses = [bus(TrackFormat::Stereo, 0.0, false, vec![])];
        assert_eq!(last_frame(&src, strip, &buses, 0), [-0.4988, -0.4988]);
    }

    #[test]
    fn effects_order_runs_eq_before_or_after_dynamics() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("t.wav");
        wav(&src, 2, 0.25);
        let base = vidcut_core::dynamics::first();
        let dynamics = TrackDynamics {
            compressor: Compressor {
                on: true,
                threshold_db: -20.0,
                ratio: 4.0,
                ..base.compressor
            },
            ..base
        };
        let mut eq = vidcut_core::equalizer::track::first();
        eq.gain_db = -12.0;
        let buses = [bus(TrackFormat::Stereo, 0.0, false, vec![])];
        let dy_then_eq = Strip {
            dynamics: Some(dynamics.clone()),
            equalizer: Some(eq.clone()),
            effects_order: vidcut_core::model::EffectsOrder::FxDyEq,
            ..routed(TrackFormat::Stereo, vec![0])
        };
        let eq_then_dy = Strip {
            dynamics: Some(dynamics),
            equalizer: Some(eq),
            effects_order: vidcut_core::model::EffectsOrder::EqDyFx,
            ..routed(TrackFormat::Stereo, vec![0])
        };
        assert_eq!(last_frame(&src, dy_then_eq, &buses, 0), [0.0316, 0.0316]);
        assert_eq!(last_frame(&src, eq_then_dy, &buses, 0), [0.0628, 0.0628]);
    }

    #[test]
    fn bus_dynamics_compresses_before_bus_fader() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("t.wav");
        wav(&src, 2, 0.25);
        let base = vidcut_core::dynamics::first();
        let dynamics = TrackDynamics {
            compressor: Compressor {
                on: true,
                threshold_db: -20.0,
                ratio: 4.0,
                ..base.compressor
            },
            ..base
        };
        let buses = [BusMix {
            id: "B1".into(),
            dynamics: Some(dynamics),
            ..bus(TrackFormat::Stereo, -6.0, false, vec![])
        }];
        let heard = last_frame(&src, routed(TrackFormat::Stereo, vec![0]), &buses, 0);
        assert_eq!(heard, [0.063, 0.063]);
    }

    #[test]
    fn stereo_bus_sidechain_ignores_right_channel_and_keys_on_left() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.wav");
        let key_r = dir.path().join("key_r.wav");
        let key_l = dir.path().join("key_l.wav");
        wav(&target, 2, 0.25);
        wav_lr(&key_r, 0.0, 0.5);
        wav_lr(&key_l, 0.5, 0.0);
        let base = vidcut_core::dynamics::first();
        let dynamics = TrackDynamics {
            compressor: Compressor {
                on: true,
                threshold_db: -30.0,
                ratio: 4.0,
                ..base.compressor
            },
            ..base
        };
        let run_case = |key_path: &Path| {
            let s0 = routed(TrackFormat::Stereo, vec![0]);
            let s1 = Strip {
                lanes: vec![1],
                ..routed(TrackFormat::Stereo, vec![1])
            };
            let buses = [
                BusMix {
                    id: "B1".into(),
                    dynamics: Some(dynamics.clone()),
                    key_bus: Some(1),
                    ..bus(TrackFormat::Stereo, 0.0, false, vec![])
                },
                BusMix {
                    id: "B2".into(),
                    ..bus(TrackFormat::Stereo, 0.0, false, vec![])
                },
            ];
            let mut mix = AudioMix::new(&[vec![piece(&target)], vec![piece(key_path)]], RATE, 2, 0);
            mix.arrange(&[s0, s1], &buses, 0);
            let out = mix.read(RATE as usize).unwrap();
            (out[out.len() - 1] * 10_000.0).round() / 10_000.0
        };
        assert_eq!(run_case(&key_r), 0.25);
        assert_eq!(run_case(&key_l), 0.0315);
    }

    #[test]
    fn muted_source_bus_gives_no_sidechain_compression() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.wav");
        let key = dir.path().join("key.wav");
        wav(&target, 2, 0.25);
        wav(&key, 2, 0.5);
        let base = vidcut_core::dynamics::first();
        let dynamics = TrackDynamics {
            compressor: Compressor {
                on: true,
                threshold_db: -30.0,
                ratio: 4.0,
                ..base.compressor
            },
            ..base
        };
        let s0 = routed(TrackFormat::Stereo, vec![0]);
        let s1 = Strip {
            lanes: vec![1],
            ..routed(TrackFormat::Stereo, vec![1])
        };
        let buses = [
            BusMix {
                id: "B1".into(),
                dynamics: Some(dynamics),
                key_bus: Some(1),
                ..bus(TrackFormat::Stereo, 0.0, false, vec![])
            },
            BusMix {
                id: "B2".into(),
                ..bus(TrackFormat::Stereo, 0.0, true, vec![])
            },
        ];
        let mut mix = AudioMix::new(&[vec![piece(&target)], vec![piece(&key)]], RATE, 2, 0);
        mix.arrange(&[s0, s1], &buses, 0);
        let out = mix.read(RATE as usize).unwrap();
        assert_eq!((out[out.len() - 1] * 10_000.0).round() / 10_000.0, 0.25);
    }

    #[test]
    fn read_metered_reports_strip_gain_reduction_and_sidechain_peak() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.wav");
        let key = dir.path().join("key.wav");
        wav(&target, 2, 0.25);
        wav(&key, 1, 0.5);
        let base = vidcut_core::dynamics::first();
        let dynamics = TrackDynamics {
            compressor: Compressor {
                on: true,
                threshold_db: -30.0,
                ratio: 4.0,
                ..base.compressor
            },
            ..base
        };
        let strip = Strip {
            track: Some("A1".into()),
            dynamics: Some(dynamics),
            key: Some(SidechainMix::of_lanes(vec![vec![piece(&key)]])),
            ..routed(TrackFormat::Stereo, vec![])
        };
        let mut mix = AudioMix::new(&[vec![piece(&target)]], RATE, 2, 0).bused(&[strip]);
        let metered = mix.read_metered(RATE as usize).unwrap();
        let a1 = metered.strips.iter().find(|s| s.id == "A1").unwrap();
        assert_eq!((f64::from(a1.gr_db[1]) * 10.0).round() / 10.0, -18.0);
        assert_eq!(a1.sidechain, 0.5);
    }

    #[test]
    fn bypassed_track_dynamics_meter_reads_at_dy_stage_before_post_dy_eq() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.wav");
        wav(&target, 2, 0.25);
        let mut eq = vidcut_core::equalizer::track::first();
        eq.gain_db = -12.0;
        let strip = Strip {
            track: Some("A1".into()),
            effects_order: vidcut_core::model::EffectsOrder::FxDyEq,
            dynamics: None,
            equalizer: Some(eq),
            ..routed(TrackFormat::Stereo, vec![])
        };
        let mut mix = AudioMix::new(&[vec![piece(&target)]], RATE, 2, 0).bused(&[strip]);
        let metered = mix.read_metered(RATE as usize).unwrap();
        let a1 = metered.strips.iter().find(|s| s.id == "A1").unwrap();
        assert_eq!((a1.input * 100.0).round() / 100.0, 0.25);
        assert_eq!((a1.output * 100.0).round() / 100.0, 0.25);
    }

    fn wav_impulses(path: &Path, frames: usize, impulses: &[usize]) {
        let data = (frames * 4) as u32;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&RATE.to_le_bytes());
        b.extend_from_slice(&(RATE * 4).to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data.to_le_bytes());
        for i in 0..frames {
            let v: i16 = if impulses.contains(&i) { 16_384 } else { 0 };
            b.extend_from_slice(&v.to_le_bytes());
            b.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(path, b).unwrap();
    }

    fn source_slice(path: &Path, samples: i64, plugins: Vec<AudioPlugin>) -> AudioPiece {
        serde_json::from_value(serde_json::json!({
            "kind": "source",
            "media": "m",
            "path": path,
            "stream": 0,
            "origin": 0.0,
            "source_sample": 0,
            "samples": samples,
            "gain_db": 0.0,
            "opens": true,
            "plugins": plugins,
        }))
        .unwrap()
    }

    #[test]
    fn clip_plugin_hard_cuts_at_exact_clip_out_point() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("clip_tail.wav");
        let quiet = dir.path().join("clip_quiet.wav");
        wav_impulses(&src, 9_600, &[9_399, 9_500]);
        wav_impulses(&quiet, 800, &[]);
        let spec = AudioPlugin::new(vidcut_core::model::PluginFormat::Clap, "test.echo", "Echo");
        let lane = vec![
            source_slice(&src, 9_600, vec![spec.clone()]),
            AudioPiece::Silence { samples: 9_600 },
            source_slice(&quiet, 800, vec![spec.clone()]),
        ];
        let mut mix = AudioMix::new(&[lane], RATE, 2, 0);
        mix.lanes[0].plugin_format = (RATE, 2);
        mix.lanes[0]
            .plugins
            .push((spec, crate::plugins::HostedPlugin::test_echo(200, 0.5, 2)));
        let out = mix.read(20_000).unwrap();
        assert_eq!(out[9_599 * 2], 0.25);
        assert!(out[9_600 * 2..19_200 * 2].iter().all(|&s| s == 0.0));
        assert!(out[19_200 * 2..20_000 * 2].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn track_insert_plugin_tail_rings_continuously_across_gap() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("track_tail.wav");
        wav_impulses(&src, 9_600, &[9_500]);
        let spec = AudioPlugin::new(vidcut_core::model::PluginFormat::Clap, "test.echo", "Echo");
        let lane = vec![
            source_slice(&src, 9_600, Vec::new()),
            AudioPiece::Silence { samples: 9_600 },
        ];
        let strip = routed(TrackFormat::Stereo, vec![]);
        let mut mix = AudioMix::new(&[lane], RATE, 2, 0).bused(&[strip]);
        mix.strips[0].inserts.push(super::Inserted {
            settings: vidcut_core::model::Insert::Plugin(spec),
            rate: RATE,
            channels: 2,
            adc: true,
            run: Some(super::Fx::Plugin(Box::new(
                crate::plugins::HostedPlugin::test_echo(200, 0.5, 2),
            ))),
        });
        let out = mix.read(10_000).unwrap();
        assert_eq!(out[9_500 * 2], 0.5);
        assert_eq!(out[9_700 * 2], 0.25);
    }

    #[test]
    fn bus_insert_plugin_tail_rings_continuously_across_gap() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("bus_tail.wav");
        wav_impulses(&src, 9_600, &[9_500]);
        let spec = AudioPlugin::new(vidcut_core::model::PluginFormat::Clap, "test.echo", "Echo");
        let lane = vec![
            source_slice(&src, 9_600, Vec::new()),
            AudioPiece::Silence { samples: 9_600 },
        ];
        let strip = routed(TrackFormat::Stereo, vec![0]);
        let buses = [bus(TrackFormat::Stereo, 0.0, false, vec![])];
        let mut mix = AudioMix::new(&[lane], RATE, 2, 0);
        mix.arrange(&[strip], &buses, 0);
        mix.buses[0].inserts.push(super::Inserted {
            settings: vidcut_core::model::Insert::Plugin(spec),
            rate: RATE,
            channels: 2,
            adc: true,
            run: Some(super::Fx::Plugin(Box::new(
                crate::plugins::HostedPlugin::test_echo(200, 0.5, 2),
            ))),
        });
        let out = mix.read(10_000).unwrap();
        assert_eq!(out[9_500 * 2], 0.5);
        assert_eq!(out[9_700 * 2], 0.25);
    }

    fn lead_plan(lead: i64) -> RenderPlan {
        RenderPlan {
            fps: vidcut_core::time::Rational::new(24, 1).unwrap(),
            width: 16,
            height: 16,
            sample_rate: RATE,
            channels: 2,
            frames: 24,
            video: Vec::new(),
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: 0,
            range: (lead, lead + 24),
            lead,
            name: "lead".into(),
            colors: vidcut_core::model::TimelineSpace::Sdr,
            output_colors: None,
            resize_filter: Default::default(),
            output_lut: None,
            timeline_grade: None,
            fields: false,
            fonts: Vec::new(),
        }
    }

    #[test]
    fn skip_lead_feeds_track_insert_plugin_before_mark_in() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("track_preroll.wav");
        wav_impulses(&src, 2_000, &[100]);
        let spec = AudioPlugin::new(vidcut_core::model::PluginFormat::Clap, "test.echo", "Echo");
        let lane = vec![
            source_slice(&src, 2_000, Vec::new()),
            AudioPiece::Silence { samples: 92_000 },
        ];
        let strip = routed(TrackFormat::Stereo, vec![]);
        let mut mix = AudioMix::new(&[lane], RATE, 2, 0).bused(&[strip]);
        mix.strips[0].inserts.push(super::Inserted {
            settings: vidcut_core::model::Insert::Plugin(spec),
            rate: RATE,
            channels: 2,
            adc: true,
            run: Some(super::Fx::Plugin(Box::new(
                crate::plugins::HostedPlugin::test_echo(46_400, 0.5, 2),
            ))),
        });
        mix.skip_lead(&lead_plan(23)).unwrap();
        let out = mix.read(2_000).unwrap();
        assert_eq!(out[500 * 2], 0.25);
    }

    #[test]
    fn skip_lead_feeds_bus_insert_plugin_before_mark_in() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("bus_preroll.wav");
        wav_impulses(&src, 2_000, &[100]);
        let spec = AudioPlugin::new(vidcut_core::model::PluginFormat::Clap, "test.echo", "Echo");
        let lane = vec![
            source_slice(&src, 2_000, Vec::new()),
            AudioPiece::Silence { samples: 92_000 },
        ];
        let strip = routed(TrackFormat::Stereo, vec![0]);
        let buses = [bus(TrackFormat::Stereo, 0.0, false, vec![])];
        let mut mix = AudioMix::new(&[lane], RATE, 2, 0);
        mix.arrange(&[strip], &buses, 0);
        mix.buses[0].inserts.push(super::Inserted {
            settings: vidcut_core::model::Insert::Plugin(spec),
            rate: RATE,
            channels: 2,
            adc: true,
            run: Some(super::Fx::Plugin(Box::new(
                crate::plugins::HostedPlugin::test_echo(46_400, 0.5, 2),
            ))),
        });
        mix.skip_lead(&lead_plan(23)).unwrap();
        let out = mix.read(2_000).unwrap();
        assert_eq!(out[500 * 2], 0.25);
    }

    #[test]
    fn skip_lead_feeds_clip_plugin_spanning_mark_in() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("clip_preroll.wav");
        wav_impulses(&src, 48_000, &[100]);
        let spec = AudioPlugin::new(vidcut_core::model::PluginFormat::Clap, "test.echo", "Echo");
        let lane = vec![
            source_slice(&src, 48_000, vec![spec.clone()]),
            AudioPiece::Silence { samples: 4_000 },
        ];
        let mut mix = AudioMix::new(&[lane], RATE, 2, 0);
        mix.lanes[0].plugin_format = (RATE, 2);
        mix.lanes[0].plugins.push((
            spec,
            crate::plugins::HostedPlugin::test_echo(46_400, 0.5, 2),
        ));
        mix.skip_lead(&lead_plan(23)).unwrap();
        let out = mix.read(4_000).unwrap();
        assert_eq!(out[500 * 2], 0.25);
        assert!(out[2_000 * 2..4_000 * 2].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn nested_timeline_submix_renders_main_one_bus_mix_through_host_fader() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("nested_mix.wav");
        wav(&src, 2, 0.5);
        let piece = AudioPiece::Submix(Box::new(vidcut_core::render::Submix {
            audio: vec![vec![source_slice(&src, 4_000, Vec::new())]],
            strips: vec![routed(TrackFormat::Stereo, vec![1])],
            buses: vec![
                bus(TrackFormat::Stereo, 0.0, false, vec![]),
                bus(TrackFormat::Stereo, -6.0, false, vec![0]),
            ],
            ducking: Vec::new(),
            bus: 0,
            channels: 2,
            lead_samples: 0,
            start_sample: 0,
            samples: 4_000,
            gain_db: 0.0,
            silent: false,
            speed: 1.0,
            elastic_wave: Default::default(),
            opens: false,
            fade: None,
            edges: Vec::new().into(),
            keyed: None,
            isolation: None,
            pan: 0.0,
            pan_keyed: None,
            equalizer: None,
            leveler: None,
            compressor: None,
            noise_reduction: None,
            reverb: None,
            plugins: Vec::new().into(),
        }));
        let host_strip = Strip {
            gain_db: -6.0,
            ..routed(TrackFormat::Stereo, vec![0])
        };
        let host_buses = [bus(TrackFormat::Stereo, 0.0, false, vec![])];
        let mut mix = AudioMix::new(&[vec![piece]], RATE, 2, 0);
        mix.arrange(&[host_strip], &host_buses, 0);
        let out = mix.read(4_000).unwrap();
        let sample = out[2_000 * 2];
        assert!(
            (sample - 0.1255).abs() < 0.002,
            "expected ~0.1255 (-12 dB of 0.5), got {sample}"
        );
    }

    #[test]
    fn stereo_bus_send_to_mono_bus_gives_minus_3_db_per_channel_ignoring_pan() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("left_only.wav");
        wav_lr(&src, 0.5, 0.0);
        let strip = routed(TrackFormat::Stereo, vec![1]);
        let buses = [
            bus(TrackFormat::Mono, 0.0, false, vec![]),
            BusMix {
                id: "B2".into(),
                pan: 100.0,
                sends: vec![vidcut_core::render::StripSend {
                    bus: 0,
                    gain_db: 0.0,
                    pre: false,
                    pan: None,
                }],
                ..bus(TrackFormat::Stereo, 0.0, false, vec![])
            },
        ];
        let mut mix = AudioMix::new(&[vec![piece(&src)]], RATE, 1, 0);
        mix.arrange(&[strip], &buses, 0);
        let out = mix.read(1_000).unwrap();
        let got = (out[500] * 10_000.0).round() / 10_000.0;
        assert_eq!(got, 0.3536);
    }

    #[test]
    fn bus_send_pre_runs_after_dynamics_and_ignores_bus_fader_and_mute() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("tone.wav");
        wav(&src, 2, 0.5);
        let base = vidcut_core::dynamics::first();
        let dynamics = TrackDynamics {
            compressor: Compressor {
                on: true,
                threshold_db: -30.0,
                ratio: 4.0,
                ..base.compressor
            },
            ..base
        };
        let run = |pre: bool| {
            let strip = routed(TrackFormat::Stereo, vec![1]);
            let buses = [
                bus(TrackFormat::Stereo, 0.0, false, vec![]),
                BusMix {
                    id: "B2".into(),
                    dynamics: Some(dynamics.clone()),
                    sends: vec![vidcut_core::render::StripSend {
                        bus: 0,
                        gain_db: 0.0,
                        pre,
                        pan: None,
                    }],
                    ..bus(TrackFormat::Stereo, -12.0, true, vec![])
                },
            ];
            let mut mix = AudioMix::new(&[vec![piece(&src)]], RATE, 2, 0);
            mix.arrange(&[strip], &buses, 0);
            let out = mix.read(RATE as usize).unwrap();
            (out[out.len() - 1] * 10_000.0).round() / 10_000.0
        };
        assert_eq!(run(false), 0.0);
        assert_eq!(run(true), 0.0631);
    }

    #[test]
    fn vca_fader_and_mute_automation_modulate_tracks_and_buses_sample_accurately() {
        use vidcut_core::automation::{Curve, Ramp};
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("vca_auto.wav");
        wav(&src, 2, 0.5);
        let drop6 = -20.0 * 2.0f64.log10();
        let strip = Strip {
            vca_faders: vec![Curve {
                ramp: Ramp::Fader,
                points: vec![(0, 0.0), (1_000, 0.0), (1_001, drop6)],
            }],
            vca_mutes: vec![Curve {
                ramp: Ramp::Step,
                points: vec![(0, 0.0), (2_000, 1.0)],
            }],
            ..routed(TrackFormat::Stereo, vec![1])
        };
        let buses = [
            bus(TrackFormat::Stereo, 0.0, false, vec![]),
            BusMix {
                id: "B2".into(),
                vca_faders: vec![Curve {
                    ramp: Ramp::Fader,
                    points: vec![(0, drop6)],
                }],
                ..bus(TrackFormat::Stereo, 0.0, false, vec![0])
            },
        ];
        let mut mix = AudioMix::new(&[vec![piece(&src)]], RATE, 2, 0);
        mix.arrange(&[strip], &buses, 0);
        let out = mix.read(3_000).unwrap();
        let at = |s: usize| (out[s * 2] * 1_000.0).round() / 1_000.0;
        assert_eq!(at(500), 0.25);
        assert_eq!(at(1_500), 0.125);
        assert_eq!(at(2_500), 0.0);
    }

    #[test]
    fn bus_preview_db_overrides_fader_while_applying_vca_mute_and_clear_restores_curve() {
        use vidcut_core::automation::{Curve, Ramp};
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("bus_preview_vca.wav");
        wav(&src, 2, 0.5);
        let drop6 = -20.0 * 2.0f64.log10();
        let strip = routed(TrackFormat::Stereo, vec![1]);
        let buses = [
            bus(TrackFormat::Stereo, 0.0, false, vec![]),
            BusMix {
                id: "B2".into(),
                vca_faders: vec![Curve {
                    ramp: Ramp::Fader,
                    points: vec![(0, drop6)],
                }],
                vca_mutes: vec![Curve {
                    ramp: Ramp::Step,
                    points: vec![(0, 0.0), (1_000, 1.0), (2_000, 0.0)],
                }],
                ..bus(TrackFormat::Stereo, 0.0, false, vec![0])
            },
        ];
        let mut mix = AudioMix::new(&[vec![piece(&src)]], RATE, 2, 0);
        mix.arrange(&[strip], &buses, 0);
        mix.set_bus_db(1, 0.0).unwrap();
        let first = mix.read(2_000).unwrap();
        mix.clear_bus_db(1);
        let after = mix.read(1_000).unwrap();
        let at = |buf: &[f32], s: usize| (buf[s * 2] * 1_000.0).round() / 1_000.0;
        assert_eq!(at(&first, 500), 0.5);
        assert_eq!(at(&first, 1_500), 0.0);
        assert_eq!(at(&after, 500), 0.25);
    }

    #[test]
    fn nested_submix_continuation_skips_declick_while_hard_cut_declicks() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("submix_cont.wav");
        wav(&src, 2, 0.5);
        let seg = |start_sample: i64, opens: bool| {
            AudioPiece::Submix(Box::new(vidcut_core::render::Submix {
                audio: vec![vec![source_slice(&src, 8_000, Vec::new())]],
                strips: vec![routed(TrackFormat::Stereo, vec![0])],
                buses: vec![bus(TrackFormat::Stereo, 0.0, false, vec![])],
                ducking: Vec::new(),
                bus: 0,
                channels: 2,
                lead_samples: 0,
                start_sample,
                samples: 2_000,
                gain_db: 0.0,
                silent: false,
                speed: 1.0,
                elastic_wave: Default::default(),
                opens,
                fade: None,
                edges: Vec::new().into(),
                keyed: None,
                isolation: None,
                pan: 0.0,
                pan_keyed: None,
                equalizer: None,
                leveler: None,
                compressor: None,
                noise_reduction: None,
                reverb: None,
                plugins: Vec::new().into(),
            }))
        };
        let host_strip = routed(TrackFormat::Stereo, vec![0]);
        let host_buses = [bus(TrackFormat::Stereo, 0.0, false, vec![])];
        let mut cont = AudioMix::new(&[vec![seg(0, true), seg(2_000, false)]], RATE, 2, 1);
        cont.arrange(std::slice::from_ref(&host_strip), &host_buses, 0);
        let out = cont.read(4_000).unwrap();
        let r4 = |v: f32| (v * 10_000.0).round() / 10_000.0;
        assert_eq!((r4(out[1_999 * 2]), r4(out[2_000 * 2])), (0.5, 0.5));

        let mut cut = AudioMix::new(&[vec![seg(0, true), seg(2_000, true)]], RATE, 2, 1);
        cut.arrange(&[host_strip], &host_buses, 0);
        let cut_out = cut.read(4_000).unwrap();
        assert_eq!(
            (r4(cut_out[1_999 * 2]), r4(cut_out[2_000 * 2])),
            (0.0104, 0.0104)
        );
    }
}
