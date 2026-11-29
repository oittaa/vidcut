use std::path::{Path, PathBuf};
use std::sync::Arc;

use vidcut_core::dynamics::Dynamics;
use vidcut_core::equalizer::Filter;
use vidcut_core::leveler::Leveler;
use vidcut_core::model::{ClipCompressor, Equalizer, TrackDynamics, TrackEqualizer, TrackFormat};
use vidcut_core::render::{AudioPiece, Bus, Dip, Ducking, Fade, Heard, PanLaw, SidechainMix};

use super::ahead::Ahead;
use crate::denoise::Denoiser;
use crate::error::{Error, Result};
use crate::ffmpeg::{self, codec, ffi, format, frame, media};
use crate::isolate::Isolator;
use crate::stretch::Stretch;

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

fn downmix(speakers: &[u64], out: &ffi::AVChannelLayout) -> Option<Vec<Vec<f64>>> {
    let mask = speakers.iter().fold(0, |m, s| m | s);
    let outs = usize::try_from(out.nb_channels).ok()?;
    // SAFETY: both layouts are valid; the matrix has room for outs rows of `ins` values.
    unsafe {
        let mut layout: ffi::AVChannelLayout = std::mem::zeroed();
        if ffi::av_channel_layout_from_mask(&mut layout, mask) < 0 {
            return None;
        }
        let ins = usize::try_from(layout.nb_channels).ok()?;
        let mut m = vec![0.0f64; outs.max(1) * ins.max(1)];
        let ret = ffi::swr_build_matrix2(
            &layout,
            out,
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
            0.0,
            f64::from(i32::MAX),
            1.0,
            m.as_mut_ptr(),
            ins as isize,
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
                .map(|k| (0..outs).map(|o| m[o * ins + k]).collect())
                .collect(),
        )
    }
}

fn heard_matrix(heard: &Heard, ins: usize, out: &ffi::AVChannelLayout) -> Option<Vec<f64>> {
    let outs = usize::try_from(out.nb_channels).ok()?;
    let one = heard.channels.len() == 1;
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
    for (&ch, weights) in heard.channels.iter().zip(&columns) {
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
            let mut out_layout: ffi::AVChannelLayout = channel_layout(channels).into();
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
        channels: u16,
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
            channels,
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
            self.resampler = Some(Resampler::heard(f, self.rate, self.channels, &self.heard)?);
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

const BACK_SECS: f64 = 0.5;

struct Paced {
    speed: f64,
    stretch: Option<Stretch>,
    origin: f64,
    next: i64,
    bound: i64,
    made: Vec<f32>,
    cursor: usize,
    drop: usize,
}

impl Paced {
    fn new(
        speed: f64,
        origin: f64,
        (next, bound): (i64, i64),
        drop: usize,
        rate: u32,
        channels: u16,
    ) -> Self {
        let stretch =
            (speed.abs() != 1.0).then(|| Stretch::new(speed.abs(), rate, usize::from(channels)));
        Self {
            speed,
            stretch,
            origin,
            next,
            bound,
            made: Vec::new(),
            cursor: 0,
            drop,
        }
    }

    fn mapped(
        speed: f64,
        map: Vec<(f64, f64, f64)>,
        origin: f64,
        (next, bound): (i64, i64),
        drop: usize,
        rate: u32,
        channels: u16,
    ) -> Self {
        Self {
            speed,
            stretch: Some(Stretch::mapped(map, rate, usize::from(channels))),
            origin,
            next,
            bound,
            made: Vec::new(),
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
        let ch = usize::from(source.channels);
        let rate = source.rate;
        if self.speed == 0.0 {
            out.resize(out.len() + n * ch, 0.0);
            return Ok(());
        }
        let mut read = Vec::new();
        while (self.made.len() - self.cursor) / ch < n + self.drop {
            read.clear();
            let chunk = (rate / 10).max(1) as i64;
            if self.speed > 0.0 {
                let len = chunk.min(self.bound - self.next).max(0) as usize;
                source.read(len, &mut read)?;
                self.next += len as i64;
                read.resize(read.len().max(chunk as usize * ch), 0.0);
            } else {
                let from = (self.next - back_samples(rate)).max(self.bound).max(0);
                let len = (self.next - from) as usize;
                if len == 0 {
                    read.resize(chunk as usize * ch, 0.0);
                } else {
                    source.reposition(self.origin + from as f64 / f64::from(rate))?;
                    source.read(len, &mut read)?;
                    let frames: Vec<f32> = read.chunks_exact(ch).rev().flatten().copied().collect();
                    read = frames;
                    self.next = from;
                }
            }
            match self.stretch.as_mut() {
                Some(s) => {
                    for block in s.push(&read) {
                        self.made.extend_from_slice(&block.samples);
                    }
                }
                None => self.made.extend_from_slice(&read),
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

fn back_samples(rate: u32) -> i64 {
    (f64::from(rate) * BACK_SECS).round() as i64
}

struct Lane {
    pieces: Vec<AudioPiece>,
    piece: usize,
    pos: i64,
    started: bool,
    source: Option<SourceAudio>,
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
            unheard: None,
            dip: None,
            at: 0,
        }
    }

    fn start_piece(
        &mut self,
        path: &Path,
        stream: u32,
        heard: Heard,
        start: f64,
        rate: u32,
        channels: u16,
    ) -> Result<()> {
        let source = match self.source.take() {
            Some(mut s) if s.path == path && s.ordinal == stream && s.heard == heard => {
                s.reposition(start)?;
                s
            }
            _ => match self.ahead.take(self.piece) {
                Some(opened) => opened?,
                None => SourceAudio::open(path, stream, heard.clone(), start, rate, channels)?,
            },
        };
        self.source = Some(source);
        self.open_next(path, stream, &heard, rate, channels);
        Ok(())
    }

    fn open_next(
        &mut self,
        current: &Path,
        current_stream: u32,
        current_heard: &Heard,
        rate: u32,
        channels: u16,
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
                    Some((i, path.clone(), *stream, heard, *origin, *source_sample))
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
            SourceAudio::open(&path, stream, heard, start, rate, channels)
        });
    }

    fn seek(&mut self, sample: i64) {
        let mut left = sample.max(0);
        self.at = left;
        self.ahead.forget();
        self.started = false;
        for (i, piece) in self.pieces.iter().enumerate() {
            let n = piece.samples();
            if left < n {
                self.piece = i;
                self.pos = left;
                return;
            }
            left -= n;
        }
        self.piece = self.pieces.len();
        self.pos = 0;
    }

    fn mix_into(&mut self, out: &mut [f32], rate: u32, channels: u16) -> Result<()> {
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
                            || self.denoiser.is_some())
                        && *speed > 0.0
                        && before.is_some_and(|b| {
                            plays_on(b, &piece)
                                && isolation_of(b) == *isolation
                                && leveler_of(b) == leveler.as_deref().copied()
                                && noise_of(b) == noise_reduction.as_deref().copied()
                        });
                if take > 0 && self.pos == 0 && continues {
                    if let Some(paced) = self.paced.as_mut().filter(|_| !ramps) {
                        paced.bound = *source_sample + (len as f64 * speed).round() as i64;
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
                            Paced::new(*speed, *origin, (at, bound), drop, rate, channels)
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
                            Paced::mapped(*speed, map, *origin, (at, bound), drop, rate, channels)
                        };
                        let start = paced.start(rate);
                        self.paced = Some(paced);
                        start
                    };
                    let heard = heard.as_deref().cloned().unwrap_or_default();
                    self.start_piece(path, *stream, heard, start, rate, channels)?;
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
                self.scratch.clear();
                let source = self.source.as_mut().expect("open");
                let (isolator, paced) = (&mut self.isolator, &mut self.paced);
                let mut read = |n: usize, out: &mut Vec<f32>| -> Result<()> {
                    match (isolator.as_mut(), paced.as_mut()) {
                        (Some(iso), Some(paced)) => {
                            iso.read(n, out, |n, out| paced.read(source, n, out))
                        }
                        (Some(iso), None) => iso.read(n, out, |n, out| source.read(n, out)),
                        (None, Some(paced)) => paced.read(source, n, out),
                        (None, None) => source.read(n, out),
                    }
                };
                let denoiser = &mut self.denoiser;
                let mut clean = |n: usize, out: &mut Vec<f32>| -> Result<()> {
                    match denoiser.as_mut() {
                        Some(d) => d.read(n, out, &mut read),
                        None => read(n, out),
                    }
                };
                match self.leveler.as_mut() {
                    Some(leveler) => leveler.read(take, &mut self.scratch, clean)?,
                    None => clean(take, &mut self.scratch)?,
                }
                if let Some(filter) = self.filter.as_mut() {
                    filter.run(&mut self.scratch[..take * ch]);
                }
                if let Some((_, dynamics)) = self.dynamics.as_mut() {
                    dynamics.run(&mut self.scratch[..take * ch]);
                }
                let trim = if self.bused { 1.0 } else { self.trim };
                let gain = if *silent && self.trim == 1.0 {
                    0.0
                } else {
                    10f32.powf(*gain_db as f32 / 20.0) * trim
                };
                const PAN_STEP: usize = 64;
                let (track_pan, law) = (self.track_pan, self.track_law);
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
                    for f in edges {
                        g *= f.gain(p) as f32;
                    }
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
                        let side = match (block_sides, c) {
                            (Some((left, _)), 0) => left,
                            (Some((_, right)), 1) => right,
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
            }
        }
        Ok(())
    }
}

fn leveler_of(piece: &AudioPiece) -> Option<vidcut_core::model::DialogueLeveler> {
    match piece {
        AudioPiece::Source { leveler, .. } => leveler.as_deref().copied(),
        AudioPiece::Silence { .. } => None,
    }
}

fn noise_of(piece: &AudioPiece) -> Option<vidcut_core::model::NoiseReduction> {
    match piece {
        AudioPiece::Source {
            noise_reduction, ..
        } => noise_reduction.as_deref().copied(),
        AudioPiece::Silence { .. } => None,
    }
}

fn isolation_of(piece: &AudioPiece) -> Option<f64> {
    match piece {
        AudioPiece::Source { isolation, .. } => *isolation,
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

struct Mixed {
    lanes: Vec<usize>,
    into: Option<usize>,
    top: usize,
    leveler: Option<Leveler>,
    dynamics: Option<(TrackDynamics, Dynamics)>,
    key: Option<(SidechainMix, AudioMix)>,
    filter: Option<Filter<TrackEqualizer>>,
    pan: f64,
    law: PanLaw,
    channels: usize,
    gain: f32,
}

impl Mixed {
    fn of(bus: &Bus, rate: u32, channels: u16, declick: i64) -> Self {
        Self {
            lanes: bus.lanes.clone(),
            into: bus.into,
            top: 0,
            leveler: bus.leveler.map(|l| Leveler::track(l, rate, channels)),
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
            channels: usize::from(channels),
            gain: decibels(bus.gain_db),
        }
    }

    fn same(&self, bus: &Bus) -> bool {
        self.lanes == bus.lanes
            && self.into == bus.into
            && self.leveler.as_ref().map(Leveler::settings) == bus.leveler
            && self.dynamics.as_ref().map(|d| &d.0) == bus.dynamics.as_ref()
            && self.key.as_ref().map(|k| &k.0) == bus.key.as_ref()
            && self.filter.as_ref().map(Filter::settings) == bus.equalizer.as_ref()
    }

    fn seek_key(&mut self, sample: i64) {
        if let Some((_, key)) = self.key.as_mut() {
            key.seek(sample);
        }
    }

    fn restart_leveler(&mut self) {
        if let Some(leveler) = self.leveler.as_mut() {
            leveler.restart();
        }
    }

    fn clear(&mut self, rate: u32, channels: u16) {
        self.restart_leveler();
        if let Some((settings, dynamics)) = self.dynamics.as_mut() {
            *dynamics = Dynamics::track(settings, rate, channels);
        }
        if let Some(filter) = self.filter.as_mut() {
            filter.clear();
        }
    }

    fn process(&mut self, sum: &mut [f32], trim: f32) -> Result<()> {
        let key = match self.key.as_mut() {
            Some((_, key)) => Some(key.read(sum.len() / self.channels)?),
            None => None,
        };
        if let Some((_, dynamics)) = self.dynamics.as_mut() {
            dynamics.run_keyed(sum, key.as_deref());
        }
        if let Some(filter) = self.filter.as_mut() {
            filter.run(sum);
        }
        let (left, right) = self.law.track_gains(self.pan);
        if self.channels >= 2 && (left, right) != (1.0, 1.0) {
            for frame in sum.chunks_exact_mut(self.channels) {
                frame[0] *= left;
                frame[1] *= right;
            }
        }
        let gain = self.gain * trim;
        if gain != 1.0 {
            for s in sum.iter_mut() {
                *s *= gain;
            }
        }
        Ok(())
    }
}

struct Feed<'a> {
    lanes: &'a mut [Lane],
    buses: &'a mut [Mixed],
    bus_of: &'a [Option<usize>],
    trims: &'a [f32],
    rate: u32,
    channels: u16,
}

impl Feed<'_> {
    fn gather(&mut self, b: usize, n: usize, sum: &mut Vec<f32>) -> Result<()> {
        sum.clear();
        sum.resize(n * usize::from(self.channels), 0.0);
        for (lane, bus) in self.lanes.iter_mut().zip(self.bus_of) {
            if *bus == Some(b) {
                lane.mix_into(sum, self.rate, self.channels)?;
            }
        }
        for c in b + 1..self.buses.len() {
            if self.buses[c].into == Some(b) {
                let inner = self.pull(c, n)?;
                for (o, s) in sum.iter_mut().zip(&inner) {
                    *o += *s;
                }
            }
        }
        Ok(())
    }

    fn pull(&mut self, b: usize, n: usize) -> Result<Vec<f32>> {
        let mut sum = Vec::new();
        match self.buses[b].leveler.take() {
            Some(mut leveler) => {
                let read = leveler.read(n, &mut sum, |hop, part| self.gather(b, hop, part));
                self.buses[b].leveler = Some(leveler);
                read?;
            }
            None => self.gather(b, n, &mut sum)?,
        }
        let trim = if self.buses[b].top == b {
            self.trims[b]
        } else {
            1.0
        };
        self.buses[b].process(&mut sum, trim)?;
        Ok(sum)
    }
}

fn decibels(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

pub struct AudioMix {
    lanes: Vec<Lane>,
    buses: Vec<Mixed>,
    bus_of: Vec<Option<usize>>,
    rate: u32,
    channels: u16,
    gain: f32,
    declick: i64,
}

impl AudioMix {
    pub fn new(lanes: &[Vec<AudioPiece>], rate: u32, channels: u16, declick_ms: u32) -> Self {
        let declick = i64::from(rate) * i64::from(declick_ms) / 1000;
        Self::of(lanes, rate, channels, declick)
    }

    fn keyed(key: &SidechainMix, rate: u32, channels: u16, declick: i64) -> Self {
        Self::of(&key.audio, rate, channels, declick).bused(&key.buses)
    }

    fn of(lanes: &[Vec<AudioPiece>], rate: u32, channels: u16, declick: i64) -> Self {
        Self {
            lanes: lanes.iter().map(|l| Lane::new(l, declick)).collect(),
            buses: Vec::new(),
            bus_of: vec![None; lanes.len()],
            rate,
            channels,
            gain: 1.0,
            declick,
        }
    }

    pub fn ducked(mut self, ducking: &[Ducking]) -> Self {
        self.duck(ducking);
        self
    }

    pub fn bused(mut self, buses: &[Bus]) -> Self {
        self.bus(buses);
        self
    }

    fn bus(&mut self, buses: &[Bus]) {
        let mut old = std::mem::take(&mut self.buses);
        self.buses = buses
            .iter()
            .map(|b| match old.iter().position(|m| m.same(b)) {
                Some(i) => {
                    let mut kept = old.swap_remove(i);
                    kept.gain = decibels(b.gain_db);
                    kept.pan = b.pan;
                    kept.law = b.law;
                    kept
                }
                None => Mixed::of(b, self.rate, self.channels, self.declick),
            })
            .collect();
        for i in 0..self.buses.len() {
            self.buses[i].top = match self.buses[i].into {
                Some(up) if up < i => self.buses[up].top,
                _ => i,
            };
        }
        self.bus_of = vec![None; self.lanes.len()];
        for (i, bus) in self.buses.iter().enumerate() {
            for &lane in &bus.lanes {
                if let Some(slot) = self.bus_of.get_mut(lane) {
                    *slot = Some(i);
                }
            }
        }
        for (lane, bus) in self.lanes.iter_mut().zip(&self.bus_of) {
            lane.bused = bus.is_some();
            lane.track_pan = bus.map_or(0.0, |b| self.buses[b].pan);
            lane.track_law = bus.map_or(PanLaw::Stereo, |b| self.buses[b].law);
        }
    }

    fn clear_buses(&mut self) {
        for bus in &mut self.buses {
            bus.clear(self.rate, self.channels);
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

    pub fn seek(&mut self, sample: i64) {
        for lane in &mut self.lanes {
            lane.seek(sample);
        }
        for bus in &mut self.buses {
            bus.seek_key(sample);
        }
        self.clear_buses();
    }

    pub fn unheard(&mut self) -> Option<String> {
        self.lanes.iter_mut().find_map(|l| l.unheard.take())
    }

    pub fn replan(
        &mut self,
        lanes: &[Vec<AudioPiece>],
        ducking: &[Ducking],
        buses: &[Bus],
        sample: i64,
    ) {
        let declick = self.declick;
        let at = self.lanes.first().map(|l| l.at);
        let mut old: Vec<Option<SourceAudio>> =
            self.lanes.iter_mut().map(|l| l.source.take()).collect();
        self.lanes = lanes
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let mut lane = Lane::new(l, declick);
                lane.source = old.get_mut(i).and_then(Option::take);
                lane
            })
            .collect();
        self.duck(ducking);
        self.bus(buses);
        for lane in &mut self.lanes {
            lane.seek(sample);
        }
        for bus in &mut self.buses {
            bus.seek_key(sample);
        }
        if at != Some(sample) {
            self.clear_buses();
        }
        for bus in &mut self.buses {
            bus.restart_leveler();
        }
    }

    fn mix(&mut self, n: usize, mut peaks: Option<&mut [f32]>) -> Result<Vec<f32>> {
        let ch = usize::from(self.channels);
        let mut out = vec![0.0f32; n * ch];
        let mut lane_out = vec![0.0f32; if peaks.is_some() { n * ch } else { 0 }];
        for (i, lane) in self.lanes.iter_mut().enumerate() {
            if self.bus_of.get(i).copied().flatten().is_some() {
                continue;
            }
            match peaks.as_deref_mut() {
                None => lane.mix_into(&mut out, self.rate, self.channels)?,
                Some(peaks) => {
                    lane_out.fill(0.0);
                    lane.mix_into(&mut lane_out, self.rate, self.channels)?;
                    add_peaked(&lane_out, &mut out, &mut peaks[i * ch..(i + 1) * ch]);
                }
            }
        }
        let mut trims = vec![1.0f32; self.buses.len()];
        for (lane, bus) in self.lanes.iter().zip(&self.bus_of) {
            if let Some(b) = *bus {
                trims[self.buses[b].top] = lane.trim;
            }
        }
        let mut tops = vec![0.0f32; self.buses.len() * ch];
        let mut feed = Feed {
            lanes: &mut self.lanes,
            buses: &mut self.buses,
            bus_of: &self.bus_of,
            trims: &trims,
            rate: self.rate,
            channels: self.channels,
        };
        for b in 0..feed.buses.len() {
            if feed.buses[b].into.is_some_and(|up| up < b) {
                continue;
            }
            let sum = feed.pull(b, n)?;
            add_peaked(&sum, &mut out, &mut tops[b * ch..(b + 1) * ch]);
        }
        if let Some(peaks) = peaks {
            for bus in &self.buses {
                let top = &tops[bus.top * ch..(bus.top + 1) * ch];
                for &lane in &bus.lanes {
                    peaks[lane * ch..(lane + 1) * ch].copy_from_slice(top);
                }
            }
        }
        if self.gain != 1.0 {
            for s in &mut out {
                *s *= self.gain;
            }
        }
        Ok(out)
    }

    pub fn read_metered(&mut self, n: usize) -> Result<(Vec<f32>, Vec<f32>)> {
        let mut peaks = vec![0.0f32; self.lanes.len() * usize::from(self.channels)];
        let out = self.mix(n, Some(&mut peaks))?;
        Ok((out, peaks))
    }

    pub fn read(&mut self, n: usize) -> Result<Vec<f32>> {
        self.mix(n, None)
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

    use vidcut_core::model::{Compressor, TrackDynamics};
    use vidcut_core::render::{AudioPiece, Bus, PanLaw, SidechainMix};

    use super::{AudioMix, sample_format};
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
        let bus = Bus {
            lanes: vec![0],
            into: None,
            leveler: None,
            dynamics: Some(dynamics),
            key: Some(SidechainMix::of_lanes(vec![vec![piece(&key)]])),
            equalizer: None,
            pan: 0.0,
            law: PanLaw::Stereo,
            gain_db: 0.0,
        };
        let mut mix = AudioMix::new(&[vec![piece(&target)]], RATE, 2, 0).bused(&[bus]);
        let out = mix.read(RATE as usize).unwrap();
        let gain = 20.0 * f64::from(out[out.len() - 1] / 0.25).log10();
        assert_eq!((gain * 1000.0).round() / 1000.0, -17.985);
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
}
