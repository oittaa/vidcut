pub(crate) mod bypass;
pub mod encode;
pub(crate) mod openexr;
pub mod plan;
#[cfg(feature = "dev-tools")]
pub use openexr::round_trip_still;
pub mod still;
pub mod subtitles;
mod tiff;
pub(crate) mod worker;

pub fn ensure_parent_dirs<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Result<()> {
    for dir in paths
        .into_iter()
        .filter_map(|p| p.parent().filter(|d| !d.as_os_str().is_empty()))
    {
        std::fs::create_dir_all(dir)
            .map_err(|e| Error::Invalid(format!("{}: {e}", dir.display())))?;
    }
    Ok(())
}

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};
use vidcut_project::export::notes::{
    AudioNote, Normalized, Note, Progress, SourceNote, Tried, VideoNote,
};

use serde::Serialize;
use vidcut_plan::render::{RenderPlan, Shown, VideoPiece, shown_metas};
use vidcut_project::export::color::{self, ColorChoice, PictureKind};
use vidcut_project::export::metadata::{self, Measured, MetadataChoice, PieceMeta};
use vidcut_project::export::{
    AlphaOut, AudioSettings, Container, DataBurnIn, EncoderChoice, ExportSettings, HdrMetadata,
    HdrMode, Numbering, Rounded, VideoSettings, validate,
};
use vidcut_project::model::{Grade, Hdr, MediaFile, SubtitleStyle};
use vidcut_project::time::Rational;
use vidcut_system::temp::Temp;

use encode::{AudioEncoder, Availability, Upload};
use subtitles::{BurnNote, StreamNote, SubtitleOut, Subtitles};
use vidcut_media::cancel::is_cancelled;
use vidcut_media::control::RenderControl;
use vidcut_media::decode::ffmpeg_rate;
use vidcut_media::error::{Context, Error, Result};
use vidcut_media::ffmpeg::{self, Rescale, encoder, ffi, format, frame};
use vidcut_media::sound::DECLICK_MS;
use vidcut_render::audio::AudioMix;
use vidcut_render::video::{self, Sizes, VideoFrames};
use worker::{Inbox, Worker};

fn tried(encoder: Option<&str>, e: &Error) -> Tried {
    Tried {
        encoder: encoder.map(String::from),
        error: e.to_string(),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub output: PathBuf,
    pub frames: i64,
    pub samples: i64,
    pub video_encoder: Option<String>,
    pub audio_encoder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passes: Option<u8>,
    pub gpu_frames: i64,
    pub gpu_decoded: i64,
    pub seconds: f64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub loudness: Vec<Option<Normalized>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub widened: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<ColorChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<MetadataChoice>,
    pub copies: vidcut_project::export::Copied,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub through_memory: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tried: Vec<Tried>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceNote>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subtitle_streams: Vec<StreamNote>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub burned_in: Option<BurnNote>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rounded: Option<Rounded>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bypass: Option<BypassNote>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BypassNote {
    pub frames: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<bypass::Refused>,
}

pub fn bypass_plan(
    plan: &RenderPlan,
    settings: &ExportSettings,
    available: &Availability,
    subs: &Subtitles,
) -> Option<BypassNote> {
    let v = settings.video.as_ref().filter(|v| v.bypass_reencode)?;
    let mut enc = encode::resolve_video(v, available).ok()?;
    enc.output_space = plan.output_space(enc.hdr);
    let id = encoder::find_by_name(&enc.name)?.id();
    let timeline = (plan.width, plan.height);
    let sizes = (v.drawn_size(timeline), v.written_size(timeline));
    let cues = subs.burn.as_ref().map_or(&[][..], |t| t.cues.as_slice());
    let (copying, note) = plan_copies(plan, v, &enc, id, sizes, cues);
    note.map(|n| BypassNote {
        frames: copying.as_ref().map_or(0, bypass::Copying::reach),
        ..n
    })
}

pub(crate) fn probed_metadata<'a>(
    fps: Rational,
    v: &'a VideoSettings,
    decoder: Option<&'a vidcut_media::hw::GpuDecoder>,
    control: &'a RenderControl,
) -> impl FnMut(&VideoPiece) -> PieceMeta + 'a {
    let mut probe = probed_files(decoder);
    let lights = vidcut_render::light::Lights::default();
    move |piece| {
        let mut m = probe(piece);
        m.measured = measured_light(&lights, piece, fps, v, &m, true, decoder, Some(control));
        m
    }
}

fn writes_light(v: &VideoSettings) -> bool {
    v.hdr.transfer() == Some(Hdr::Pq)
        && v.hdr_metadata != HdrMetadata::None
        && v.image_bits().is_none()
}

pub(crate) fn needs_output_light(plan: &RenderPlan, v: &VideoSettings) -> bool {
    plan.changes_light()
        && writes_light(v)
        && v.max_cll.as_deref().is_none_or(|s| s == metadata::MEASURE)
}

fn needs_light(v: &VideoSettings, m: &PieceMeta) -> bool {
    if !writes_light(v) {
        return false;
    }
    match v.max_cll.as_deref() {
        Some(metadata::MEASURE) => true,
        Some(_) => false,
        None => match m.hdr {
            Some(Hdr::Pq) => m.light.is_none(),
            Some(Hdr::Hlg) => true,
            None => false,
        },
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn measured_light(
    lights: &vidcut_render::light::Lights,
    piece: &VideoPiece,
    fps: Rational,
    v: &VideoSettings,
    m: &PieceMeta,
    measure_now: bool,
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
    control: Option<&RenderControl>,
) -> Measured {
    if !needs_light(v, m) {
        return Measured::No;
    }
    match lights.piece_level(
        piece,
        (fps, vidcut_render::piece_stamp(piece)),
        measure_now,
        decoder,
        control,
        &mut |_| {},
    ) {
        Ok(Some(l)) => Measured::Known(l),
        Ok(None) if !measure_now => Measured::Pending,
        Err(e) if is_cancelled(&e) => Measured::No,
        Ok(None) | Err(_) => Measured::Failed,
    }
}

pub(crate) fn makes_hdr10plus(v: &VideoSettings, m: &PieceMeta) -> bool {
    v.hdr.transfer() == Some(Hdr::Pq) && v.hdr_metadata.hdr10plus() && !m.hdr10plus
}

pub(crate) fn probed_files(
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
) -> impl FnMut(&VideoPiece) -> PieceMeta + '_ {
    let mut known: std::collections::HashMap<MediaFile, PieceMeta> = Default::default();
    move |piece| {
        let VideoPiece::Source { path, .. } = piece else {
            return PieceMeta::default();
        };
        *known.entry(path.clone()).or_insert_with(|| {
            vidcut_media::probe::probe(path, decoder)
                .ok()
                .and_then(|i| i.video)
                .map_or(PieceMeta::default(), |v| PieceMeta {
                    hdr: match v.transfer.as_str() {
                        "smpte2084" => Some(vidcut_project::model::Hdr::Pq),
                        "arib-std-b67" => Some(vidcut_project::model::Hdr::Hlg),
                        _ => None,
                    },
                    mastering: v.hdr.mastering,
                    light: v.hdr.light,
                    hdr10plus: v.hdr.hdr10plus,
                    dolby_vision: v.hdr.dolby_vision,
                    measured: Measured::No,
                })
        })
    }
}

pub(crate) fn choose_metadata(
    plan: &RenderPlan,
    settings: &ExportSettings,
    mut meta: impl FnMut(&VideoPiece) -> PieceMeta,
) -> Option<MetadataChoice> {
    let v = settings.video.as_ref()?;
    if v.hdr_values == vidcut_project::export::HdrValues::Manual {
        return Some(metadata::choose_manual(v));
    }
    if plan.changes_light() {
        return Some(metadata::choose_graded(v));
    }
    let sdr = plan.colors.is_sdr_range();
    Some(metadata::choose(
        v,
        || {
            shown_metas(&plan.video, |piece| match sdr {
                true => PieceMeta::default(),
                false => meta(piece),
            })
        },
        encode::writes_dolby_vision(v),
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShotHdr10Plus {
    pub start: i64,
    pub end: i64,
    pub t35: Vec<u8>,
}

fn shot_ranges_from_plan(video: &[VideoPiece]) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    let mut at = 0i64;
    for piece in video {
        let n = piece.frames();
        if n > 0 {
            out.push((at, at + n));
            at += n;
        }
    }
    out
}

fn shot_t35(shots: &[ShotHdr10Plus], j: i64) -> Option<Vec<u8>> {
    let idx = shots.partition_point(|s| s.end <= j);
    shots
        .get(idx)
        .filter(|s| j >= s.start && j < s.end)
        .map(|s| s.t35.clone())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn output_hdr10plus_shots(
    plan: &RenderPlan,
    settings: &ExportSettings,
    shots: &[(i64, i64)],
    available: &Availability,
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
    subs: &Subtitles,
    control: &RenderControl,
    caches: &vidcut_render::Caches,
    progress: &mut dyn FnMut(f64),
) -> Result<Vec<ShotHdr10Plus>> {
    let Some(v) = settings.video.as_ref() else {
        return Ok(Vec::new());
    };
    let ranges: Vec<(i64, i64)> = shots
        .iter()
        .filter_map(|&(a, b)| {
            let s = a.clamp(0, plan.frames);
            let e = b.clamp(0, plan.frames);
            (e > s).then_some((s, e))
        })
        .collect();
    if ranges.is_empty() {
        return Ok(Vec::new());
    }
    let Ok(mut enc) = encode::resolve_video(v, available) else {
        return Ok(Vec::new());
    };
    enc.output_space = plan.output_space(enc.hdr);
    enc.dynamic = Default::default();
    let timeline = (plan.width, plan.height);
    let sizes = (v.drawn_size(timeline), v.written_size(timeline));
    let mut frames = frames_of(plan, &enc, enc.pixel, sizes, burned(subs), decoder, caches)?
        .writing_alpha(v.alpha.then_some(v.alpha_mode));
    let mut painter = frames.take_painter()?;
    let total = plan.frames;
    let ranges_for_worker = ranges.clone();
    let ranks = caches.light_ranks().clone();
    let mut drawing = Worker::spawn_named(
        "vidcut-draw",
        worker::DRAW_AHEAD,
        move |mut ready: Inbox<(i64, video::Ready)>| {
            vidcut_render::light::made_shots_with(&ranks, &ranges_for_worker, |give| {
                while let Some((j, item)) = ready.recv()? {
                    let (mut f, _) = painter.draw(item)?;
                    vidcut_render::screen::filled(&mut f)?;
                    if !give((j, f)) {
                        return Ok(false);
                    }
                }
                Ok(true)
            })
        },
    )?;
    let made = (|| -> Result<()> {
        for j in 0..total {
            control.wait_if_paused()?;
            let ready = frames.next_ready()?.ok_or_else(|| {
                Error::Invalid("plan has fewer video frames than expected".into())
            })?;
            drawing.send((j, ready))?;
            progress((j + 1) as f64 / total as f64);
        }
        Ok(())
    })();
    let measured = match made {
        Ok(()) => drawing.finish()?,
        Err(e) => return Err(drawing.abandon(e)),
    };
    Ok(ranges
        .into_iter()
        .zip(measured)
        .map(|((start, end), h)| ShotHdr10Plus {
            start,
            end,
            t35: h.t35(),
        })
        .collect())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn output_light(
    plan: &RenderPlan,
    settings: &ExportSettings,
    available: &Availability,
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
    subs: &Subtitles,
    control: &RenderControl,
    caches: &vidcut_render::Caches,
    progress: &mut dyn FnMut(f64),
) -> Result<Option<vidcut_project::model::LightLevel>> {
    let Some(v) = settings.video.as_ref() else {
        return Ok(None);
    };
    let Ok(mut enc) = encode::resolve_video(v, available) else {
        return Ok(None);
    };
    enc.output_space = plan.output_space(enc.hdr);
    let timeline = (plan.width, plan.height);
    let sizes = (v.drawn_size(timeline), v.written_size(timeline));
    let mut frames = frames_of(plan, &enc, enc.pixel, sizes, burned(subs), decoder, caches)?
        .writing_alpha(v.alpha.then_some(v.alpha_mode));
    let mut painter = frames.take_painter()?;
    let total = plan.frames;
    let ranks = caches.light_ranks().clone();
    let mut drawing = Worker::spawn_named(
        "vidcut-draw",
        worker::DRAW_AHEAD,
        move |mut ready: Inbox<video::Ready>| {
            vidcut_render::light::made_level_with(&ranks, |give| {
                while let Some(item) = ready.recv()? {
                    let (mut f, _) = painter.draw(item)?;
                    vidcut_render::screen::filled(&mut f)?;
                    if !give(f) {
                        return Ok(false);
                    }
                }
                Ok(true)
            })
        },
    )?;
    let made = (|| -> Result<()> {
        for j in 0..total {
            control.wait_if_paused()?;
            let ready = frames.next_ready()?.ok_or_else(|| {
                Error::Invalid("plan has fewer video frames than expected".into())
            })?;
            drawing.send(ready)?;
            progress((j + 1) as f64 / total as f64);
        }
        Ok(())
    })();
    match made {
        Ok(()) => drawing.finish(),
        Err(e) => Err(drawing.abandon(e)),
    }
}

fn frames_of(
    plan: &RenderPlan,
    enc: &encode::VideoEncoder,
    pixel: format::Pixel,
    (drawn, written): ((u32, u32), (u32, u32)),
    burn: (Vec<subtitles::Cue>, SubtitleStyle),
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
    caches: &vidcut_render::Caches,
) -> Result<VideoFrames> {
    let frames = VideoFrames::new(
        &plan.video,
        plan.fps,
        Sizes {
            drawn,
            timeline: (plan.width, plan.height),
        },
        pixel,
        enc.output_space,
    )
    .with_caches(caches.clone())
    .written_at(written)
    .with_resize_filter(plan.resize_filter)
    .with_fonts(&caches.font_set(&plan.fonts))
    .with_timeline(plan.colors)
    .with_output_lut(plan.output_lut.as_deref())?
    .with_timeline_grade(plan.timeline_grade.as_ref())
    .with_fields(plan.fields)
    .grading_from(plan.range.0)
    .with_dynamic(enc.dynamic)
    .with_burn(burn.0, burn.1);
    Ok(match decoder {
        Some(d) => frames.decode_on(d.clone()),
        None => frames,
    })
}

fn burned(subs: &Subtitles) -> (Vec<subtitles::Cue>, SubtitleStyle) {
    subs.burn
        .as_ref()
        .map(|t| (t.cues.clone(), t.style.clone()))
        .unwrap_or_default()
}

pub(crate) fn probed_kinds(
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
) -> impl FnMut(&VideoPiece) -> PictureKind + '_ {
    let mut known: std::collections::HashMap<MediaFile, PictureKind> = Default::default();
    move |piece| {
        let VideoPiece::Source { path, .. } = piece else {
            return PictureKind::default();
        };
        *known.entry(path.clone()).or_insert_with(|| {
            vidcut_media::probe::probe(path, decoder)
                .ok()
                .and_then(|i| i.video)
                .map_or(PictureKind::default(), |v| PictureKind {
                    hdr: match v.transfer.as_str() {
                        "smpte2084" => Some(vidcut_project::model::Hdr::Pq),
                        "arib-std-b67" => Some(vidcut_project::model::Hdr::Hlg),
                        _ => None,
                    },
                    depth: vidcut_media::probe::pixel_depth(&v.pix_fmt),
                })
        })
    }
}

pub(crate) fn choose_color(
    plan: &RenderPlan,
    settings: &ExportSettings,
    available: &Availability,
    kind: impl FnMut(&VideoPiece) -> PictureKind,
) -> Option<ColorChoice> {
    let v = settings.video.as_ref()?;
    let share = vidcut_plan::render::picture_share(&plan.video, kind);
    Some(color::choose_output(
        v,
        &share,
        encode::abilities(v, available),
        plan.colors,
        plan.output_colors,
    ))
}

const TRUE_PEAK_CEILING: f64 = -1.0;

fn loudness_gain(measured: &vidcut_project::analysis::Loudness, target: f64) -> f64 {
    if !measured.integrated.is_finite() {
        return 0.0;
    }
    let gain = target - measured.integrated;
    if measured.true_peak.is_finite() {
        gain.min(TRUE_PEAK_CEILING - measured.true_peak)
    } else {
        gain
    }
}

fn track_loudness(
    target: Option<f64>,
    normalize: bool,
    measured: Option<&vidcut_project::analysis::Loudness>,
) -> Option<Normalized> {
    let (target, measured) = target.filter(|_| normalize).zip(measured)?;
    let gain = loudness_gain(measured, target);
    let finite = |v: f64| v.is_finite().then_some(v);
    Some(Normalized {
        measured: finite(measured.integrated),
        gain_db: gain,
        loudness: finite(measured.integrated + gain),
        true_peak: finite(measured.true_peak + gain),
    })
}

pub(crate) fn gpu_pixel(enc: &encode::VideoEncoder) -> format::Pixel {
    if enc.pixel == format::Pixel::P010LE {
        format::Pixel::P010LE
    } else {
        format::Pixel::NV12
    }
}

pub(crate) fn gpu_output(
    enc: &encode::VideoEncoder,
    w: u32,
    h: u32,
) -> Option<(
    vidcut_media::cuda::CudaDevice,
    vidcut_media::cuda::CudaFrames,
)> {
    if enc.kind != EncoderChoice::Nvenc {
        return None;
    }
    let device = vidcut_media::cuda::CudaDevice::open()
        .and_then(|d| d.with_own_stream(vidcut_media::cuda::share::Waits::Never))
        .ok()?;
    let frames = vidcut_media::cuda::CudaFrames::new(&device, gpu_pixel(enc), w, h).ok()?;
    Some((device, frames))
}

pub fn run(
    plan: &RenderPlan,
    settings: &ExportSettings,
    output: &Path,
    available: &Availability,
    control: &RenderControl,
    progress: &mut dyn FnMut(Progress),
) -> Result<Report> {
    vidcut_media::init();
    let none = Subtitles::default();
    let caches = vidcut_render::Caches::default();
    let (settings, color, metadata, shots) =
        chosen_colors(plan, settings, available, &none, control, &caches, progress)?;
    if color.is_some() || metadata.is_some() {
        vidcut_media::progress::note(Note::Color {
            color: color.clone(),
            metadata: metadata.clone(),
        });
    }
    let ran = run_controlled(
        plan,
        &settings,
        output,
        Numbering {
            first: plan.range.0,
            record: plan.range.0,
            drop_frame: false,
            timecode: true,
            separator: "",
            suffix: String::new(),
        },
        shots.as_deref(),
        &[],
        &[],
        available,
        None,
        &none,
        control,
        None,
        &vidcut_render::ScanConfig::default(),
        &caches,
        progress,
    )?;
    let Ran::Done(mut reports) = ran else {
        return Err(Error::Invalid("the export went back".into()));
    };
    Ok(Report {
        color,
        metadata,
        ..reports.remove(0)
    })
}

#[derive(Debug, Clone)]
pub struct More {
    pub settings: ExportSettings,
    pub output: PathBuf,
    pub numbering: Numbering,
    pub data_burn_in: DataBurnIn,
    pub hdr10plus_shots: Option<Vec<ShotHdr10Plus>>,
}

type Chosen = (
    ExportSettings,
    Option<ColorChoice>,
    Option<MetadataChoice>,
    Option<Vec<ShotHdr10Plus>>,
);

#[allow(clippy::too_many_arguments)]
fn chosen_colors(
    plan: &RenderPlan,
    settings: &ExportSettings,
    available: &Availability,
    subtitles: &Subtitles,
    control: &RenderControl,
    caches: &vidcut_render::Caches,
    progress: &mut dyn FnMut(Progress),
) -> Result<Chosen> {
    let mut settings = settings.clone();
    let mut chosen = None;
    if let Some(v) = settings.video.as_mut()
        && (v.hdr == HdrMode::Auto || v.bit_depth.is_none())
    {
        let c = choose_color(plan, &settings, available, probed_kinds(None))
            .expect("the settings have video");
        c.apply(settings.video.as_mut().expect("checked"));
        chosen = Some(c);
    }
    let mut metadata_chosen = None;
    let mut shots = None;
    if settings
        .video
        .as_ref()
        .is_some_and(|v| v.hdr_metadata == HdrMetadata::Auto)
    {
        let v = settings.video.clone().expect("checked");
        let probed = probed_metadata(plan.fps, &v, None, control);
        let mut c = choose_metadata(plan, &settings, probed).expect("the settings have video");
        c.apply(settings.video.as_mut().expect("checked"));
        if needs_output_light(plan, settings.video.as_ref().expect("checked")) {
            let clock = Instant::now();
            let light = output_light(
                plan,
                &settings,
                available,
                None,
                subtitles,
                control,
                caches,
                &mut |share| progress(Progress::measuring(share, clock.elapsed())),
            )?;
            c.measured(light);
            c.apply(settings.video.as_mut().expect("checked"));
        }
        if c.values == vidcut_project::export::HdrValues::Manual && c.mode.hdr10plus() {
            let clock = Instant::now();
            let ranges = shot_ranges_from_plan(&plan.video);
            shots = Some(output_hdr10plus_shots(
                plan,
                &settings,
                &ranges,
                available,
                None,
                subtitles,
                control,
                caches,
                &mut |share| progress(Progress::measuring(share, clock.elapsed())),
            )?);
        }
        metadata_chosen = Some(c);
    }
    Ok((settings, chosen, metadata_chosen, shots))
}

pub enum Ran {
    Done(Vec<Report>),
    Rewound(Box<Unfinished>),
}

pub struct Unfinished {
    part: Temp,
    frames: Frames,
    written: i64,
    target: i64,
    started: Instant,
}

impl Unfinished {
    pub fn keep_all(&mut self) {
        self.target = self.written;
    }
}

struct Frames {
    shown: Shown,
    video: Option<VideoSettings>,
    burned: (Vec<subtitles::Cue>, SubtitleStyle),
    hdr10plus_shots: Option<Vec<ShotHdr10Plus>>,
}

impl Frames {
    fn same(&self, other: &Self) -> i64 {
        if self.video != other.video {
            return 0;
        }
        let cues = same_cues(&self.burned, &other.burned);
        let shots = match (&self.hdr10plus_shots, &other.hdr10plus_shots) {
            (Some(a), Some(b)) => (a.iter().zip(b).find(|(a, b)| a != b))
                .map_or(i64::MAX, |(a, b)| a.start.min(b.start)),
            (None, None) => i64::MAX,
            _ => 0,
        };
        self.shown.same_frames(&other.shown).min(cues).min(shots)
    }
}

fn same_cues(
    (a, a_style): &(Vec<subtitles::Cue>, SubtitleStyle),
    (b, b_style): &(Vec<subtitles::Cue>, SubtitleStyle),
) -> i64 {
    let same = match a_style == b_style {
        true => a.iter().zip(b).take_while(|(a, b)| a == b).count(),
        false => 0,
    };
    let changed = a[same..].iter().chain(&b[same..]);
    changed.map(|c| c.start).min().unwrap_or(i64::MAX)
}

#[allow(clippy::too_many_arguments)]
pub fn run_controlled(
    plan: &RenderPlan,
    settings: &ExportSettings,
    output: &Path,
    numbering: Numbering,
    hdr10plus_shots: Option<&[ShotHdr10Plus]>,
    more: &[More],
    measured_loudness: &[vidcut_project::analysis::Loudness],
    available: &Availability,
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
    subtitles: &Subtitles,
    control: &RenderControl,
    unfinished: Option<Box<Unfinished>>,
    plugins: &vidcut_render::ScanConfig,
    caches: &vidcut_render::Caches,
    progress: &mut dyn FnMut(Progress),
) -> Result<Ran> {
    vidcut_media::init();
    vidcut_media::card::retry_lost();
    validate(settings).map_err(|e| Error::Invalid(e.message))?;
    for m in more {
        validate(&m.settings).map_err(|e| Error::Invalid(e.message))?;
    }
    if !more.is_empty() && settings.video.as_ref().is_none_or(|v| v.bypass_reencode) {
        return Err(Error::Invalid(
            "more outputs need the video of the first output, without bypass_reencode".into(),
        ));
    }
    let started = unfinished.as_ref().map_or_else(
        || {
            control.reset_paused();
            Instant::now()
        },
        |u| u.started,
    );
    let mut plan = std::borrow::Cow::Borrowed(plan);
    if (settings.video.as_ref()).is_some_and(|v| v.force_debayer_highest_quality) {
        plan.to_mut().force_highest_raw_quality();
    }
    let frames = Frames {
        shown: Shown::of(&plan, &vidcut_media::files::lut_stamp),
        video: settings.video.clone(),
        burned: burned(subtitles),
        hdr10plus_shots: hdr10plus_shots.map(<[ShotHdr10Plus]>::to_vec),
    };
    let kept = match unfinished {
        Some(u) => {
            let most = u.target.min(u.written).min(plan.frames - 1);
            let most = most.min(u.frames.same(&frames));
            Kept::of(u, most, plan.fps)?
        }
        None => None,
    };
    let copies = Arc::new(vidcut_media::copies::Copies::default());
    let _counting = vidcut_media::copies::Guard::set(copies.clone());
    control.wait_if_paused()?;
    let (part, file) = vidcut_system::temp::file(output)?;
    drop(file);
    let mut parts = Vec::new();
    for m in more {
        let (part, file) = vidcut_system::temp::file(&m.output)?;
        drop(file);
        parts.push(part);
    }
    let targets: Vec<Target> = more
        .iter()
        .zip(&parts)
        .map(|(m, part)| Target {
            settings: &m.settings,
            part: part.path(),
            output: &m.output,
            numbering: &m.numbering,
            data_burn_in: m.data_burn_in,
            hdr10plus_shots: m.hdr10plus_shots.as_deref(),
        })
        .collect();
    let first = Target {
        settings,
        part: part.path(),
        output,
        numbering: &numbering,
        data_burn_in: DataBurnIn::SameAsProject,
        hdr10plus_shots,
    };
    let outcome = encode(
        &plan,
        first,
        &targets,
        measured_loudness,
        available,
        decoder,
        subtitles,
        control,
        kept,
        started,
        plugins,
        caches,
        &mut paced(settings.render_speed, control, progress),
    )?;
    match outcome {
        Outcome::Done(mut reports) => {
            if !settings.container.image_sequence() {
                part.keep(output)?;
            }
            for (part, m) in parts.into_iter().zip(more) {
                if !m.settings.container.image_sequence() {
                    part.keep(&m.output)?;
                }
            }
            let counted = copies.counted();
            for r in &mut reports {
                r.copies = counted;
            }
            Ok(Ran::Done(reports))
        }
        Outcome::Rewound {
            target,
            written,
            kept,
        } => Ok(Ran::Rewound(match kept {
            Some(mut from) => {
                from.target = target;
                from
            }
            None => Box::new(Unfinished {
                part,
                frames,
                written,
                target,
                started,
            }),
        })),
    }
}

struct FrameFiles {
    dir: vidcut_system::temp::Temp,
    settings: ExportSettings,
    output: PathBuf,
    numbering: Numbering,
    fps: Rational,
    written: i64,
    associated: bool,
    exr: Option<openexr::Writer>,
    tiff_deflate: Option<tiff::Writer>,
}

const TIFF_EXTRA_SAMPLES: u16 = 338;
const TIFF_SHORT: u16 = 3;
const TIFF_ASSOCIATED_ALPHA: u16 = 1;

fn tiff_extra_samples(data: &[u8]) -> Option<usize> {
    if !data.starts_with(b"II*\0") {
        return None;
    }
    let short = |at: usize| Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?));
    let long = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
    let ifd = usize::try_from(long(4)?).ok()?;
    (0..usize::from(short(ifd)?))
        .map(|i| ifd + 2 + i * 12)
        .find_map(|entry| {
            let found = short(entry)? == TIFF_EXTRA_SAMPLES
                && short(entry + 2)? == TIFF_SHORT
                && long(entry + 4)? == 1;
            found.then_some(entry + 8)
        })
}

impl FrameFiles {
    fn new(
        settings: &ExportSettings,
        output: &Path,
        numbering: Numbering,
        fps: Rational,
        size: (u32, u32),
    ) -> Result<Self> {
        let associated = settings.container == Container::Tiff
            && settings
                .video
                .as_ref()
                .is_some_and(|v| v.alpha && v.alpha_mode == AlphaOut::Premultiplied);
        let exr = match (settings.container, &settings.video) {
            (Container::Exr, Some(v)) => Some(openexr::Writer::new(v, size, fps)),
            _ => None,
        };
        let tiff_deflate = match (settings.container, &settings.video) {
            (Container::Tiff, Some(v)) if v.tiff_deflate() => Some(tiff::Writer::new(v, size)),
            _ => None,
        };
        Ok(Self {
            dir: vidcut_system::temp::dir(output)?,
            settings: settings.clone(),
            output: output.to_path_buf(),
            numbering,
            fps,
            written: 0,
            associated,
            exr,
            tiff_deflate,
        })
    }

    fn write(&mut self, packet: &ffmpeg::Packet) -> Result<()> {
        use std::io::Write;
        let path = self.dir.path().join(self.written.to_string());
        let data = packet.data().unwrap_or_default();
        if let Some(exr) = &self.exr {
            let time = self
                .numbering
                .timecode
                .then(|| {
                    vidcut_project::time::packed_timecode(
                        self.numbering.record + self.written,
                        self.fps,
                        self.numbering.drop_frame,
                    )
                })
                .flatten();
            exr.write(data, time, &path)?;
            self.written += 1;
            return Ok(());
        }
        if let Some(tiff) = &self.tiff_deflate {
            tiff.write(data, &path)?;
            self.written += 1;
            return Ok(());
        }
        let alpha = self.associated.then(|| tiff_extra_samples(data)).flatten();
        let mut file = std::fs::File::create(path)?;
        match alpha {
            Some(at) => {
                file.write_all(&data[..at])?;
                file.write_all(&TIFF_ASSOCIATED_ALPHA.to_le_bytes())?;
                file.write_all(&data[at + 2..])?;
            }
            None => file.write_all(data)?,
        }
        self.written += 1;
        Ok(())
    }

    fn keep(&self) -> Result<()> {
        for i in 0..self.written {
            let file = self.settings.numbered_file(
                &self.output,
                &self.numbering,
                self.numbering.first + i,
            );
            std::fs::rename(self.dir.path().join(i.to_string()), file)?;
        }
        Ok(())
    }
}

struct PassFiles {
    dir: vidcut_system::temp::Temp,
}

impl PassFiles {
    fn new(output: &Path) -> Result<Self> {
        Ok(Self {
            dir: vidcut_system::temp::dir(output)?,
        })
    }

    fn stats(&self) -> PathBuf {
        self.dir.path().join("stats")
    }
}

enum Outcome {
    Done(Vec<Report>),
    Rewound {
        target: i64,
        written: i64,
        kept: Option<Box<Unfinished>>,
    },
}

enum FirstRun {
    Done(Option<String>),
    Rewind(i64),
}

fn checkpoint_plan(
    items: &[(i64, bool)],
    stream_tb: ffmpeg::Rational,
    enc_tb: ffmpeg::Rational,
    target_j: i64,
) -> Option<(usize, i64, i64)> {
    if items.len() < 2 {
        return None;
    }
    let mut suffix_min = vec![i64::MAX; items.len()];
    let mut min_pts = i64::MAX;
    for i in (0..items.len()).rev() {
        min_pts = min_pts.min(items[i].0);
        suffix_min[i] = min_pts;
    }
    let base_pts = suffix_min[0];
    let mut prefix_max = items[0].0;
    let mut best: Option<(usize, i64, i64)> = None;
    for (i, &(k_pts, starts)) in items.iter().enumerate().skip(1) {
        if starts && prefix_max < k_pts && suffix_min[i] >= k_pts {
            let k = (k_pts - base_pts).rescale(stream_tb, enc_tb);
            if k > 0 && k <= target_j {
                best = Some((i, k, base_pts));
            }
        }
        prefix_max = prefix_max.max(k_pts);
    }
    best
}

struct Kept {
    input: format::context::Input,
    stream: usize,
    stream_tb: ffmpeg::Rational,
    frame_tb: ffmpeg::Rational,
    bits: bypass::Bits,
    packets: usize,
    copied: usize,
    base_pts: i64,
    frames: i64,
    from: Box<Unfinished>,
}

impl Kept {
    fn of(from: Box<Unfinished>, most: i64, fps: Rational) -> Result<Option<Self>> {
        if most <= 0 {
            return Ok(None);
        }
        let path = from.part.path();
        let open = || format::input(path).ctx(|| format!("opening {}", path.display()));
        let mut input = open()?;
        let Some(st) = input.streams().best(ffmpeg::media::Type::Video) else {
            return Ok(None);
        };
        let (stream, stream_tb) = (st.index(), st.time_base());
        let frame_tb = ffmpeg_rate(fps).invert();
        let params = st.parameters();
        // SAFETY: FFmpeg's AVCodecParameters owns `extradata_size` bytes at `extradata`.
        let extra = unsafe {
            let raw = &*params.as_ptr();
            match raw.extradata.is_null() || raw.extradata_size <= 0 {
                true => &[][..],
                false => std::slice::from_raw_parts(raw.extradata, raw.extradata_size as usize),
            }
        };
        let Ok(bits) = bypass::Bits::of(params.id(), extra) else {
            return Ok(None);
        };
        let mut starts = Vec::new();
        for (s, p) in input.packets() {
            if s.index() != stream {
                continue;
            }
            let (pts, start) = (shown_at(&p), bits.starts(&p));
            starts.push((pts, start));
            if start && (pts - starts[0].0).rescale(stream_tb, frame_tb) > most {
                break;
            }
        }
        let Some((packets, frames, base_pts)) = checkpoint_plan(&starts, stream_tb, frame_tb, most)
        else {
            return Ok(None);
        };
        Ok(Some(Self {
            input: open()?,
            stream,
            stream_tb,
            frame_tb,
            bits,
            packets,
            copied: 0,
            base_pts,
            frames,
            from,
        }))
    }

    fn next(&mut self, out_tb: ffmpeg::Rational) -> Result<Option<(i64, ffmpeg::Packet)>> {
        if self.copied == self.packets {
            return Ok(None);
        }
        let stream = self.stream;
        let packet = (self.input.packets()).find_map(|(s, p)| (s.index() == stream).then_some(p));
        let packet = packet.ok_or_else(|| {
            Error::Invalid(format!("{} ends early", self.from.part.path().display()))
        })?;
        let data = packet.data().unwrap_or_default();
        let changed = match self.copied {
            0 => self.bits.first_packet(data),
            _ => self.bits.later_packet(data),
        };
        self.copied += 1;
        let at = (shown_at(&packet) - self.base_pts).rescale(self.stream_tb, self.frame_tb);
        let mut p = match changed {
            Some(d) => bypass::with_data(&packet, &d)?,
            None => packet,
        };
        p.set_pts(p.pts().map(|t| t - self.base_pts));
        p.set_dts(p.dts().map(|t| t - self.base_pts));
        p.rescale_ts(self.stream_tb, out_tb);
        p.set_stream(0);
        p.set_position(-1);
        Ok(Some((at.clamp(0, self.frames - 1), p)))
    }
}

fn shown_at(p: &ffmpeg::Packet) -> i64 {
    p.pts().or(p.dts()).unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
fn first_run(
    plan: &RenderPlan,
    enc: &encode::VideoEncoder,
    mut encoder: encoder::Video,
    ((w, h), written): ((u32, u32), (u32, u32)),
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
    burn: (Vec<subtitles::Cue>, SubtitleStyle),
    control: &RenderControl,
    started: Instant,
    caches: &vidcut_render::Caches,
    progress: &mut dyn FnMut(Progress),
) -> Result<FirstRun> {
    let mut frames = frames_of(
        plan,
        enc,
        enc.pixel,
        ((w, h), written),
        burn,
        decoder,
        caches,
    )?;
    let mut painter = frames.take_painter()?;
    let gpu_frames = Arc::new(AtomicI64::new(0));
    let (name, kind) = (enc.name.clone(), enc.kind);
    let mut passing = Worker::spawn(
        worker::AHEAD,
        move |mut pictures: Inbox<(i64, frame::Video)>| {
            let mut p = ffmpeg::Packet::empty();
            while let Some((j, mut f)) = pictures.recv()? {
                vidcut_render::screen::filled(&mut f)?;
                vidcut_media::copies::to_encoder(&f, kind);
                encoder
                    .send_frame(&f)
                    .ctx(|| format!("first pass: frame {j} with {name}"))?;
                while encoder.receive_packet(&mut p).is_ok() {}
            }
            encoder
                .send_eof()
                .ctx(|| "flushing the first pass".into())?;
            while encoder.receive_packet(&mut p).is_ok() {}
            let stats = unsafe {
                let raw = encoder.as_mut_ptr();
                let out = (*raw).stats_out;
                let text = (!out.is_null())
                    .then(|| std::ffi::CStr::from_ptr(out).to_string_lossy().into_owned());
                ffi::av_freep(&mut (*raw).stats_out as *mut *mut std::ffi::c_char as *mut _);
                text
            };
            drop(encoder);
            Ok(stats)
        },
    )?;
    let drawn = gpu_frames.clone();
    let mut drawing = Worker::spawn_named(
        "vidcut-draw",
        worker::DRAW_AHEAD,
        move |mut ready: Inbox<(i64, video::Ready)>| -> Result<Option<String>> {
            let sent = (|| -> Result<()> {
                while let Some((j, item)) = ready.recv()? {
                    let (mut f, _) = painter.draw(item)?;
                    drawn.store(painter.gpu_frames(), Ordering::Relaxed);
                    f.set_pts(Some(j));
                    f.set_kind(ffmpeg::picture::Type::None);
                    passing.send((j, f))?;
                }
                Ok(())
            })();
            match sent {
                Ok(()) => passing.finish(),
                Err(e) => Err(passing.abandon(e)),
            }
        },
    )?;
    let mut rewind_to = None;
    let made = (|| -> Result<()> {
        for j in 0..plan.frames {
            rewind_to = control.rewound()?;
            if rewind_to.is_some() {
                break;
            }
            let ready = frames.next_ready()?.ok_or_else(|| {
                Error::Invalid("plan has fewer video frames than expected".into())
            })?;
            drawing.send((j, ready))?;
            progress(Progress {
                frames: j + 1,
                total: plan.frames,
                elapsed: control.active_elapsed(started),
                pass: 1,
                passes: 2,
                measuring: false,
                gpu_frames: gpu_frames.load(Ordering::Relaxed),
                gpu_decoded: frames.gpu_decoded(),
                copied: vidcut_media::copies::counted(),
                stage: None,
            });
        }
        Ok(())
    })();
    match made {
        Ok(()) => {
            let stats = drawing.finish()?;
            Ok(match rewind_to {
                Some(t) => FirstRun::Rewind(t),
                None => FirstRun::Done(stats),
            })
        }
        Err(e) => Err(drawing.abandon(e)),
    }
}

pub(crate) fn write_packet(
    octx: &mut format::context::Output,
    packet: &ffmpeg::Packet,
) -> Result<()> {
    packet
        .write_interleaved(octx)
        .ctx(|| "writing packet".into())
}

struct VideoIn {
    frames: VideoFrames,
    name: String,
    passes: encode::Passes,
    _pass_files: Option<PassFiles>,
    first: Feed,
    more: Vec<Feed>,
}

type Fed = (frame::Video, Option<Vec<u8>>, Option<Vec<u8>>);

struct DvFeed {
    hdr: Hdr,
    mastering: Option<vidcut_project::model::MasteringDisplay>,
    extract_rpu: bool,
}

type Payloads = (ffmpeg::codec::Id, std::collections::HashMap<i64, Vec<u8>>);

fn dynamic_parts(
    enc: &encode::VideoEncoder,
    id: ffmpeg::codec::Id,
    inject_dv: bool,
) -> (Option<Payloads>, Option<Payloads>, Option<DvFeed>) {
    let carries = matches!(id, ffmpeg::codec::Id::HEVC | ffmpeg::codec::Id::AV1);
    let held = |on: bool| on.then(|| (id, std::collections::HashMap::new()));
    let feed = (enc.hdr)
        .filter(|_| carries && enc.dynamic.dolby_vision)
        .map(|hdr| DvFeed {
            hdr,
            mastering: enc.metadata.mastering,
            extract_rpu: inject_dv,
        });
    (
        held(carries && enc.dynamic.hdr10plus),
        held(inject_dv),
        feed,
    )
}

#[derive(Default)]
struct Feed {
    vaapi: Option<Upload>,
    metadata: vidcut_media::hdr::Static,
    hdr10plus: bool,
    hdr10plus_shots: Option<Vec<ShotHdr10Plus>>,
    dolby_vision: Option<DvFeed>,
    meter: Option<vidcut_render::light::Meter>,
    ranks: vidcut_render::light::RanksCache,
}

impl Feed {
    fn fed(&mut self, mut f: frame::Video, j: i64) -> Result<Fed> {
        f.set_pts(Some(j));
        f.set_kind(ffmpeg::picture::Type::None);
        let lit = !self.hdr10plus
            || self.hdr10plus_shots.is_some()
            || vidcut_media::hdr::has_hdr10plus(&f);
        let carried = match &self.dolby_vision {
            Some(dv) => vidcut_media::dovi::carry(&mut f, dv.hdr)?,
            None => true,
        };
        if !lit || !carried {
            vidcut_render::screen::filled(&mut f)?;
            vidcut_media::cuda::share::wait_for(&f)?;
            let light = self
                .meter
                .get_or_insert_with(|| vidcut_render::light::Meter::with_ranks(self.ranks.clone()))
                .measure(&f)?;
            if !lit {
                light.hdr10plus().attach(&mut f)?;
            }
            if !carried && let Some(dv) = &self.dolby_vision {
                vidcut_media::dovi::synthesize(&mut f, light, dv.hdr, dv.mastering)?;
            }
        }
        let t35 = match &self.hdr10plus_shots {
            Some(shots) => shot_t35(shots, j),
            None if self.hdr10plus => vidcut_media::hdr::hdr10plus_t35(&f),
            None => None,
        };
        let rpu = (self.dolby_vision.as_ref())
            .filter(|dv| dv.extract_rpu)
            .and_then(|_| vidcut_media::dovi::rpu_from_frame(&f));
        let mut f = match &self.vaapi {
            Some(hw) if !vidcut_media::hw::on_gpu(&f) => {
                vidcut_render::screen::filled(&mut f)?;
                hw.upload(&f)?
            }
            _ => f,
        };
        if !self.metadata.is_empty() {
            vidcut_media::hdr::attach(&mut f, &self.metadata)?;
        }
        Ok((f, t35, rpu))
    }
}

impl VideoIn {
    fn next_ready(&mut self) -> Result<video::Ready> {
        self.frames
            .next_ready()?
            .ok_or_else(|| Error::Invalid("plan has fewer video frames than expected".into()))
    }
}

enum DrawIn {
    Picture { j: i64, ready: video::Ready },
    Sound(i64, Vec<Vec<f32>>),
    Cut,
    Packet { j: i64, packet: ffmpeg::Packet },
}

#[derive(Default)]
struct DrawReport {
    spent: Spent,
    waiting: Duration,
    drawing: Duration,
    feeding: Duration,
    handing: Duration,
    parts: video::Drawing,
    gpu_frames: i64,
    through_memory: Option<String>,
    more_through_memory: Vec<Option<String>>,
}

enum Pipeline {
    Draw(Worker<DrawIn, DrawReport>),
    Direct {
        writing: Worker<Out, Spent>,
        also: Vec<(Worker<Out, Spent>, bool)>,
    },
}

impl Pipeline {
    fn send_picture(&mut self, j: i64, ready: video::Ready) -> Result<()> {
        match self {
            Self::Draw(drawing) => drawing.send(DrawIn::Picture { j, ready }),
            Self::Direct { .. } => unreachable!("pictures need a draw thread"),
        }
    }

    fn send_sound(&mut self, j: i64, samples: Vec<Vec<f32>>) -> Result<()> {
        match self {
            Self::Draw(drawing) => drawing.send(DrawIn::Sound(j, samples)),
            Self::Direct { writing, also } => {
                for (w, _) in also.iter_mut().filter(|(_, hears)| *hears) {
                    w.send(Out::Sound(j, samples.clone()))?;
                }
                writing.send(Out::Sound(j, samples))
            }
        }
    }

    fn send_cut(&mut self) -> Result<()> {
        match self {
            Self::Draw(drawing) => drawing.send(DrawIn::Cut),
            Self::Direct { writing, .. } => writing.send(Out::Cut),
        }
    }

    fn send_packet(&mut self, j: i64, packet: ffmpeg::Packet) -> Result<()> {
        match self {
            Self::Draw(drawing) => drawing.send(DrawIn::Packet { j, packet }),
            Self::Direct { writing, .. } => writing.send(Out::Packet { j, packet }),
        }
    }

    fn finish(self) -> Result<DrawReport> {
        match self {
            Self::Draw(drawing) => drawing.finish(),
            Self::Direct { writing, also } => {
                let spent = writing.finish()?;
                for (w, _) in also {
                    w.finish()?;
                }
                Ok(DrawReport {
                    spent,
                    ..DrawReport::default()
                })
            }
        }
    }

    fn abandon(self, e: Error) -> Error {
        match self {
            Self::Draw(drawing) => drawing.abandon(e),
            Self::Direct { writing, also } => {
                let e = also.into_iter().fold(e, |e, (w, _)| w.abandon(e));
                writing.abandon(e)
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_loop(
    mut items: Inbox<DrawIn>,
    mut painter: video::Painter,
    mut first: Feed,
    mut more: Vec<Feed>,
    mut writing: Worker<Out, Spent>,
    mut also: Vec<(Worker<Out, Spent>, bool)>,
    gpu_frames: Arc<AtomicI64>,
) -> Result<DrawReport> {
    let (mut waiting, mut feeding, mut handing) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
    let made = (|| -> Result<()> {
        loop {
            let clock = Instant::now();
            let item = items.recv()?;
            waiting += clock.elapsed();
            let Some(item) = item else {
                break;
            };
            match item {
                DrawIn::Picture { j, ready } => {
                    let (picture, more_pictures) = painter.draw(ready)?;
                    gpu_frames.store(painter.gpu_frames(), Ordering::Relaxed);
                    let clock = Instant::now();
                    let (picture, t35, rpu) = first.fed(picture, j)?;
                    let more_fed = more_pictures
                        .into_iter()
                        .zip(&mut more)
                        .map(|(f, feed)| feed.fed(f, j))
                        .collect::<Result<Vec<_>>>()?;
                    feeding += clock.elapsed();
                    let clock = Instant::now();
                    for ((w, _), (picture, t35, rpu)) in also.iter_mut().zip(more_fed) {
                        w.send(Out::Picture {
                            j,
                            picture,
                            t35,
                            rpu,
                        })?;
                    }
                    writing.send(Out::Picture {
                        j,
                        picture,
                        t35,
                        rpu,
                    })?;
                    handing += clock.elapsed();
                }
                DrawIn::Sound(j, samples) => {
                    let clock = Instant::now();
                    for (w, _) in also.iter_mut().filter(|(_, hears)| *hears) {
                        w.send(Out::Sound(j, samples.clone()))?;
                    }
                    writing.send(Out::Sound(j, samples))?;
                    handing += clock.elapsed();
                }
                DrawIn::Cut => {
                    let clock = Instant::now();
                    writing.send(Out::Cut)?;
                    handing += clock.elapsed();
                }
                DrawIn::Packet { j, packet } => {
                    let clock = Instant::now();
                    writing.send(Out::Packet { j, packet })?;
                    handing += clock.elapsed();
                }
            }
        }
        Ok(())
    })();
    let clock = Instant::now();
    let spent = match made {
        Ok(()) => {
            let spent = writing.finish()?;
            for (w, _) in also {
                w.finish()?;
            }
            spent
        }
        Err(e) => {
            let e = also.into_iter().fold(e, |e, (w, _)| w.abandon(e));
            return Err(writing.abandon(e));
        }
    };
    handing += clock.elapsed();
    Ok(DrawReport {
        spent,
        waiting,
        drawing: painter.spent(),
        feeding,
        handing,
        parts: painter.drawing(),
        gpu_frames: painter.gpu_frames(),
        through_memory: painter.through_memory().map(String::from),
        more_through_memory: painter.more_through_memory(),
    })
}

struct VideoOut {
    encoder: Option<encoder::Video>,
    cut: Option<Cut>,
    last_dts: Option<i64>,
    enc_tb: ffmpeg::Rational,
    stream_tb: ffmpeg::Rational,
    name: String,
    metadata: vidcut_media::hdr::Static,
    hdr10plus: Option<Payloads>,
    dolby_vision: Option<Payloads>,
    codec: ffmpeg::codec::Id,
    kind: EncoderChoice,
    files: Option<FrameFiles>,
}

struct Reopen {
    enc: encode::VideoEncoder,
    size: (u32, u32),
    times: (ffmpeg::Rational, Option<ffmpeg::Rational>),
    global_header: bool,
    frames: Option<bypass::FramesRef>,
}

impl Reopen {
    fn open(&self) -> Result<encoder::Video> {
        let (w, h) = self.size;
        let frames = self.frames.as_ref().map(bypass::FramesRef::as_ptr);
        let (encoder, _) = encode::open_video(
            &self.enc,
            w,
            h,
            self.times,
            self.global_header,
            frames,
            None,
            encode::Pass::Only,
        )?;
        Ok(encoder)
    }
}

struct Cut {
    reopen: Reopen,
    headers: bypass::Bits,
    starts_run: bool,
    fed: bool,
}

fn headers_of(encoder: &encoder::Video) -> bypass::Bits {
    // SAFETY: the opened encoder's context, read only.
    let raw = unsafe { &*encoder.as_ptr() };
    let extra = match raw.extradata.is_null() || raw.extradata_size <= 0 {
        true => &[][..],
        // SAFETY: FFmpeg keeps `extradata_size` bytes at `extradata`.
        false => unsafe { std::slice::from_raw_parts(raw.extradata, raw.extradata_size as usize) },
    };
    bypass::Bits::of(encoder.id(), extra).unwrap_or(bypass::Bits::Plain { intra: false })
}

fn rising(last: &mut Option<i64>, p: &mut ffmpeg::Packet) {
    if let (Some(l), Some(d)) = (*last, p.dts())
        && d <= l
    {
        let up = l + 1;
        p.set_dts(Some(p.pts().map_or(up, |pts| up.min(pts))));
    }
    if p.dts().is_some() {
        *last = p.dts();
    }
}

impl VideoOut {
    fn encode(
        &mut self,
        octx: &mut format::context::Output,
        j: i64,
        mut f: frame::Video,
        t35: Option<Vec<u8>>,
        rpu: Option<Vec<u8>>,
        spent: &mut Spent,
    ) -> Result<()> {
        if self.encoder.is_none() {
            let cut = self
                .cut
                .as_mut()
                .expect("only an export that copies closes its encoder");
            let opened = cut.reopen.open()?;
            cut.headers = headers_of(&opened);
            cut.starts_run = true;
            self.encoder = Some(opened);
        }
        if let Some(cut) = self.cut.as_mut() {
            cut.fed = true;
        }
        if let (Some((_, waiting)), Some(t35)) = (self.hdr10plus.as_mut(), t35) {
            waiting.insert(j, t35);
        }
        if let (Some((_, waiting)), Some(rpu)) = (self.dolby_vision.as_mut(), rpu) {
            waiting.insert(j, rpu);
        }
        let clock = Instant::now();
        let (gpu, copy) = vidcut_render::screen::filled(&mut f)?;
        vidcut_media::cuda::share::wait_for(&f)?;
        spent.draws += clock.elapsed();
        spent.gpu += gpu;
        spent.copy += copy;
        let clock = Instant::now();
        vidcut_media::copies::to_encoder(&f, self.kind);
        self.encoder
            .as_mut()
            .expect("opened")
            .send_frame(&f)
            .ctx(|| format!("encoding frame {j} with {}", self.name))?;
        let drained = self.drain(octx);
        spent.video += clock.elapsed();
        drained
    }

    fn drain(&mut self, octx: &mut format::context::Output) -> Result<()> {
        let Some(encoder) = self.encoder.as_mut() else {
            return Ok(());
        };
        let mut p = ffmpeg::Packet::empty();
        while encoder.receive_packet(&mut p).is_ok() {
            if let Some(files) = &mut self.files {
                files.write(&p)?;
                continue;
            }
            if let Some((id, waiting)) = self.hdr10plus.as_mut()
                && let Some(t35) = p.pts().and_then(|pts| waiting.remove(&pts))
            {
                vidcut_media::hdr::insert_hdr10plus(&mut p, *id, &t35)?;
            }
            if let Some((id, waiting)) = self.dolby_vision.as_mut()
                && let Some(rpu) = p.pts().and_then(|pts| waiting.remove(&pts))
            {
                vidcut_media::dovi::insert_dolby_vision(&mut p, *id, &rpu)?;
            }
            vidcut_media::hdr::insert_static(&mut p, self.codec, &self.metadata)?;
            p.set_stream(0);
            p.set_duration(1);
            p.rescale_ts(self.enc_tb, self.stream_tb);
            if let Some(cut) = self.cut.as_mut()
                && std::mem::take(&mut cut.starts_run)
                && let Some(data) = cut.headers.first_packet(p.data().unwrap_or_default())
            {
                p = bypass::with_data(&p, &data)?;
            }
            rising(&mut self.last_dts, &mut p);
            write_packet(octx, &p)?;
        }
        Ok(())
    }

    fn close(&mut self, octx: &mut format::context::Output) -> Result<()> {
        let fed = self.cut.as_ref().is_none_or(|c| c.fed);
        if let Some(e) = self.encoder.as_mut()
            && fed
        {
            e.send_eof().ctx(|| "flushing video encoder".into())?;
            self.drain(octx)?;
        }
        self.encoder = None;
        if let Some(cut) = self.cut.as_mut() {
            cut.fed = false;
        }
        Ok(())
    }

    fn copied(&mut self, octx: &mut format::context::Output, mut p: ffmpeg::Packet) -> Result<()> {
        rising(&mut self.last_dts, &mut p);
        write_packet(octx, &p)
    }
}

struct AudioOut {
    encoder: encoder::Audio,
    spec: AudioEncoder,
    track: u64,
    layout: u64,
    stream: usize,
    stream_tb: ffmpeg::Rational,
    frame_size: usize,
    fifo: Vec<f32>,
    sent: i64,
}

fn widen(samples: &[f32], from: u64, to: u64) -> Vec<f32> {
    let (ins, outs) = (from.count_ones() as usize, to.count_ones() as usize);
    let slots: Vec<usize> = ((0..64).map(|b| 1u64 << b))
        .filter(|s| from & s != 0)
        .map(|s| (to & (s - 1)).count_ones() as usize)
        .collect();
    let mut out = vec![0.0; samples.len() / ins * outs];
    for (frame, into) in samples.chunks_exact(ins).zip(out.chunks_exact_mut(outs)) {
        for (s, &k) in frame.iter().zip(&slots) {
            into[k] = *s;
        }
    }
    out
}

impl AudioOut {
    fn widened(&self) -> Option<String> {
        use vidcut_media::sound::{layout_name, speaker_names};
        (self.layout != self.track).then(|| {
            format!(
                "{} takes no {}: writes {} with {} silent",
                self.spec.name,
                layout_name(self.track),
                layout_name(self.layout),
                speaker_names(self.layout & !self.track),
            )
        })
    }

    fn frame(&self, samples: &[f32]) -> frame::Audio {
        use format::Sample;
        use format::sample::Type::{Packed, Planar};
        let widened;
        let (samples, ch) = match self.layout == self.track {
            true => (samples, usize::from(self.spec.channels)),
            false => {
                widened = widen(samples, self.track, self.layout);
                (&widened[..], self.layout.count_ones() as usize)
            }
        };
        let n = samples.len() / ch;
        let layout = vidcut_media::sound::layout_of(self.layout);
        let mut f = frame::Audio::new(self.spec.sample, n, layout);
        f.set_rate(self.spec.rate);
        match self.spec.sample {
            Sample::F32(Planar) => {
                for c in 0..ch {
                    let plane = f.plane_mut::<f32>(c);
                    for i in 0..n {
                        plane[i] = samples[i * ch + c];
                    }
                }
            }
            Sample::F32(Packed) => {
                let data = f.data_mut(0);
                for (i, s) in samples.iter().enumerate() {
                    data[i * 4..i * 4 + 4].copy_from_slice(&s.to_le_bytes());
                }
            }
            Sample::I16(Packed) => {
                let data = f.data_mut(0);
                for (i, s) in samples.iter().enumerate() {
                    let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                    data[i * 2..i * 2 + 2].copy_from_slice(&v.to_le_bytes());
                }
            }
            Sample::I32(Packed) => {
                let data = f.data_mut(0);
                for (i, s) in samples.iter().enumerate() {
                    let v = (f64::from(s.clamp(-1.0, 1.0)) * 2_147_483_647.0).round() as i32;
                    data[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
            other => unreachable!("unsupported encoder sample format {other:?}"),
        }
        f
    }

    fn encode(&mut self, octx: &mut format::context::Output, last: bool) -> Result<()> {
        let ch = usize::from(self.spec.channels);
        let mut start = 0;
        while self.fifo.len() - start >= self.frame_size * ch || (last && self.fifo.len() > start) {
            let take = (self.fifo.len() - start).min(self.frame_size * ch);
            let mut f = self.frame(&self.fifo[start..start + take]);
            f.set_pts(Some(self.sent));
            self.sent += (take / ch) as i64;
            start += take;
            self.encoder
                .send_frame(&f)
                .ctx(|| format!("encoding audio with {}", self.spec.name))?;
            self.drain(octx)?;
        }
        self.fifo.drain(..start);
        Ok(())
    }

    fn drain(&mut self, octx: &mut format::context::Output) -> Result<()> {
        let mut p = ffmpeg::Packet::empty();
        let enc_tb = ffmpeg::Rational(1, self.spec.rate as i32);
        while self.encoder.receive_packet(&mut p).is_ok() {
            p.set_stream(self.stream);
            p.rescale_ts(enc_tb, self.stream_tb);
            write_packet(octx, &p)?;
        }
        Ok(())
    }
}

enum Out {
    Picture {
        j: i64,
        picture: frame::Video,
        t35: Option<Vec<u8>>,
        rpu: Option<Vec<u8>>,
    },
    Sound(i64, Vec<Vec<f32>>),
    Cut,
    Packet {
        j: i64,
        packet: ffmpeg::Packet,
    },
}

struct Writer {
    octx: format::context::Output,
    video: Option<VideoOut>,
    audio: Vec<AudioOut>,
    subtitles: Vec<SubtitleOut>,
}

#[derive(Default)]
struct Spent {
    waiting: Duration,
    draws: Duration,
    gpu: Duration,
    copy: Duration,
    video: Duration,
    sound: Duration,
    end: Duration,
}

impl Writer {
    fn subtitles_until(&mut self, j: i64) -> Result<()> {
        for s in &mut self.subtitles {
            s.write_until(&mut self.octx, j)?;
        }
        Ok(())
    }

    fn run(mut self, mut outs: Inbox<Out>) -> Result<Spent> {
        let mut spent = Spent::default();
        loop {
            let clock = Instant::now();
            let out = outs.recv()?;
            spent.waiting += clock.elapsed();
            let Some(out) = out else {
                break;
            };
            match out {
                Out::Picture {
                    j,
                    picture,
                    t35,
                    rpu,
                } => {
                    self.subtitles_until(j)?;
                    let v = self.video.as_mut().expect("a video encoder");
                    v.encode(&mut self.octx, j, picture, t35, rpu, &mut spent)?;
                }
                Out::Sound(j, tracks) => {
                    let clock = Instant::now();
                    self.subtitles_until(j)?;
                    for (a, samples) in self.audio.iter_mut().zip(tracks) {
                        a.fifo.extend_from_slice(&samples);
                        a.encode(&mut self.octx, false)?;
                    }
                    spent.sound += clock.elapsed();
                }
                Out::Cut => {
                    let clock = Instant::now();
                    let v = self.video.as_mut().expect("a video encoder");
                    v.close(&mut self.octx)?;
                    spent.video += clock.elapsed();
                }
                Out::Packet { j, packet } => {
                    let clock = Instant::now();
                    self.subtitles_until(j)?;
                    let v = self.video.as_mut().expect("a video stream");
                    v.copied(&mut self.octx, packet)?;
                    spent.video += clock.elapsed();
                }
            }
        }
        let clock = Instant::now();
        self.end()?;
        spent.end = clock.elapsed();
        Ok(spent)
    }

    fn end(&mut self) -> Result<()> {
        self.subtitles_until(i64::MAX)?;
        for a in &mut self.audio {
            a.encode(&mut self.octx, true)?;
            a.encoder
                .send_eof()
                .ctx(|| "flushing audio encoder".into())?;
            a.drain(&mut self.octx)?;
        }
        if let Some(v) = self.video.as_mut() {
            v.close(&mut self.octx)?;
        }
        self.octx.write_trailer().ctx(|| "writing trailer".into())?;
        match self.video.as_ref().and_then(|v| v.files.as_ref()) {
            Some(files) => files.keep(),
            None => Ok(()),
        }
    }
}

const PACE_STEP: Duration = Duration::from_millis(50);

fn paced<'a>(
    limit: Option<std::num::NonZeroU32>,
    control: &'a RenderControl,
    progress: &'a mut dyn FnMut(Progress),
) -> impl FnMut(Progress) + 'a {
    let mut last: Option<(u8, i64, Instant)> = None;
    move |p: Progress| {
        if let Some(fps) = limit.filter(|_| !p.measuring) {
            let now = Instant::now();
            let due = match last {
                Some((pass, frames, at)) if pass == p.pass && p.frames >= frames => {
                    let gap = (p.frames - frames) as f64 / f64::from(fps.get());
                    (at + Duration::from_secs_f64(gap)).max(now)
                }
                _ => now,
            };
            last = Some((p.pass, p.frames, due));
            while !control.is_cancelled()
                && !control.is_paused()
                && let Some(wait) =
                    (due.checked_duration_since(Instant::now())).filter(|w| !w.is_zero())
            {
                std::thread::sleep(wait.min(PACE_STEP));
            }
        }
        progress(p);
    }
}

#[allow(clippy::too_many_arguments)]
fn encode(
    plan: &RenderPlan,
    first: Target,
    more: &[Target],
    measured_loudness: &[vidcut_project::analysis::Loudness],
    available: &Availability,
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
    subs: &Subtitles,
    control: &RenderControl,
    mut kept: Option<Kept>,
    started: Instant,
    plugins: &vidcut_render::ScanConfig,
    caches: &vidcut_render::Caches,
    progress: &mut dyn FnMut(Progress),
) -> Result<Outcome> {
    let Target {
        settings,
        part,
        output,
        numbering,
        hdr10plus_shots,
        ..
    } = first;
    let fps = ffmpeg_rate(plan.fps);
    let times = (fps.invert(), Some(fps));
    let mut octx = format::output_as(part, settings.container.muxer())
        .ctx(|| format!("creating {}", output.display()))?;
    let global_header = octx.format().flags().contains(format::Flags::GLOBAL_HEADER);

    let timeline = (plan.width, plan.height);
    let mut tried_encoders = Vec::new();
    let (mut video, mut video_out, mut copying, bypass_note, more_made) = match &settings.video {
        Some(v) => {
            let drawn = v.drawn_size(timeline);
            let (w, h) = v.written_size(timeline);
            let mut failed: Vec<(Option<String>, Error)> = Vec::new();
            let mut opened = None;
            let mut pass_files = None;
            for candidate in encode::video_encoders(v, available) {
                let mut enc = match candidate {
                    Ok(enc) => enc,
                    Err(e) => {
                        vidcut_media::progress::note(Note::Tried(tried(None, &e)));
                        failed.push((None, e));
                        continue;
                    }
                };
                enc.output_space = plan.output_space(enc.hdr);
                let stats = match enc.passes {
                    encode::Passes::TwoRuns { .. } => {
                        let files = PassFiles::new(output)?;
                        let stats = files.stats();
                        pass_files = Some(files);
                        Some(stats)
                    }
                    _ => None,
                };
                let pass = match &stats {
                    Some(stats) => encode::Pass::First { stats },
                    None => encode::Pass::Only,
                };
                if stats.is_none()
                    && let Some((device, frames)) = gpu_output(&enc, w, h)
                    && let Ok(o) = encode::open_video(
                        &enc,
                        w,
                        h,
                        times,
                        global_header,
                        Some(frames.as_ptr()),
                        None,
                        pass,
                    )
                {
                    opened = Some((enc, o, Some((device, frames))));
                    break;
                }
                let shared = decoder.filter(|d| encode::shares(enc.kind, enc.device.as_deref(), d));
                match encode::open_video(&enc, w, h, times, global_header, None, shared, pass) {
                    Ok(o) => {
                        opened = Some((enc, o, None));
                        break;
                    }
                    Err(e) => {
                        vidcut_media::progress::note(Note::Tried(tried(Some(&enc.name), &e)));
                        failed.push((Some(enc.name.clone()), e));
                    }
                }
            }
            let Some((enc, (encoder, vaapi), gpu)) = opened else {
                return Err(none_opened(failed));
            };
            tried_encoders = failed
                .iter()
                .map(|(name, e)| tried(name.as_deref(), e))
                .collect();
            if !more.is_empty() && enc.passes.runs() == 2 {
                return Err(Error::Invalid(format!(
                    "{} makes two runs; with more_outputs, set passes to 1",
                    enc.name
                )));
            }
            let mut opened_more = Vec::new();
            for t in more {
                let made = open_more(
                    plan,
                    t,
                    available,
                    decoder,
                    subs,
                    drawn,
                    caches.light_ranks(),
                );
                opened_more.push(made.map_err(|e| about(t.output, e))?);
            }
            let (encoder, vaapi) = match &pass_files {
                Some(files) if enc.passes.runs() == 2 => {
                    let buffer = match first_run(
                        plan,
                        &enc,
                        encoder,
                        (drawn, (w, h)),
                        decoder,
                        burned(subs),
                        control,
                        started,
                        caches,
                        progress,
                    )? {
                        FirstRun::Done(stats) => stats,
                        FirstRun::Rewind(target) => {
                            return Ok(Outcome::Rewound {
                                target,
                                written: 0,
                                kept: kept.map(|k| k.from),
                            });
                        }
                    };
                    let stats = files.stats();
                    let second = encode::Pass::Second {
                        stats: &stats,
                        buffer: buffer.as_deref(),
                    };
                    encode::open_video(&enc, w, h, times, global_header, None, None, second)?
                }
                _ => (encoder, vaapi),
            };
            let burn = burned(subs);
            let id = encoder.id();
            let (copying, bypass_note) = plan_copies(plan, v, &enc, id, (drawn, (w, h)), &burn.0);
            let reused = match (&gpu, &vaapi) {
                (Some((_, frames)), _) => Some(frames.as_ptr()),
                (None, Some(up)) => Some(up.frames),
                _ => None,
            };
            let cut = match copying.is_some() || kept.is_some() {
                true => Some(Cut {
                    reopen: Reopen {
                        enc: enc.clone(),
                        size: (w, h),
                        times,
                        global_header,
                        frames: reused.map(bypass::FramesRef::new).transpose()?,
                    },
                    headers: headers_of(&encoder),
                    starts_run: true,
                    fed: false,
                }),
                false => None,
            };
            let handoff = encode::handoff_of(enc.kind, gpu, vaapi.as_ref())?;
            let mut ost = octx
                .add_stream(encoder::find_by_name(&enc.name))
                .ctx(|| "adding video stream".into())?;
            ost.set_parameters(&encoder);
            let inject_dv = enc.dynamic.dolby_vision
                && !encode::native_dolby_vision(&enc.name)
                && matches!(id, ffmpeg::codec::Id::HEVC | ffmpeg::codec::Id::AV1);
            if inject_dv && let Some(hdr) = enc.hdr {
                let rate = f64::from(fps.numerator()) / f64::from(fps.denominator().max(1));
                // SAFETY: `ost` is a newly added video stream before `write_header`.
                unsafe {
                    vidcut_media::dovi::attach_stream_config(
                        ost.as_mut_ptr(),
                        id,
                        hdr,
                        (w, h),
                        rate,
                    )?;
                }
            }
            if let Some(c) = &copying {
                ost.set_time_base(c.time_base());
            } else if let Some(k) = &kept {
                ost.set_time_base(k.stream_tb);
            } else {
                ost.set_time_base(fps.invert());
            }
            if copying.is_some() || kept.is_some() {
                let tag = match (settings.container, id) {
                    (Container::Mp4 | Container::Mov, ffmpeg::codec::Id::H264) => Some(*b"avc3"),
                    (Container::Mp4 | Container::Mov, ffmpeg::codec::Id::HEVC) => Some(*b"hev1"),
                    _ => None,
                };
                if let Some(tag) = tag {
                    // SAFETY: the new stream's parameters, before the header is written.
                    unsafe { (*(*ost.as_mut_ptr()).codecpar).codec_tag = u32::from_le_bytes(tag) };
                }
            }
            ost.set_avg_frame_rate(fps);
            vidcut_media::progress::note(Note::Video(VideoNote {
                encoder: enc.name.clone(),
                device: enc.device.clone(),
                pixel: encode::pixel_name(enc.pixel),
                bits: encode::pixel_bits(enc.pixel),
                passes: enc.passes.count(),
                gpu_frames_in: handoff.is_some(),
            }));
            if let Some(r) = v.rounded(timeline) {
                vidcut_media::progress::note(Note::Rounded(r));
            }
            let pixel = match handoff {
                Some(video::Handoff::Cuda(..)) => gpu_pixel(&enc),
                _ => enc.pixel,
            };
            let mut more_made = Vec::new();
            let mut feeds = Vec::new();
            let mut outs = Vec::new();
            for (made, feed, out) in opened_more {
                more_made.push(made);
                feeds.push(feed);
                outs.push(out);
            }
            let mut frames_enc = enc.clone();
            if hdr10plus_shots.is_some() {
                frames_enc.dynamic.hdr10plus = false;
            }
            let frames = frames_of(
                plan,
                &frames_enc,
                pixel,
                (drawn, (w, h)),
                burn,
                decoder,
                caches,
            )?
            .encode_on(handoff)
            .writing_alpha(v.alpha.then_some(v.alpha_mode))
            .also(outs);
            let (hdr10plus, dolby_vision_out, dv_feed) = dynamic_parts(&enc, id, inject_dv);
            let made = VideoIn {
                frames,
                name: enc.name.clone(),
                passes: enc.passes,
                _pass_files: pass_files,
                first: Feed {
                    vaapi,
                    metadata: enc.metadata,
                    hdr10plus: hdr10plus.is_some(),
                    hdr10plus_shots: hdr10plus_shots.map(<[ShotHdr10Plus]>::to_vec),
                    dolby_vision: dv_feed,
                    meter: None,
                    ranks: caches.light_ranks().clone(),
                },
                more: feeds,
            };
            let encoding = VideoOut {
                encoder: kept.is_none().then_some(encoder),
                cut,
                last_dts: None,
                enc_tb: fps.invert(),
                stream_tb: fps.invert(),
                name: enc.name.clone(),
                metadata: enc.metadata,
                hdr10plus,
                dolby_vision: dolby_vision_out,
                codec: id,
                kind: enc.kind,
                files: match settings.container.image_sequence() {
                    true => Some(FrameFiles::new(
                        settings,
                        output,
                        numbering.clone(),
                        plan.fps,
                        (w, h),
                    )?),
                    false => None,
                },
            };
            (Some(made), Some(encoding), copying, bypass_note, more_made)
        }
        None => (None, None, None, None, Vec::new()),
    };

    let mut normalized = Vec::new();
    let (mut mix, mut audio_out) = match &settings.audio {
        Some(a) => {
            let tracks = output_tracks(plan, a)?;
            let first = usize::from(video.is_some());
            let mut outs = Vec::new();
            for (k, &(bus, channels, _)) in tracks.iter().enumerate() {
                let spec = encode::resolve_audio(a, plan.sample_rate, channels)?;
                if spec.rate != plan.sample_rate {
                    return Err(Error::Invalid(format!(
                        "plan is at {} Hz but the audio encoder runs at {} Hz",
                        plan.sample_rate, spec.rate
                    )));
                }
                let rate = plan.sample_rate;
                let out = open_audio(spec, plan, bus, &mut octx, global_header, first + k, rate)?;
                outs.push(out);
            }
            let heard: Vec<(usize, u16)> = (tracks.iter().zip(&outs))
                .map(|(t, o)| (t.0, o.spec.channels))
                .collect();
            let declick = if settings.declick { DECLICK_MS } else { 0 };
            vidcut_render::audio::check_voice_isolation(plan)?;
            let mut mix = AudioMix::planned_cached(
                plan,
                plan.sample_rate,
                heard[0].1,
                declick,
                plugins,
                caches.plugin_cache(),
            );
            mix.add_tracks(&heard[1..]);
            mix.skip_lead(plan)?;
            let any_normalized = tracks.iter().any(|t| t.2);
            let measured = match a.loudness.filter(|_| any_normalized) {
                Some(_) => {
                    if measured_loudness.len() != heard.len() {
                        return Err(Error::Invalid(format!(
                            "{} loudness measurements for {} audio tracks",
                            measured_loudness.len(),
                            heard.len()
                        )));
                    }
                    measured_loudness
                }
                None => &[],
            };
            for (k, (o, &(bus, _))) in outs.iter().zip(&heard).enumerate() {
                let loudness = track_loudness(a.loudness, tracks[k].2, measured.get(k));
                if let Some(n) = loudness {
                    mix.set_track_gain_db(k, n.gain_db);
                }
                if !measured.is_empty() {
                    normalized.push(loudness);
                }
                vidcut_media::progress::note(Note::Audio(AudioNote {
                    track: k + 1,
                    bus: plan
                        .buses
                        .get(bus)
                        .and_then(|b| b.id.bus())
                        .map_or_else(String::new, |id| id.to_string()),
                    encoder: o.spec.name.clone(),
                    rate: o.spec.rate,
                    channels: o.layout.count_ones() as u16,
                    bitrate: o.spec.bitrate,
                    loudness,
                    widened: o.widened(),
                }));
            }
            (Some(mix), outs)
        }
        None => (None, Vec::new()),
    };

    let mut subtitle_outs = Vec::new();
    let mut subtitle_streams = Vec::new();
    for track in &subs.streams {
        let (out, note) = SubtitleOut::add(&mut octx, track, plan.fps)?;
        subtitle_outs.push(out);
        subtitle_streams.push(note);
    }
    let burned_in = match (&subs.burn, &video) {
        (Some(t), Some(_)) => Some(BurnNote {
            track: t.id.clone(),
            cues: t.cues.len(),
        }),
        (Some(_), None) => {
            return Err(Error::Invalid(
                "an export without video has no picture to burn subtitles into".into(),
            ));
        }
        (None, _) => None,
    };

    set_timecode(&mut octx, settings, numbering, plan.fps);
    write_header(&mut octx, settings)?;
    if let Some(v) = video_out.as_mut() {
        v.stream_tb = octx.stream(0).expect("video stream").time_base();
        if let Some(c) = copying.as_mut() {
            c.set_stream_tb(v.stream_tb);
        }
    }
    for a in &mut audio_out {
        a.stream_tb = octx.stream(a.stream).expect("audio stream").time_base();
    }
    for s in &mut subtitle_outs {
        s.opened(&octx);
    }
    let audio_encoder = audio_out.first().map(|a| a.spec.name.clone());
    let widened: Vec<String> = audio_out.iter().filter_map(AudioOut::widened).collect();

    let out_stream_tb = video_out.as_ref().map(|v| v.stream_tb);
    let holds = worker::AHEAD * (usize::from(video.is_some()) + usize::from(mix.is_some())).max(1);
    let writer = Writer {
        octx,
        video: video_out,
        audio: audio_out,
        subtitles: subtitle_outs,
    };
    let writing = Worker::spawn(holds, move |outs| writer.run(outs))?;
    let mut also = Vec::new();
    let mut facts = Vec::new();
    for MoreMade { writer, facts: f } in more_made {
        let hears = !writer.audio.is_empty();
        let holds = worker::AHEAD * (1 + usize::from(hears));
        also.push((Worker::spawn(holds, move |outs| writer.run(outs))?, hears));
        facts.push(f);
    }
    let gpu_drawn = Arc::new(AtomicI64::new(0));
    let mut pipeline = match video.as_mut() {
        Some(v) => {
            let painter = v.frames.take_painter()?;
            let first = std::mem::take(&mut v.first);
            let more = std::mem::take(&mut v.more);
            let draw_holds = worker::DRAW_AHEAD * (1 + usize::from(mix.is_some()));
            let drawn = gpu_drawn.clone();
            let drawing = Worker::spawn_named("vidcut-draw", draw_holds, move |items| {
                draw_loop(items, painter, first, more, writing, also, drawn)
            })?;
            Pipeline::Draw(drawing)
        }
        None => Pipeline::Direct { writing, also },
    };
    let mut produced = 0i64;
    let runs = video.as_ref().map_or(1, |v| v.passes.runs());
    let looped = Instant::now();
    let (mut sound, mut handing) = (Duration::ZERO, Duration::ZERO);
    let made = (|| -> Result<Option<(i64, i64)>> {
        let mut sound_for = |j: i64,
                             pipeline: &mut Pipeline,
                             sound: &mut Duration,
                             handing: &mut Duration|
         -> Result<()> {
            let Some(mix) = mix.as_mut() else {
                return Ok(());
            };
            let until = plan.fps.frame_to_sample(j + 1, plan.sample_rate);
            let clock = Instant::now();
            let samples = mix.read_tracks((until - produced) as usize)?;
            for message in mix.unheard() {
                vidcut_media::progress::note(Note::NotHeard { message });
            }
            *sound += clock.elapsed();
            produced = until;
            let clock = Instant::now();
            pipeline.send_sound(j, samples)?;
            *handing += clock.elapsed();
            Ok(())
        };
        let tell = |j: i64, video: Option<&VideoIn>, progress: &mut dyn FnMut(Progress)| {
            progress(Progress {
                frames: j + 1,
                total: plan.frames,
                elapsed: control.active_elapsed(started),
                pass: runs,
                passes: runs,
                measuring: false,
                gpu_frames: gpu_drawn.load(Ordering::Relaxed),
                gpu_decoded: video.map_or(0, |v| v.frames.gpu_decoded()),
                copied: vidcut_media::copies::counted(),
                stage: None,
            })
        };
        let mut j = 0;
        if let Some((k, tb)) = kept.as_mut().zip(out_stream_tb) {
            loop {
                let next = k.next(tb)?;
                let until = next.as_ref().map_or(k.frames, |(at, _)| at + 1);
                let last = next.is_none();
                if let Some((at, packet)) = next {
                    let clock = Instant::now();
                    pipeline.send_packet(at, packet)?;
                    handing += clock.elapsed();
                }
                while j < until {
                    if let Some(target) = control.rewound()? {
                        return Ok(Some((target, j)));
                    }
                    sound_for(j, &mut pipeline, &mut sound, &mut handing)?;
                    tell(j, video.as_ref(), progress);
                    j += 1;
                }
                if last {
                    break;
                }
            }
            if let Some(v) = video.as_mut() {
                v.frames.skip(k.frames)?;
            }
        }
        kept = None;
        while j < plan.frames {
            if let Some(target) = control.rewound()? {
                return Ok(Some((target, j)));
            }
            if let (Some(v), Some(c)) = (video.as_mut(), copying.as_mut())
                && let Some(mut run) = c.run_at(j, control)?
            {
                let mut until = j;
                let mut cut = false;
                while let Some(batch) = c.next(&mut run)? {
                    if let Some(target) = control.rewound()? {
                        return Ok(Some((target, until)));
                    }
                    if !std::mem::replace(&mut cut, true) {
                        pipeline.send_cut()?;
                    }
                    for (at, packet) in batch.packets {
                        let clock = Instant::now();
                        pipeline.send_packet(at, packet)?;
                        handing += clock.elapsed();
                    }
                    while until < batch.covered {
                        sound_for(until, &mut pipeline, &mut sound, &mut handing)?;
                        tell(until, Some(&*v), progress);
                        until += 1;
                    }
                }
                let end = c.end(&run);
                if end > j {
                    while until < end {
                        sound_for(until, &mut pipeline, &mut sound, &mut handing)?;
                        tell(until, Some(&*v), progress);
                        until += 1;
                    }
                    v.frames.skip(end - j)?;
                    j = end;
                    continue;
                }
            }
            if let Some(v) = video.as_mut() {
                let ready = v.next_ready()?;
                let clock = Instant::now();
                pipeline.send_picture(j, ready)?;
                handing += clock.elapsed();
            }
            sound_for(j, &mut pipeline, &mut sound, &mut handing)?;
            tell(j, video.as_ref(), progress);
            j += 1;
        }
        Ok(None)
    })();
    let clock = Instant::now();
    let (rewound, report) = match made {
        Ok(rewound) => (rewound, pipeline.finish()?),
        Err(e) => return Err(pipeline.abandon(e)),
    };
    if let Some((target, written)) = rewound {
        let one_file = more.is_empty() && !settings.container.image_sequence() && runs == 1;
        return Ok(Outcome::Rewound {
            target,
            written: if one_file { written } else { 0 },
            kept: kept.map(|k| k.from),
        });
    }
    handing += clock.elapsed();
    let spent = report.spent;
    let decoding = video
        .as_ref()
        .map_or(Duration::ZERO, |v| v.frames.decoding_time());
    let parts = report.parts;
    let total = looped.elapsed();
    let other = total.saturating_sub(decoding + sound + handing);
    let s = |d: Duration| d.as_secs_f64();
    vidcut_log::debug!(
        "{} frames in {:.2} s. Export thread: decoding {:.2} s, sound {:.2} s, \
         waiting for the draw thread {:.2} s, other {:.2} s. Draw thread: waiting for frames \
         {:.2} s, drawing {:.2} s (picture in {:.2} s, draw {:.2} s, waiting for an output \
         buffer {:.2} s, output planes {:.2} s), upload {:.2} s, waiting for the encoder's \
         thread {:.2} s. Encoder's thread: waiting for frames {:.2} s, waiting for the draw \
         {:.2} s (the GPU {:.2} s, the copy to the encoder {:.2} s), video {:.2} s, \
         sound {:.2} s, end {:.2} s",
        plan.frames,
        s(total),
        s(decoding),
        s(sound),
        s(handing),
        s(other),
        s(report.waiting),
        s(report.drawing),
        s(parts.picture_in),
        s(parts.draw),
        s(parts.buffer),
        s(parts.planes),
        s(report.feeding),
        s(report.handing),
        s(spent.waiting),
        s(spent.draws),
        s(spent.gpu),
        s(spent.copy),
        s(spent.video),
        s(spent.sound),
        s(spent.end)
    );
    let rounded = settings.video.as_ref().and_then(|v| {
        v.rounded(timeline).or_else(|| {
            let encoder = video.as_ref().map(|m| m.name.as_str())?;
            let r = rounded_by_encoder(part, v.written_size(timeline), encoder)?;
            vidcut_media::progress::note(Note::Rounded(r.clone()));
            Some(r)
        })
    });
    let gpu_frames = report.gpu_frames;
    let gpu_decoded = video.as_ref().map_or(0, |v| v.frames.gpu_decoded());
    let sources = video
        .as_ref()
        .map_or_else(Vec::new, |v| v.frames.sources().to_vec());
    let more_memory = report.more_through_memory;
    let seconds = control.active_elapsed(started).as_secs_f64();
    let mut reports = vec![Report {
        output: settings.first_file(output, numbering),
        frames: plan.frames,
        samples: if audio_encoder.is_some() {
            plan.samples()
        } else {
            0
        },
        gpu_frames,
        gpu_decoded,
        through_memory: report.through_memory,
        tried: tried_encoders,
        sources: sources.clone(),
        passes: video.as_ref().map(|v| v.passes.count()),
        video_encoder: video.map(|v| v.name),
        audio_encoder,
        seconds,
        loudness: normalized.clone(),
        widened,
        color: None,
        metadata: None,
        copies: Default::default(),
        subtitle_streams,
        burned_in: burned_in.clone(),
        rounded,
        bypass: bypass_note.map(|n| BypassNote {
            frames: copying.as_ref().map_or(0, bypass::Copying::copied),
            ..n
        }),
    }];
    for (i, (f, t)) in facts.into_iter().zip(more).enumerate() {
        let rounded = t.settings.video.as_ref().and_then(|v| {
            v.rounded(timeline)
                .or_else(|| rounded_by_encoder(t.part, v.written_size(timeline), &f.name))
        });
        let hears = f.audio_encoder.is_some();
        reports.push(Report {
            output: t.settings.first_file(t.output, t.numbering),
            frames: plan.frames,
            samples: if hears { plan.samples() } else { 0 },
            gpu_frames,
            gpu_decoded,
            through_memory: more_memory.get(i).cloned().flatten(),
            tried: f.tried,
            sources: sources.clone(),
            passes: Some(f.passes.count()),
            video_encoder: Some(f.name),
            audio_encoder: f.audio_encoder,
            seconds,
            loudness: if hears {
                normalized.clone()
            } else {
                Vec::new()
            },
            widened: f.widened,
            color: None,
            metadata: None,
            copies: Default::default(),
            subtitle_streams: f.subtitle_streams,
            burned_in: (t.data_burn_in == DataBurnIn::SameAsProject)
                .then(|| burned_in.clone())
                .flatten(),
            rounded,
            bypass: None,
        });
    }
    Ok(Outcome::Done(reports))
}

struct Target<'a> {
    settings: &'a ExportSettings,
    part: &'a Path,
    output: &'a Path,
    numbering: &'a Numbering,
    data_burn_in: DataBurnIn,
    hdr10plus_shots: Option<&'a [ShotHdr10Plus]>,
}

fn none_opened(mut failed: Vec<(Option<String>, Error)>) -> Error {
    if failed.len() == 1 {
        return failed.remove(0).1;
    }
    let why: Vec<String> = failed
        .iter()
        .map(|(name, e)| tried(name.as_deref(), e).text())
        .collect();
    Error::Invalid(format!("no video encoder would open: {}", why.join("; ")))
}

fn about(path: &Path, e: Error) -> Error {
    let at = |m: String| format!("{}: {m}", path.display());
    match e {
        Error::Invalid(m) => Error::Invalid(at(m)),
        Error::Missing(m) => Error::Missing(at(m)),
        Error::Ffmpeg { context, source } => Error::Ffmpeg {
            context: at(context),
            source,
        },
        Error::Io(e) => Error::Invalid(at(e.to_string())),
    }
}

pub type LoudnessTracks = (Vec<(usize, u16)>, u32);

pub fn loudness_tracks(
    plan: &RenderPlan,
    settings: &ExportSettings,
) -> Result<Option<LoudnessTracks>> {
    validate(settings).map_err(|e| Error::Invalid(e.message))?;
    let Some(a) = &settings.audio else {
        return Ok(None);
    };
    let tracks = output_tracks(plan, a)?;
    if a.loudness.is_none() || !tracks.iter().any(|t| t.2) {
        return Ok(None);
    }
    let mut heard = Vec::with_capacity(tracks.len());
    for &(bus, channels, _) in &tracks {
        let spec = encode::resolve_audio(a, plan.sample_rate, channels)?;
        if spec.rate != plan.sample_rate {
            return Err(Error::Invalid(format!(
                "plan is at {} Hz but the audio encoder runs at {} Hz",
                plan.sample_rate, spec.rate
            )));
        }
        heard.push((bus, spec.channels));
    }
    let declick = if settings.declick { DECLICK_MS } else { 0 };
    Ok(Some((heard, declick)))
}

fn output_tracks(plan: &RenderPlan, a: &AudioSettings) -> Result<Vec<(usize, u16, bool)>> {
    let list = a.tracks();
    let mut tracks = vec![(plan.bus, plan.channels, list[0].normalize)];
    for t in list.iter().skip(1) {
        let bus = (plan.buses.iter().position(|b| b.id.bus() == Some(t.bus)))
            .ok_or_else(|| Error::Invalid(format!("no bus {} for an output track", t.bus)))?;
        let all = u16::try_from(plan.buses[bus].format.channels()).unwrap_or(u16::MAX);
        tracks.push((bus, t.channels.unwrap_or(all), t.normalize));
    }
    Ok(tracks)
}

fn open_audio(
    spec: AudioEncoder,
    plan: &RenderPlan,
    bus: usize,
    octx: &mut format::context::Output,
    global_header: bool,
    stream: usize,
    rate: u32,
) -> Result<AudioOut> {
    let codec = encoder::find_by_name(&spec.name)
        .ok_or_else(|| Error::Invalid(format!("no {}", spec.name)))?;
    let mut ctx = ffmpeg::codec::context::Context::new_with_codec(codec)
        .encoder()
        .audio()
        .ctx(|| format!("creating {}", spec.name))?;
    let format = plan.buses.get(bus).map(|b| b.format);
    let track = vidcut_media::sound::track_mask(format, spec.channels);
    let layout = encode::written_layout(&spec.name, track);
    ctx.set_rate(spec.rate as i32);
    ctx.set_channel_layout(vidcut_media::sound::layout_of(layout));
    ctx.set_format(spec.sample);
    ctx.set_time_base(ffmpeg::Rational(1, spec.rate as i32));
    if let Some(b) = spec.bitrate {
        ctx.set_bit_rate(b as usize);
    }
    if spec.name == "pcm_s24le" || spec.name == "flac" {
        unsafe { (*ctx.as_mut_ptr()).bits_per_raw_sample = 24 };
    }
    if spec.name == "opus" {
        unsafe {
            (*ctx.as_mut_ptr()).strict_std_compliance = ffmpeg::ffi::FF_COMPLIANCE_EXPERIMENTAL
        };
    }
    if global_header {
        ctx.set_flags(ffmpeg::codec::Flags::GLOBAL_HEADER);
    }
    let encoder = ctx.open_as(codec).ctx(|| {
        format!(
            "opening {} with {} channels",
            spec.name,
            layout.count_ones()
        )
    })?;
    let mut ost = octx
        .add_stream(codec)
        .ctx(|| "adding audio stream".into())?;
    ost.set_parameters(&encoder);
    ost.set_time_base(ffmpeg::Rational(1, spec.rate as i32));
    let frame_size = match encoder.frame_size() {
        0 => 1024,
        n => n as usize,
    };
    Ok(AudioOut {
        encoder,
        spec,
        track,
        layout,
        stream,
        stream_tb: ffmpeg::Rational(1, rate as i32),
        frame_size,
        fifo: Vec::new(),
        sent: 0,
    })
}

fn can_mux_timecode(tc: &str, fps: Rational) -> bool {
    let Ok(raw) = std::ffi::CString::new(tc) else {
        return false;
    };
    let mut parsed = std::mem::MaybeUninit::<ffi::AVTimecode>::zeroed();
    let rate = ffmpeg_rate(fps);
    let av_rate = ffi::AVRational {
        num: rate.numerator(),
        den: rate.denominator(),
    };
    // SAFETY: `parsed` is valid writable storage and `raw` is a NUL-terminated string.
    unsafe {
        ffi::av_timecode_init_from_string(
            parsed.as_mut_ptr(),
            av_rate,
            raw.as_ptr(),
            std::ptr::null_mut(),
        ) >= 0
    }
}

fn set_timecode(
    octx: &mut format::context::Output,
    settings: &ExportSettings,
    numbering: &Numbering,
    fps: Rational,
) {
    if !numbering.timecode || numbering.record < 0 || settings.video.is_none() {
        return;
    }
    if !matches!(
        settings.container,
        Container::Mp4 | Container::Mov | Container::Mkv
    ) {
        return;
    }
    let tc = vidcut_project::time::format_timecode(numbering.record, fps, 0, numbering.drop_frame);
    if matches!(settings.container, Container::Mp4 | Container::Mov) && !can_mux_timecode(&tc, fps)
    {
        return;
    }
    let mut tags = ffmpeg::Dictionary::new();
    tags.set("timecode", &tc);
    octx.set_metadata(tags);
}

fn write_header(octx: &mut format::context::Output, settings: &ExportSettings) -> Result<()> {
    let mut opts = ffmpeg::Dictionary::new();
    if matches!(settings.container.muxer(), "mp4" | "mov" | "ipod") {
        opts.set("movflags", "+faststart");
        if settings
            .video
            .as_ref()
            .is_some_and(|v| v.hdr_metadata.dolby_vision())
        {
            opts.set("strict", "unofficial");
        }
    }
    octx.write_header_with(opts)
        .ctx(|| "writing header".into())?;
    Ok(())
}

struct MoreMade {
    writer: Writer,
    facts: MoreFacts,
}

struct MoreFacts {
    name: String,
    passes: encode::Passes,
    tried: Vec<Tried>,
    subtitle_streams: Vec<StreamNote>,
    audio_encoder: Option<String>,
    widened: Vec<String>,
}

fn open_more(
    plan: &RenderPlan,
    t: &Target,
    available: &Availability,
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
    subs: &Subtitles,
    drawn: (u32, u32),
    ranks: &vidcut_render::light::RanksCache,
) -> Result<(MoreMade, Feed, video::MoreOut)> {
    let fps = ffmpeg_rate(plan.fps);
    let times = (fps.invert(), Some(fps));
    let v = (t.settings.video.as_ref())
        .ok_or_else(|| Error::Invalid("a more output needs video".into()))?;
    let mut octx = format::output_as(t.part, t.settings.container.muxer())
        .ctx(|| format!("creating {}", t.output.display()))?;
    let global_header = octx.format().flags().contains(format::Flags::GLOBAL_HEADER);
    let (w, h) = v.written_size((plan.width, plan.height));
    let only = encode::Pass::Only;
    let mut failed: Vec<(Option<String>, Error)> = Vec::new();
    let mut opened = None;
    for candidate in encode::video_encoders(v, available) {
        let mut enc = match candidate {
            Ok(enc) if enc.passes.runs() == 2 => {
                let e = Error::Invalid("a more output runs in one pass".into());
                failed.push((Some(enc.name.clone()), e));
                continue;
            }
            Ok(enc) => enc,
            Err(e) => {
                failed.push((None, e));
                continue;
            }
        };
        enc.output_space = plan.output_space(enc.hdr);
        if let Some((device, frames)) = gpu_output(&enc, w, h)
            && let Ok(o) = encode::open_video(
                &enc,
                w,
                h,
                times,
                global_header,
                Some(frames.as_ptr()),
                None,
                only,
            )
        {
            opened = Some((enc, o, Some((device, frames))));
            break;
        }
        let shared = decoder.filter(|d| encode::shares(enc.kind, enc.device.as_deref(), d));
        match encode::open_video(&enc, w, h, times, global_header, None, shared, only) {
            Ok(o) => {
                opened = Some((enc, o, None));
                break;
            }
            Err(e) => failed.push((Some(enc.name.clone()), e)),
        }
    }
    let Some((enc, (encoder, vaapi), gpu)) = opened else {
        return Err(none_opened(failed));
    };
    let tried_encoders = failed
        .iter()
        .map(|(name, e)| tried(name.as_deref(), e))
        .collect();
    let id = encoder.id();
    let handoff = encode::handoff_of(enc.kind, gpu, vaapi.as_ref())?;
    let mut ost = octx
        .add_stream(encoder::find_by_name(&enc.name))
        .ctx(|| "adding video stream".into())?;
    ost.set_parameters(&encoder);
    let inject_dv = enc.dynamic.dolby_vision
        && !encode::native_dolby_vision(&enc.name)
        && matches!(id, ffmpeg::codec::Id::HEVC | ffmpeg::codec::Id::AV1);
    if inject_dv && let Some(hdr) = enc.hdr {
        let rate = f64::from(fps.numerator()) / f64::from(fps.denominator().max(1));
        // SAFETY: `ost` is a newly added video stream before `write_header`.
        unsafe {
            vidcut_media::dovi::attach_stream_config(ost.as_mut_ptr(), id, hdr, (w, h), rate)?;
        }
    }
    ost.set_time_base(fps.invert());
    ost.set_avg_frame_rate(fps);
    let pixel = match handoff {
        Some(video::Handoff::Cuda(..)) => gpu_pixel(&enc),
        _ => enc.pixel,
    };
    let (hdr10plus, dolby_vision_out, dv_feed) = dynamic_parts(&enc, id, inject_dv);
    let feed = Feed {
        vaapi,
        metadata: enc.metadata,
        hdr10plus: hdr10plus.is_some(),
        hdr10plus_shots: t.hdr10plus_shots.map(<[ShotHdr10Plus]>::to_vec),
        dolby_vision: dv_feed,
        meter: None,
        ranks: ranks.clone(),
    };
    let mut out_dynamic = enc.dynamic;
    if t.hdr10plus_shots.is_some() {
        out_dynamic.hdr10plus = false;
    }
    let out = video::MoreOut {
        pixel,
        target: enc.output_space,
        written: ((w, h) != drawn).then_some((w, h)),
        alpha: v.alpha.then_some(v.alpha_mode),
        handoff,
        dynamic: out_dynamic,
        burn_in: t.data_burn_in != DataBurnIn::None,
    };
    let files = match t.settings.container.image_sequence() {
        true => Some(FrameFiles::new(
            t.settings,
            t.output,
            t.numbering.clone(),
            plan.fps,
            (w, h),
        )?),
        false => None,
    };
    let mut video_out = VideoOut {
        encoder: Some(encoder),
        cut: None,
        last_dts: None,
        enc_tb: fps.invert(),
        stream_tb: fps.invert(),
        name: enc.name.clone(),
        metadata: enc.metadata,
        hdr10plus,
        dolby_vision: dolby_vision_out,
        codec: id,
        kind: enc.kind,
        files,
    };
    let mut audio = Vec::new();
    if let Some(a) = &t.settings.audio {
        for (k, &(bus, channels, _)) in output_tracks(plan, a)?.iter().enumerate() {
            let spec = encode::resolve_audio(a, plan.sample_rate, channels)?;
            let rate = plan.sample_rate;
            let out = open_audio(spec, plan, bus, &mut octx, global_header, 1 + k, rate)?;
            audio.push(out);
        }
    }
    let mut subtitles = Vec::new();
    let mut subtitle_streams = Vec::new();
    for track in &subs.streams {
        let (out, note) = SubtitleOut::add(&mut octx, track, plan.fps)?;
        subtitles.push(out);
        subtitle_streams.push(note);
    }
    set_timecode(&mut octx, t.settings, t.numbering, plan.fps);
    write_header(&mut octx, t.settings)?;
    video_out.stream_tb = octx.stream(0).expect("video stream").time_base();
    for a in &mut audio {
        a.stream_tb = octx.stream(a.stream).expect("audio stream").time_base();
    }
    for s in &mut subtitles {
        s.opened(&octx);
    }
    let facts = MoreFacts {
        name: enc.name,
        passes: enc.passes,
        tried: tried_encoders,
        subtitle_streams,
        audio_encoder: audio.first().map(|a| a.spec.name.clone()),
        widened: audio.iter().filter_map(AudioOut::widened).collect(),
    };
    let writer = Writer {
        octx,
        video: Some(video_out),
        audio,
        subtitles,
    };
    Ok((MoreMade { writer, facts }, feed, out))
}

fn plan_copies(
    plan: &RenderPlan,
    v: &VideoSettings,
    enc: &encode::VideoEncoder,
    codec: ffmpeg::codec::Id,
    (drawn, written): ((u32, u32), (u32, u32)),
    burned: &[subtitles::Cue],
) -> (Option<bypass::Copying>, Option<BypassNote>) {
    if !v.bypass_reencode {
        return (None, None);
    }
    let why_not = if plan.output_lut.is_some() {
        Some("the timeline has an output LUT")
    } else if (plan.timeline_grade.as_ref()).is_some_and(Grade::is_active) {
        Some("the timeline has a grade")
    } else if enc.dynamic.hdr10plus || enc.dynamic.dolby_vision {
        Some("the output gets HDR10+ or Dolby Vision metadata")
    } else if plan.colors != enc.output_space {
        Some("the timeline colors are not those of the output")
    } else if drawn != written || written != (plan.width, plan.height) {
        Some("the output size is not the timeline size")
    } else {
        None
    };
    if let Some(why) = why_not {
        let note = BypassNote {
            frames: 0,
            why_not: Some(why.into()),
            refused: Vec::new(),
        };
        return (None, Some(note));
    }
    let out = bypass::Output {
        codec,
        profile: enc.chosen.profile.as_deref(),
        pixel: enc.pixel,
        size: written,
        colors: enc.output_space,
        alpha: v.alpha.then_some(v.alpha_mode),
    };
    let (copying, refused) = bypass::Copying::new(plan, &out, burned);
    let note = BypassNote {
        frames: 0,
        why_not: None,
        refused,
    };
    (copying, Some(note))
}

fn rounded_by_encoder(part: &Path, asked: (u32, u32), encoder: &str) -> Option<Rounded> {
    if asked.0.is_multiple_of(2) && asked.1.is_multiple_of(2) {
        return None;
    }
    let v = vidcut_media::probe::probe(part, None).ok()?.video?;
    let written = (v.width, v.height);
    (written != asked).then(|| Rounded::by_encoder(asked, written, encoder))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_project::export::{AudioSettings, VideoCodec};

    fn cpu_settings(container: Container, codec: VideoCodec) -> ExportSettings {
        let mut video = VideoSettings::new(codec, EncoderChoice::Cpu);
        video.width = Some(16);
        video.height = Some(16);
        ExportSettings {
            container,
            video: Some(video),
            audio: Option::<AudioSettings>::None,
            declick: true,
            render_speed: None,
        }
    }

    fn mux_one_frame(out: &Path, settings: &ExportSettings, numbering: &Numbering, fps: Rational) {
        vidcut_media::init();
        let rate = ffmpeg_rate(fps);
        let mut octx = format::output_as(out, settings.container.muxer()).unwrap();
        let global_header = octx.format().flags().contains(format::Flags::GLOBAL_HEADER);
        let codec = encoder::find_by_name("mpeg4").unwrap();
        let mut ost = octx.add_stream(codec).unwrap();
        let mut ctx = ffmpeg::codec::context::Context::new_with_codec(codec)
            .encoder()
            .video()
            .unwrap();
        ctx.set_width(16);
        ctx.set_height(16);
        ctx.set_format(format::Pixel::YUV420P);
        ctx.set_time_base(rate.invert());
        ctx.set_frame_rate(Some(rate));
        if global_header {
            ctx.set_flags(ffmpeg::codec::Flags::GLOBAL_HEADER);
        }
        let mut enc = ctx.open_as(codec).unwrap();
        ost.set_parameters(&enc);
        ost.set_time_base(rate.invert());
        ost.set_avg_frame_rate(rate);
        set_timecode(&mut octx, settings, numbering, fps);
        write_header(&mut octx, settings).unwrap();
        let stream_tb = octx.stream(0).unwrap().time_base();
        let mut frame = ffmpeg::frame::Video::new(format::Pixel::YUV420P, 16, 16);
        frame.set_pts(Some(0));
        enc.send_frame(&frame).unwrap();
        enc.send_eof().unwrap();
        let mut pkt = ffmpeg::Packet::empty();
        while enc.receive_packet(&mut pkt).is_ok() {
            pkt.set_stream(0);
            pkt.rescale_ts(rate.invert(), stream_tb);
            pkt.write_interleaved(&mut octx).unwrap();
        }
        octx.write_trailer().unwrap();
    }

    #[test]
    fn set_timecode_writes_movie_timecode_and_omits_it_when_disabled() {
        let dir = tempfile::tempdir().unwrap();
        let fps = Rational::new(24, 1).unwrap();
        for (container, codec, file, record, tc_on, expected) in [
            (
                Container::Mov,
                VideoCodec::Prores,
                "with_tc.mov",
                173040,
                true,
                Some("02:00:10:00"),
            ),
            (
                Container::Mov,
                VideoCodec::Prores,
                "no_tc.mov",
                173040,
                false,
                None,
            ),
            (
                Container::Mp4,
                VideoCodec::H264,
                "with_tc.mp4",
                172800,
                true,
                Some("02:00:00:00"),
            ),
            (
                Container::Mkv,
                VideoCodec::H264,
                "with_tc.mkv",
                86400,
                true,
                Some("01:00:00:00"),
            ),
        ] {
            let out = dir.path().join(file);
            let settings = cpu_settings(container, codec);
            let mut n = settings.numbering(record, false);
            n.timecode = tc_on;
            mux_one_frame(&out, &settings, &n, fps);
            let probed = vidcut_media::probe::probe(&out, None).unwrap();
            assert_eq!(probed.timecode.as_deref(), expected, "container {file}");
        }
    }

    #[test]
    fn frame_files_applies_separator_suffix_and_omits_exr_timecode_when_disabled() {
        let dir = tempfile::tempdir().unwrap();
        let fps = Rational::new(24, 1).unwrap();
        let settings = cpu_settings(Container::Exr, VideoCodec::Exr);
        let with_tc = Numbering {
            first: 86400,
            record: 86400,
            drop_frame: false,
            timecode: true,
            separator: "_",
            suffix: "_v2".into(),
        };
        let mut files = FrameFiles::new(
            &settings,
            &dir.path().join("stem1.exr"),
            with_tc,
            fps,
            (1, 1),
        )
        .unwrap();
        files.write(&ffmpeg::Packet::copy(&[0; 12])).unwrap();
        files.keep().unwrap();
        let first = dir.path().join("stem1_00086400_v2.exr");
        let meta = ::exr::meta::MetaData::read_from_file(&first, false).unwrap();
        assert!(meta.headers[0].shared_attributes.time_code.is_some());

        let no_tc = Numbering {
            first: 1,
            record: 86400,
            drop_frame: false,
            timecode: false,
            separator: ".",
            suffix: String::new(),
        };
        let mut files = FrameFiles::new(
            &settings,
            &dir.path().join("clip_o0.exr"),
            no_tc,
            fps,
            (1, 1),
        )
        .unwrap();
        files.write(&ffmpeg::Packet::copy(&[0; 12])).unwrap();
        files.keep().unwrap();
        let second = dir.path().join("clip_o0.00000001.exr");
        let meta = ::exr::meta::MetaData::read_from_file(&second, false).unwrap();
        assert!(meta.headers[0].shared_attributes.time_code.is_none());
    }

    #[test]
    fn choose_metadata_ignores_hdr_source_meta_on_sdr_range_timelines() {
        use vidcut_plan::render::VideoPiece;
        use vidcut_project::export::{HdrMetadata, HdrMode};
        use vidcut_project::model::{Hdr, TimelineSpace};

        let mut settings = cpu_settings(Container::Mp4, VideoCodec::Hevc);
        let v = settings.video.as_mut().unwrap();
        v.hdr = HdrMode::Pq;
        v.hdr_metadata = HdrMetadata::Auto;
        let hdr_meta = PieceMeta {
            hdr: Some(Hdr::Pq),
            hdr10plus: true,
            ..PieceMeta::default()
        };
        let make_plan = |colors: TimelineSpace| RenderPlan {
            fps: Rational::new(24, 1).unwrap(),
            width: 1920,
            height: 1080,
            sample_rate: 48000,
            channels: 2,
            frames: 24,
            video: vec![VideoPiece::Source {
                media: Some(vidcut_project::model::NextIds::first().alloc_media()),
                path: "/media/hdr.mp4".into(),
                origin: 0.0,
                source_frame: 0,
                phase: 0.0,
                per_frame: Rational::one(),
                media_frames: None,
                frames: 24,
                image: None,
                pace: Default::default(),
                color_space: Default::default(),
                alpha_mode: Default::default(),
                upscale: Default::default(),
                retime: Default::default(),
                placed: Vec::new(),
                cache: Default::default(),
                excluded: false,
                made: None,
                input_lut: None,
                camera_raw: None,
            }],
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: 0,
            range: (0, 24),
            lead: 0,
            name: "tl".into(),
            colors,
            output_colors: Some(TimelineSpace::Pq),
            output_lut: None,
            timeline_grade: None,
            fields: false,
            fonts: Vec::new(),
            resize_filter: Default::default(),
        };
        for space in [
            TimelineSpace::Sdr,
            TimelineSpace::P3D65,
            TimelineSpace::P3D65Gamma24,
            TimelineSpace::P3Dci,
            TimelineSpace::P3D60,
            TimelineSpace::Rec2020,
        ] {
            let plan = make_plan(space);
            let mut called = false;
            let choice = choose_metadata(&plan, &settings, |_| {
                called = true;
                hdr_meta
            })
            .unwrap();
            assert!(!called, "{space:?} should not inspect HDR source meta");
            assert_eq!(choice.mode, HdrMetadata::Static, "{space:?}");
        }
        let pq_choice =
            choose_metadata(&make_plan(TimelineSpace::Pq), &settings, |_| hdr_meta).unwrap();
        assert_eq!(pq_choice.mode, HdrMetadata::Hdr10plus);
    }

    #[test]
    fn track_loudness_skips_tracks_with_normalize_off() {
        let measured = vidcut_project::analysis::Loudness {
            integrated: -20.0,
            range: 4.0,
            momentary_max: -16.0,
            short_max: -18.0,
            true_peak: -10.0,
            sample_peak: -10.0,
        };
        let applied = track_loudness(Some(-14.0), true, Some(&measured)).unwrap();
        assert_eq!(applied.measured, Some(-20.0));
        assert_eq!(applied.gain_db, 6.0);
        assert_eq!(applied.loudness, Some(-14.0));
        assert_eq!(applied.true_peak, Some(-4.0));
        assert_eq!(track_loudness(Some(-14.0), false, Some(&measured)), None);
        assert_eq!(track_loudness(None, true, Some(&measured)), None);
    }

    fn pq_rgb(v: f32) -> frame::Video {
        let mut f = frame::Video::new(format::Pixel::GBRPF32LE, 4, 4);
        // SAFETY: sets PQ BT.2020 tags on freshly created CPU test frame.
        unsafe {
            let raw = f.as_mut_ptr();
            (*raw).color_primaries = ffi::AVColorPrimaries::AVCOL_PRI_BT2020;
            (*raw).color_trc = ffi::AVColorTransferCharacteristic::AVCOL_TRC_SMPTE2084;
            (*raw).colorspace = ffi::AVColorSpace::AVCOL_SPC_BT2020_NCL;
            (*raw).color_range = ffi::AVColorRange::AVCOL_RANGE_JPEG;
        }
        for plane in 0..3 {
            let stride = f.stride(plane);
            let data = f.data_mut(plane);
            for y in 0..4 {
                for x in 0..4 {
                    data[y * stride + 4 * x..y * stride + 4 * x + 4]
                        .copy_from_slice(&v.to_ne_bytes());
                }
            }
        }
        f
    }

    #[test]
    fn made_shots_aggregates_per_shot_hdr10plus_independently() {
        let ranges = [(0i64, 2i64), (2i64, 4i64)];
        let measured = vidcut_render::light::made_shots(&ranges, |give| {
            for (j, val) in [(0, 0.2f32), (1, 0.2), (2, 0.75), (3, 0.75)] {
                if !give((j, pq_rgb(val))) {
                    return Ok(false);
                }
            }
            Ok(true)
        })
        .unwrap();
        assert_eq!(measured.len(), 2);
        assert!(measured[1].average_maxrgb > measured[0].average_maxrgb * 10.0);
        let shots = vec![
            ShotHdr10Plus {
                start: 0,
                end: 2,
                t35: measured[0].t35(),
            },
            ShotHdr10Plus {
                start: 2,
                end: 4,
                t35: measured[1].t35(),
            },
        ];
        assert_eq!(shot_t35(&shots, 0), Some(shots[0].t35.clone()));
        assert_eq!(shot_t35(&shots, 1), Some(shots[0].t35.clone()));
        assert_eq!(shot_t35(&shots, 2), Some(shots[1].t35.clone()));
        assert_eq!(shot_t35(&shots, 3), Some(shots[1].t35.clone()));
    }

    #[test]
    fn feed_makes_missing_dolby_vision_and_keeps_the_light_of_a_source() {
        let mut feed = Feed {
            vaapi: None,
            metadata: Default::default(),
            hdr10plus: false,
            hdr10plus_shots: None,
            dolby_vision: Some(DvFeed {
                hdr: Hdr::Pq,
                mastering: None,
                extract_rpu: true,
            }),
            meter: None,
            ranks: Default::default(),
        };
        let (made, _, rpu) = feed.fed(pq_rgb(0.0), 0).unwrap();
        assert!(vidcut_media::dovi::has_dolby_vision(&made));
        assert!(rpu.is_some());

        let mut kept = pq_rgb(0.75);
        vidcut_media::dovi::synthesize(
            &mut kept,
            vidcut_media::hdr::FrameLight {
                min: 0.005,
                max: 1000.0,
                average_pq: 0.5,
                ..Default::default()
            },
            Hdr::Pq,
            None,
        )
        .unwrap();
        let kept_rpu = vidcut_media::dovi::rpu_from_frame(&kept).unwrap();
        let (_, _, rpu) = feed.fed(kept, 2).unwrap();
        assert_eq!(rpu.as_deref(), Some(kept_rpu.as_slice()));
    }

    #[test]
    #[ignore]
    fn gpu_manual_hdr10plus_writes_one_set_per_shot_and_display_preset() {
        use vidcut_plan::render::Generated;
        use vidcut_project::export::{DolbyVisionDisplay, HdrMode, HdrValues};
        use vidcut_project::model::TimelineSpace;

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("shots.mp4");
        let solid = |color| VideoPiece::Generated {
            frames: 2,
            picture: Generated::SolidColor { color },
            placed: Vec::new(),
            excluded: false,
        };
        let plan = RenderPlan {
            fps: Rational::new(24, 1).unwrap(),
            width: 256,
            height: 256,
            sample_rate: 48000,
            channels: 2,
            frames: 4,
            video: vec![solid([40, 40, 40]), solid([220, 220, 220])],
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: 0,
            range: (0, 4),
            lead: 0,
            name: "shots".into(),
            colors: TimelineSpace::Pq,
            output_colors: Some(TimelineSpace::Pq),
            output_lut: None,
            timeline_grade: None,
            fields: false,
            fonts: Vec::new(),
            resize_filter: Default::default(),
        };
        let mut settings = cpu_settings(Container::Mp4, VideoCodec::Hevc);
        let v = settings.video.as_mut().unwrap();
        v.width = None;
        v.height = None;
        v.hdr = HdrMode::Pq;
        v.hdr_values = HdrValues::Manual;
        v.manual_hdr.embed = true;
        v.manual_hdr.dolby_vision_display = Some(DolbyVisionDisplay::P3_4000);
        v.manual_hdr.hdr10plus = true;
        run(
            &plan,
            &settings,
            &out,
            &Availability::default(),
            &RenderControl::default(),
            &mut |_| {},
        )
        .unwrap();

        let probed = vidcut_media::probe::probe(&out, None)
            .unwrap()
            .video
            .unwrap();
        let mastering = probed.hdr.mastering.unwrap();
        assert!((mastering.max_nits - 4000.0).abs() < 1e-3);
        assert!((mastering.min_nits - 0.005).abs() < 1e-4);

        let mut reader = vidcut_media::decode::VideoReader::open(&out).unwrap();
        let mut frames = Vec::new();
        while let Some(f) = reader.next_frame().unwrap() {
            frames.push(vidcut_media::hdr::Hdr10Plus::of_frame(&f).unwrap());
        }
        assert_eq!(frames.len(), 4);
        assert_eq!(frames[0], frames[1]);
        assert_eq!(frames[2], frames[3]);
        assert!(frames[2].average_maxrgb > frames[0].average_maxrgb);
    }

    #[test]
    #[ignore]
    fn gpu_dolby_vision_synthesizes_leading_black_and_generated_frames() {
        use vidcut_plan::render::Generated;
        use vidcut_project::export::{HdrMetadata, HdrMode};
        use vidcut_project::model::{DolbyVision, TimelineSpace};

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("dv.mp4");
        let plan = RenderPlan {
            fps: Rational::new(24, 1).unwrap(),
            width: 256,
            height: 256,
            sample_rate: 48000,
            channels: 2,
            frames: 4,
            video: vec![
                VideoPiece::Black { frames: 2 },
                VideoPiece::Generated {
                    frames: 2,
                    picture: Generated::SolidColor {
                        color: [180, 180, 180],
                    },
                    placed: Vec::new(),
                    excluded: false,
                },
            ],
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: 0,
            range: (0, 4),
            lead: 0,
            name: "dv".into(),
            colors: TimelineSpace::Pq,
            output_colors: Some(TimelineSpace::Pq),
            output_lut: None,
            timeline_grade: None,
            fields: false,
            fonts: Vec::new(),
            resize_filter: Default::default(),
        };
        let mut settings = cpu_settings(Container::Mp4, VideoCodec::Hevc);
        let v = settings.video.as_mut().unwrap();
        v.width = None;
        v.height = None;
        v.hdr = HdrMode::Pq;
        v.hdr_metadata = HdrMetadata::DolbyVision;
        run(
            &plan,
            &settings,
            &out,
            &Availability::default(),
            &RenderControl::default(),
            &mut |_| {},
        )
        .unwrap();

        let probed = vidcut_media::probe::probe(&out, None)
            .unwrap()
            .video
            .unwrap();
        assert_eq!(
            probed.hdr.dolby_vision,
            Some(DolbyVision {
                profile: 8,
                compatibility: 1
            })
        );
        let mut reader = vidcut_media::decode::VideoReader::open(&out).unwrap();
        let mut count = 0;
        while let Some(f) = reader.next_frame().unwrap() {
            assert!(vidcut_media::dovi::has_dolby_vision(&f));
            count += 1;
        }
        assert_eq!(count, 4);
    }

    #[test]
    fn checkpoint_plan_subtracts_shifted_bframe_base_pts() {
        let tb = ffmpeg::Rational(1, 24);
        let items = [
            (2, true),
            (5, false),
            (3, false),
            (4, false),
            (6, true),
            (7, false),
        ];
        let (split_idx, k, base) = super::checkpoint_plan(&items, tb, tb, 4).unwrap();
        assert_eq!((split_idx, k, base), (4, 4, 2));
        let shifted_at: Vec<i64> = items[..split_idx]
            .iter()
            .map(|&(pts, _)| (pts - base).rescale(tb, tb))
            .collect();
        assert_eq!(shifted_at, vec![0, 3, 1, 2]);
    }
}
