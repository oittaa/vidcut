use std::path::{Path, PathBuf};

use vidcut_plan::render::{RenderPlan, VideoPiece};
use vidcut_project::model::{Grade, ResizeFilter, TimelineSpace};
use vidcut_project::time::Rational;

use vidcut_draw::burn::FontSet;
use vidcut_media::error::{Error, Result};
use vidcut_media::ffmpeg::format;
use vidcut_project::image::Image;

use crate::video::{Sizes, VideoFrames};

#[derive(Clone, Default)]
pub struct Finish<'a> {
    pub colors: TimelineSpace,
    pub lut: Option<&'a Path>,
    pub grade: Option<&'a Grade>,
    pub filter: ResizeFilter,
    pub fonts: FontSet,
}

impl Finish<'_> {
    pub fn ungraded(plan: &RenderPlan) -> Self {
        Self::ungraded_cached(plan, &crate::Caches::default())
    }

    pub fn ungraded_cached(plan: &RenderPlan, caches: &crate::Caches) -> Self {
        Self {
            colors: plan.colors,
            lut: None,
            grade: None,
            filter: plan.resize_filter,
            fonts: caches.font_set(&plan.fonts),
        }
    }
}

type Opened = (Rational, Sizes, TimelineSpace, Option<PathBuf>, VideoFrames);

#[derive(Default)]
pub struct FrameReader {
    frames: Option<Opened>,
    decoder: Option<vidcut_media::hw::GpuDecoder>,
    caches: crate::Caches,
}

impl FrameReader {
    pub fn decoding_on(gpu: vidcut_media::hw::GpuDecoder) -> Self {
        Self {
            frames: None,
            decoder: Some(gpu),
            caches: crate::Caches::default(),
        }
    }

    pub fn with_caches(mut self, caches: crate::Caches) -> Self {
        self.caches = caches;
        self
    }

    pub fn rgba(
        &mut self,
        piece: &VideoPiece,
        fps: Rational,
        sizes: Sizes,
        finish: Finish<'_>,
    ) -> Result<Image> {
        vidcut_media::cancel::stop()?;
        vidcut_media::init();
        let same = matches!(&self.frames, Some((f, s, c, l, _))
            if (*f, *s, *c) == (fps, sizes, finish.colors) && l.as_deref() == finish.lut);
        if !same {
            let frames = frames_cached(
                fps,
                sizes,
                RGBA,
                finish.clone(),
                self.decoder.as_ref(),
                &self.caches,
            )?;
            self.frames = Some((
                fps,
                sizes,
                finish.colors,
                finish.lut.map(Path::to_path_buf),
                frames,
            ));
        }
        let (.., frames) = self.frames.as_mut().expect("set above");
        frames.set_timeline_grade(finish.grade);
        frames.set_resize_filter(finish.filter);
        frames.set_fonts(&finish.fonts);
        frames.read_piece(&piece.part(0, 1));
        let frame = frames
            .next_frame()?
            .ok_or_else(|| Error::Invalid("no frame to render".into()))?;
        Ok(vidcut_draw::thumbs::image(&frame))
    }
}

const RGBA: format::Pixel = format::Pixel::RGBA;

pub fn frames(
    fps: Rational,
    sizes: Sizes,
    pixel: format::Pixel,
    finish: Finish<'_>,
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
) -> Result<VideoFrames> {
    frames_cached(
        fps,
        sizes,
        pixel,
        finish,
        decoder,
        &crate::Caches::default(),
    )
}

pub fn frames_cached(
    fps: Rational,
    sizes: Sizes,
    pixel: format::Pixel,
    finish: Finish<'_>,
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
    caches: &crate::Caches,
) -> Result<VideoFrames> {
    Ok(stream_cached(fps, sizes, pixel, finish, decoder, caches)?.single_frames())
}

pub fn stream(
    fps: Rational,
    sizes: Sizes,
    pixel: format::Pixel,
    finish: Finish<'_>,
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
) -> Result<VideoFrames> {
    stream_cached(
        fps,
        sizes,
        pixel,
        finish,
        decoder,
        &crate::Caches::default(),
    )
}

pub(crate) fn stream_cached(
    fps: Rational,
    sizes: Sizes,
    pixel: format::Pixel,
    finish: Finish<'_>,
    decoder: Option<&vidcut_media::hw::GpuDecoder>,
    caches: &crate::Caches,
) -> Result<VideoFrames> {
    let frames = VideoFrames::new(&[], fps, sizes, pixel, TimelineSpace::Sdr)
        .with_caches(caches.clone())
        .with_timeline(finish.colors)
        .with_output_lut(finish.lut)?
        .with_timeline_grade(finish.grade)
        .with_resize_filter(finish.filter)
        .with_fonts(&finish.fonts);
    Ok(match decoder {
        Some(d) => frames.decode_on(d.clone()),
        None => frames,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn window(
    frames: &mut VideoFrames,
    piece: &VideoPiece,
    pos: i64,
    floor: i64,
    fps: Rational,
    min: i64,
    max: i64,
    whole_gops: bool,
) -> Result<i64> {
    let VideoPiece::Source { origin, .. } = piece else {
        return Ok(pos);
    };
    if pos <= 0 {
        return Ok(0);
    }
    let rate = fps.as_f64();
    let (mut probe, mut start) = (pos, pos);
    for i in 0..64 {
        if probe < 0 {
            break;
        }
        let Some(key) = frames.keyframe_time(&at(piece, probe, 1))? else {
            start = pos - min + 1;
            break;
        };
        let first = ((key - origin) * rate + 0.5 + 1e-6).ceil() as i64;
        let first = first.clamp(0, probe.max(0));
        if whole_gops && i > 0 && pos - first.max(floor) + 1 > max {
            break;
        }
        start = first;
        if pos - start + 1 >= min || start <= floor {
            break;
        }
        probe = start - 1;
    }
    Ok(start.max(pos - max + 1).max(floor).max(0))
}

pub fn at(piece: &VideoPiece, pos: i64, frames: i64) -> VideoPiece {
    let mut p = piece.clone();
    match &mut p {
        VideoPiece::Mix { .. } => return piece.part(0, frames),
        VideoPiece::Source {
            source_frame,
            frames: n,
            pace,
            ..
        } => {
            *source_frame = pos;
            *n = frames;
            *pace = Default::default();
        }
        VideoPiece::Black { frames: n, .. }
        | VideoPiece::Generated { frames: n, .. }
        | VideoPiece::Adjustment { frames: n, .. }
        | VideoPiece::Flat { frames: n, .. } => *n = frames,
    }
    p
}
