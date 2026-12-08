use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use vidcut_core::analysis::{AudioLevels, Loudness, PictureStats, SoundEnvelope, SoundMatch};
use vidcut_core::loudness::Meter;
use vidcut_core::render::RenderPlan;

use crate::decode::{Decoder, decode_stream};
use crate::error::{Context, Error, Result};
use crate::export::audio::{AudioMix, Resampler, discard_others, loudness_weights};
use crate::ffmpeg::{self, codec, format, frame, media, software::scaling};

#[derive(Clone, Copy)]
pub(crate) enum Level {
    Peak,
    Rms,
}

#[derive(Default)]
struct Bucket {
    peak: f32,
    squares: f64,
    count: u32,
}

impl Bucket {
    fn add(&mut self, s: f32) {
        self.peak = self.peak.max(s.abs());
        self.squares += f64::from(s) * f64::from(s);
        self.count += 1;
    }

    fn value(&self, level: Level) -> f32 {
        match level {
            Level::Peak => self.peak,
            Level::Rms if self.count == 0 => 0.0,
            Level::Rms => (self.squares / f64::from(self.count)).sqrt() as f32,
        }
    }
}

pub fn audio_levels(path: &Path, ordinal: u32, per_second: u32) -> Result<AudioLevels> {
    let (per_second, start, series) = levels(path, ordinal, per_second, Level::Peak, false)?;
    Ok(AudioLevels {
        per_second,
        start,
        peaks: series.into_iter().next().unwrap_or_default(),
    })
}

pub fn sound_envelopes(path: &Path, ordinal: u32, per_second: u32) -> Result<Vec<SoundEnvelope>> {
    let (per_second, start, series) = levels(path, ordinal, per_second, Level::Rms, true)?;
    Ok(series
        .into_iter()
        .map(|rms| SoundEnvelope {
            per_second,
            start,
            rms,
        })
        .collect())
}

fn levels(
    path: &Path,
    ordinal: u32,
    per_second: u32,
    level: Level,
    split: bool,
) -> Result<(u32, f64, Vec<Vec<f32>>)> {
    levels_with(path, ordinal, per_second, level, split, |_, _, s| s)
}

pub(crate) fn levels_with<F>(
    path: &Path,
    ordinal: u32,
    per_second: u32,
    level: Level,
    split: bool,
    mut transform: F,
) -> Result<(u32, f64, Vec<Vec<f32>>)>
where
    F: FnMut(usize, u32, f32) -> f32,
{
    crate::cancel::stop()?;
    crate::init();
    let mut input = crate::decode::open_file(path)?;
    let stream = input
        .streams()
        .filter(|s| s.parameters().medium() == media::Type::Audio)
        .nth(ordinal as usize)
        .ok_or_else(|| Error::Invalid(format!("{}: no audio stream {ordinal}", path.display())))?;
    let (index, tb, start_pts) = (stream.index(), stream.time_base(), stream.start_time());
    let params = stream.parameters();
    let tick = f64::from(tb);
    discard_others(&input, index);
    let file_end = crate::decode::container_end(&input, start_pts, tick);
    let id = params.id();
    let mut decoder = crate::parts::decoder_opened(
        codec::context::Context::from_parameters(params).and_then(|mut c| {
            unsafe { (*c.as_mut_ptr()).pkt_timebase = tb.into() };
            c.decoder().audio()
        }),
        id,
        "audio",
    )?;
    let per_second = per_second.max(1);
    let mut resampler: Option<(Resampler, u32, usize)> = None;
    let mut samples = Vec::new();
    let mut values: Vec<Vec<f32>> = Vec::new();
    let mut current: Vec<Bucket> = Vec::new();
    let (mut n, mut filled) = (0u64, 0usize);
    let mut start: Option<f64> = None;
    let mut next_in: Option<f64> = None;
    let handle = |f: &frame::Audio| -> Result<()> {
        let t = f.timestamp().map(|t| t as f64 * tick);
        if start.is_none() {
            start = t;
        }
        if resampler.as_ref().is_none_or(|(r, _, _)| !r.matches(f)) {
            let channels = f.channels().max(1);
            resampler = Some((
                Resampler::new(f, f.rate(), channels)?,
                f.rate().max(1),
                usize::from(channels),
            ));
        }
        let (r, rate, channels) = resampler.as_mut().expect("set");
        let frame_end = t.map(|t| t + f.samples() as f64 / f64::from(*rate));
        if let (Some(t), Some(next)) = (t, std::mem::replace(&mut next_in, frame_end)) {
            let gap = crate::decode::audio_gap(next, t, file_end);
            if gap > 0.0 {
                n += (gap * f64::from(*rate)).round() as u64;
            }
        }
        samples.clear();
        r.convert(Some(f), &mut samples)?;
        for frame in samples.chunks_exact(*channels) {
            let bucket = (n * u64::from(per_second) / u64::from(*rate)) as usize;
            let width = if split { frame.len() } else { 1 };
            if current.len() < width {
                current.resize_with(width, Bucket::default);
                values.resize_with(width, || vec![0.0; filled]);
            }
            while filled < bucket {
                for (v, c) in values.iter_mut().zip(current.iter_mut()) {
                    v.push(c.value(level));
                    *c = Bucket::default();
                }
                filled += 1;
            }
            for (k, &s) in frame.iter().enumerate() {
                let v = transform(k, *rate, s);
                current[if split { k } else { 0 }].add(v);
            }
            n += 1;
        }
        Ok(())
    };
    decode_stream(
        &mut input,
        index,
        &mut decoder,
        &mut frame::Audio::empty(),
        handle,
    )?;
    if n > 0 {
        for (v, c) in values.iter_mut().zip(&current) {
            v.push(c.value(level));
        }
    }
    Ok((per_second, start.unwrap_or(0.0), values))
}

const MIN_COMMON_SECONDS: u32 = 5;
const SMEAR: usize = 4;

fn shape(envelope: &SoundEnvelope) -> Vec<f32> {
    let mut out: Vec<f32> = envelope
        .rms
        .iter()
        .map(|p| (1.0 + 1000.0 * p).ln())
        .collect();
    let mean = out.iter().sum::<f32>() / out.len().max(1) as f32;
    out.iter_mut().for_each(|v| *v -= mean);
    out
}

fn squares_so_far(values: &[f32]) -> Vec<f64> {
    let mut sum = 0.0;
    let mut out = Vec::with_capacity(values.len() + 1);
    out.push(0.0);
    for v in values {
        sum += f64::from(*v) * f64::from(*v);
        out.push(sum);
    }
    out
}

fn together(x: &[f32], y: &[f32]) -> Vec<Complex32> {
    let n = (x.len() + y.len()).next_power_of_two();
    let mut planner = FftPlanner::<f32>::new();
    let (forward, inverse) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(n));
    let spectrum = |values: &[f32]| {
        let mut buffer = vec![Complex32::new(0.0, 0.0); n];
        for (b, v) in buffer.iter_mut().zip(values) {
            b.re = *v;
        }
        forward.process(&mut buffer);
        buffer
    };
    let (mut a, b) = (spectrum(x), spectrum(y));
    for (p, q) in a.iter_mut().zip(&b) {
        *p *= q.conj() / n as f32;
    }
    inverse.process(&mut a);
    a
}

pub fn sound_match(a: &SoundEnvelope, b: &SoundEnvelope) -> Option<SoundMatch> {
    if a.per_second != b.per_second || a.per_second == 0 {
        return None;
    }
    let (x, y) = (shape(a), shape(b));
    if x.is_empty() || y.is_empty() {
        return None;
    }
    let (px, py) = (squares_so_far(&x), squares_so_far(&y));
    let least = (MIN_COMMON_SECONDS * a.per_second) as usize;
    let least = least.min(x.len()).min(y.len()).max(1);
    let sums = together(&x, &y);
    let n = sums.len() as i64;
    let (xl, yl) = (x.len() as i64, y.len() as i64);
    let scores: Vec<f32> = (-(yl - 1)..xl)
        .map(|lag| {
            let (x_from, y_from) = (lag.max(0), (-lag).max(0));
            let common = (xl - x_from).min(yl - y_from);
            let energy_x = px[(x_from + common) as usize] - px[x_from as usize];
            let energy_y = py[(y_from + common) as usize] - py[y_from as usize];
            let energy = (energy_x * energy_y).sqrt();
            if (common as usize) < least || energy <= 0.0 {
                return 0.0;
            }
            let sum = f64::from(sums[lag.rem_euclid(n) as usize].re);
            (sum / energy * (common as f64).sqrt()) as f32
        })
        .collect();
    let lean = |i: usize| -> f32 {
        let from = i.saturating_sub(SMEAR);
        let to = (i + SMEAR).min(scores.len() - 1);
        (from..=to)
            .map(|k| scores[k] * (SMEAR + 1 - k.abs_diff(i)) as f32)
            .sum()
    };
    let around = (0..scores.len()).max_by(|p, q| lean(*p).total_cmp(&lean(*q)))?;
    let near = around.saturating_sub(SMEAR)..=(around + SMEAR).min(scores.len() - 1);
    let at = near.max_by(|p, q| scores[*p].total_cmp(&scores[*q]))?;
    let score = scores[at];
    if score <= 0.0 {
        return None;
    }
    let lag = at as i64 - (yl - 1);
    let (x_from, y_from) = (lag.max(0) as usize, (-lag).max(0) as usize);
    let common = (x.len() - x_from).min(y.len() - y_from);
    Some(SoundMatch {
        shift: lag as f64 / f64::from(a.per_second) + a.start - b.start,
        score,
        level: shared_level(
            &a.rms[x_from..x_from + common],
            &b.rms[y_from..y_from + common],
        ),
        overlap: common as f64 / f64::from(a.per_second),
    })
}

fn shared_level(x: &[f32], y: &[f32]) -> f32 {
    let n = x.len().max(1) as f64;
    let power = |v: &f32| f64::from(*v) * f64::from(*v);
    let mean_x = x.iter().map(power).sum::<f64>() / n;
    let mean_y = y.iter().map(power).sum::<f64>() / n;
    let together = x
        .iter()
        .zip(y)
        .map(|(p, q)| (power(p) - mean_x) * (power(q) - mean_y))
        .sum::<f64>()
        / n;
    if together > 0.0 {
        (10.0 * together.log10()) as f32
    } else {
        f32::NEG_INFINITY
    }
}

pub(crate) const MEASURE: (u32, u32) = (96, 54);
pub(crate) const SEED: i64 = 2;

pub fn picture_stats(
    source: &crate::decode::Input,
    pictures: Option<u64>,
    gpu: Option<&crate::hw::GpuDecoder>,
) -> Result<PictureStats> {
    if gpu.is_some()
        && let Ok(Some(stats)) = stats_on(source, pictures, gpu)
    {
        return Ok(stats);
    }
    stats_on(source, pictures, None).map(Option::unwrap_or_default)
}

fn stats_on(
    source: &crate::decode::Input,
    pictures: Option<u64>,
    gpu: Option<&crate::hw::GpuDecoder>,
) -> Result<Option<PictureStats>> {
    crate::cancel::stop()?;
    if pictures == Some(0) {
        return Ok(Some(PictureStats::default()));
    }
    let path = source.path();
    let mut input = source.open()?;
    let stream = input
        .streams()
        .best(media::Type::Video)
        .ok_or_else(|| Error::Invalid(format!("{}: no video stream", path.display())))?;
    let (index, tb) = (stream.index(), stream.time_base());
    let tick = f64::from(tb);
    let rate = source.rate().map_or(0.0, f64::from);
    let mut ctx = codec::context::Context::from_parameters(stream.parameters())
        .ctx(|| "creating video decoder context".into())?;
    unsafe { (*ctx.as_mut_ptr()).pkt_timebase = tb.into() };
    ctx.set_threading(codec::threading::Config {
        kind: codec::threading::Type::Frame,
        count: crate::pool::threads_for(crate::decode::Reading::Stream),
    });
    let id = stream.parameters().id();
    let _turn = match gpu {
        Some(g) if crate::decode::gpu_takes(id, g, || crate::decode::h264_open_gop(source)) => None,
        Some(_) => return Ok(None),
        None => Some(crate::turns::cpu_analysis()?),
    };
    let mut decoder =
        match crate::decode::open_video(ctx, id, gpu, || crate::decode::h264_open_gop(source)) {
            Ok(decoder) => decoder,
            Err(Error::Ffmpeg {
                source: ffmpeg::Error::DecoderNotFound,
                ..
            }) => {
                return Err(Error::Missing(format!(
                    "this FFmpeg has no {} decoder",
                    id.name()
                )));
            }
            Err(e) => return Err(e),
        };
    discard_others(&input, index);
    let (to_measure, inbox) = std::sync::mpsc::sync_channel::<frame::Video>(4);
    let (mut told, mut refused) = (false, false);
    let job = crate::first::yields();
    let (decoded, stats) = std::thread::scope(|scope| {
        let measuring = std::thread::Builder::new()
            .name("vidcut-scenes".into())
            .spawn_scoped(scope, move || -> Result<PictureStats> {
                if job {
                    crate::first::as_job();
                }
                let mut m = Measuring::new(tick, rate);
                for f in inbox {
                    m.add(&f)?;
                }
                Ok(m.stats)
            })?;
        let handle = |decoded: &frame::Video| -> Result<()> {
            if !std::mem::replace(&mut told, true) {
                let on = crate::decode::decoded_on(decoded, gpu);
                crate::debug!("decoding", "{}: scene analysis on {on}", path.display());
                if gpu.is_some() && !crate::hw::on_gpu(decoded) {
                    refused = true;
                    return Err(Error::Invalid("decoded in memory".into()));
                }
            }
            to_measure
                .send(crate::export::video::frame_ref(decoded)?)
                .map_err(|_| Error::Invalid("measuring stopped".into()))
        };
        let decoded = match pictures {
            Some(n) => decode_pictures(&mut input, index, &mut decoder, n, handle),
            None => decode_stream(
                &mut input,
                index,
                &mut decoder,
                &mut frame::Video::empty(),
                handle,
            ),
        };
        drop(to_measure);
        Ok::<_, Error>((decoded, measuring.join().expect("measuring pictures")))
    })?;
    let stats = stats?;
    if gpu.is_some() && (refused || stats.pts.is_empty()) {
        return Ok(None);
    }
    decoded?;
    Ok(Some(stats))
}

pub(crate) fn small_luma(
    scaler: &mut Option<scaling::Context>,
    decoded: &frame::Video,
) -> Result<Vec<u8>> {
    let (w, h) = MEASURE;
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
            scaling::Context::get(
                decoded.format(),
                decoded.width(),
                decoded.height(),
                format::Pixel::YUV420P,
                w,
                h,
                scaling::Flags::AREA,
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

pub(crate) fn mafd(a: &[u8], b: &[u8]) -> f64 {
    let sad: u64 = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| u64::from(x.abs_diff(y)))
        .sum();
    sad as f64 * 100.0 / a.len() as f64 / 256.0
}

pub(crate) fn scene_score(mafd: f64, prev_mafd: f64) -> f32 {
    mafd.min((mafd - prev_mafd).abs()).clamp(0.0, 100.0) as f32
}

struct Measuring {
    tick: f64,
    rate: f64,
    scaler: Option<scaling::Context>,
    prev: Option<Vec<u8>>,
    prev_mafd: f64,
    stats: PictureStats,
}

impl Measuring {
    fn new(tick: f64, rate: f64) -> Self {
        Self {
            tick,
            rate,
            scaler: None,
            prev: None,
            prev_mafd: 0.0,
            stats: PictureStats::default(),
        }
    }

    fn add(&mut self, decoded: &frame::Video) -> Result<()> {
        let count = (MEASURE.0 * MEASURE.1) as usize;
        let luma = small_luma(&mut self.scaler, decoded)?;
        let full = decoded.color_range() == ffmpeg::color::Range::JPEG;
        let limit = if full { 25 } else { 16 + 22 };
        let black = luma.iter().filter(|&&y| y <= limit).count() as f32 / count as f32;
        let score = match &self.prev {
            Some(p) => {
                let mafd = mafd(p, &luma);
                let score = scene_score(mafd, self.prev_mafd);
                self.prev_mafd = mafd;
                score
            }
            None => 0.0,
        };
        let stats = &mut self.stats;
        let pts = decoded
            .timestamp()
            .map(|t| t as f64 * self.tick)
            .or_else(|| stats.pts.last().map(|p| p + 1.0 / self.rate.max(1.0)))
            .unwrap_or(0.0);
        stats.pts.push(pts);
        stats.score.push(score);
        stats.black.push(black);
        self.prev = Some(luma);
        Ok(())
    }
}

fn decode_pictures(
    input: &mut format::context::Input,
    index: usize,
    decoder: &mut impl Decoder,
    pictures: u64,
    mut each: impl FnMut(&frame::Video) -> Result<()>,
) -> Result<()> {
    let mut frame = frame::Video::empty();
    let mut damaged = 0u32;
    let mut got = 0u64;
    let mut eof = false;
    loop {
        if got >= pictures {
            return Ok(());
        }
        crate::first::wait()?;
        match decoder.receive_frame(&mut frame) {
            Ok(()) => {
                damaged = 0;
                each(&frame)?;
                got += 1;
                continue;
            }
            Err(ffmpeg::Error::InvalidData) if damaged < crate::decode::DAMAGED_IN_A_ROW => {
                damaged += 1;
                continue;
            }
            Err(ffmpeg::Error::Eof) => return Ok(()),
            Err(ffmpeg::Error::Other {
                errno: ffmpeg::util::error::EAGAIN,
            }) => {}
            Err(e) => {
                return Err(Error::Ffmpeg {
                    context: "decoding".into(),
                    source: e,
                });
            }
        }
        if eof || got >= pictures {
            return Ok(());
        }
        let mut packet = ffmpeg::Packet::empty();
        match packet.read(input) {
            Ok(()) if packet.stream() == index => {
                crate::decode::send_packet(decoder, &packet)?;
            }
            Ok(()) => continue,
            Err(ffmpeg::Error::Eof) => {
                decoder.send_eof().ctx(|| "flushing decoder".into())?;
                eof = true;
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

pub fn loudness(plan: &RenderPlan) -> Result<Loudness> {
    let tracks = [(plan.bus, plan.channels)];
    let mut each = tracks_loudness(plan, &tracks, crate::export::DECLICK_MS, None)?;
    Ok(each.swap_remove(0))
}

fn stopped(cancel: Option<&AtomicBool>) -> bool {
    crate::cancel::cancelled() || cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

pub fn tracks_loudness(
    plan: &RenderPlan,
    tracks: &[(usize, u16)],
    declick_ms: u32,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<Loudness>> {
    if stopped(cancel) {
        return Err(Error::Invalid(crate::export::CANCELLED.into()));
    }
    crate::init();
    let rate = plan.sample_rate;
    let total = plan.samples();
    let channels: Vec<u16> = tracks.iter().map(|t| t.1.max(1)).collect();
    let first = channels.first().copied().unwrap_or(1);
    let mut mix = AudioMix::planned(plan, rate, first, declick_ms);
    let more: Vec<(usize, u16)> = (tracks.iter().zip(&channels).skip(1))
        .map(|(t, &c)| (t.0, c))
        .collect();
    mix.add_tracks(&more);
    mix.skip_lead(plan)?;
    let mut meters: Vec<Meter> = (channels.iter())
        .map(|&c| Meter::new(rate, loudness_weights(c)))
        .collect();
    let mut done = 0i64;
    while done < total {
        if stopped(cancel) {
            return Err(Error::Invalid(crate::export::CANCELLED.into()));
        }
        let n = (total - done).min(4096) as usize;
        let sounds = mix.read_tracks(n)?;
        for ((meter, sound), &c) in meters.iter_mut().zip(&sounds).zip(&channels) {
            meter.push(&sound[..(n * usize::from(c)).min(sound.len())]);
        }
        done += n as i64;
    }
    Ok((meters.into_iter())
        .map(|mut m| {
            m.finish();
            m.loudness()
        })
        .collect())
}
