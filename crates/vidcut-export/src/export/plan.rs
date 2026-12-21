use std::path::{Path, PathBuf};

use vidcut_media::control::RenderControl;
use vidcut_media::error::{Error, Result};
use vidcut_media::hw::GpuDecoder;
use vidcut_plan::render::{self, RenderPlan};
use vidcut_project::export::color::ColorChoice;
use vidcut_project::export::metadata::{Measured, MetadataChoice, PieceMeta};
use vidcut_project::export::{
    EncoderChoice, ExportSettings, HdrMetadata, HdrMode, HdrValues, VideoSettings,
};
use vidcut_project::model::{MediaId, Project, SheetId, TrackKind};
use vidcut_render::Caches;
use vidcut_render::light::{Lights, Span};

use super::encode::{self, Availability, Passes};
use super::subtitles::Subtitles;
use super::{
    PictureKind, ShotHdr10Plus, choose_color, choose_metadata, makes_hdr10plus, measured_light,
    needs_output_light, output_hdr10plus_shots, output_light, probed_files, probed_kinds,
};

pub struct PlanOutput<'a> {
    pub plan: &'a RenderPlan,
    pub path: &'a Path,
    pub range: (i64, i64),
    pub clip_mode: bool,
    pub subtitles: &'a Subtitles,
    pub settings: &'a mut ExportSettings,
    pub color: &'a mut Option<ColorChoice>,
    pub metadata: &'a mut Option<MetadataChoice>,
    pub hdr10plus_shots: &'a mut Option<Vec<ShotHdr10Plus>>,
    pub more: Vec<PlanMore<'a>>,
}

pub struct PlanMore<'a> {
    pub path: &'a Path,
    pub asked: &'a ExportSettings,
    pub settings: &'a mut ExportSettings,
    pub color: &'a mut Option<ColorChoice>,
    pub metadata: &'a mut Option<MetadataChoice>,
    pub hdr10plus_shots: &'a mut Option<Vec<ShotHdr10Plus>>,
}

pub struct PlanError {
    pub path: Option<PathBuf>,
    pub error: Error,
}

impl PlanError {
    fn at(path: &Path, error: Error) -> Self {
        Self {
            path: Some(path.to_path_buf()),
            error,
        }
    }

    fn plain(error: Error) -> Self {
        Self { path: None, error }
    }
}

pub struct Measuring<'a> {
    pub decoder: Option<&'a GpuDecoder>,
    pub control: &'a RenderControl,
    pub caches: &'a Caches,
    pub progress: &'a mut dyn FnMut(f64),
}

pub struct AutoChoices {
    pub encoder: Vec<String>,
    pub passes: Vec<Passes>,
    pub bit_depth: Vec<u8>,
    pub hdr: Vec<HdrMode>,
    pub metadata: Vec<HdrMetadata>,
}

fn picture_kind(p: &Project, piece: &render::VideoPiece) -> PictureKind {
    let render::VideoPiece::Source { media, .. } = piece else {
        return PictureKind::default();
    };
    (media.and_then(|id| p.media(id)))
        .and_then(|m| m.video_as_read())
        .map_or(PictureKind::default(), |v| PictureKind {
            hdr: v.hdr,
            depth: vidcut_media::probe::pixel_depth(&v.pix_fmt),
        })
}

fn piece_meta(p: &Project, piece: &render::VideoPiece) -> PieceMeta {
    let render::VideoPiece::Source { media, .. } = piece else {
        return PieceMeta::default();
    };
    (media.and_then(|id| p.media(id)))
        .and_then(|m| m.video_as_read())
        .map_or(PieceMeta::default(), |v| PieceMeta {
            hdr: v.hdr,
            mastering: v.mastering,
            light: v.light,
            hdr10plus: v.hdr10plus,
            dolby_vision: v.dolby_vision,
            measured: Measured::No,
        })
}

fn fill_hdr_metadata(
    p: &mut Project,
    ids: &[MediaId],
    open_decoder: &mut dyn FnMut() -> Option<GpuDecoder>,
) {
    let mut decoder = None;
    for &id in ids {
        let Some(m) = p.media.get_mut(id) else {
            continue;
        };
        let Some(v) = m.info.video.as_mut() else {
            continue;
        };
        let bare = v.hdr.is_some()
            && v.mastering.is_none()
            && v.light.is_none()
            && !v.hdr10plus
            && v.dolby_vision.is_none();
        if !bare || m.sequence.is_some() || !m.color_space.is_tagged() {
            continue;
        }
        let decoder = decoder.get_or_insert_with(&mut *open_decoder);
        if let Some(probed) = vidcut_media::probe::probe(&m.path, decoder.as_ref())
            .ok()
            .and_then(|i| i.video)
        {
            v.mastering = probed.hdr.mastering;
            v.light = probed.hdr.light;
            v.hdr10plus = probed.hdr.hdr10plus;
            v.dolby_vision = probed.hdr.dolby_vision;
        }
    }
}

pub fn choose_colors(
    asked: &ExportSettings,
    outputs: &mut [PlanOutput<'_>],
    p: &Project,
    sheet_id: &SheetId,
    available: &Availability,
    measure: Option<Measuring<'_>>,
    open_decoder: &mut dyn FnMut() -> Option<GpuDecoder>,
) -> std::result::Result<(), PlanError> {
    let lights = Lights::default();
    let todo = choose_once(asked, outputs, p, available, &lights, false, open_decoder);
    let Some(mut m) = measure else {
        return Ok(());
    };
    if !todo.is_empty() {
        measure_spans(&todo, &lights, &mut m).map_err(PlanError::plain)?;
        choose_once(asked, outputs, p, available, &lights, true, open_decoder);
    }
    measure_outputs(outputs, p, sheet_id, available, &mut m)
}

pub fn primary_shots(p: &Project, sheet_id: &SheetId, range: (i64, i64)) -> Vec<(i64, i64)> {
    let (start, end) = range;
    if end <= start {
        return Vec::new();
    }
    let len = end - start;
    let mut cuts = vec![0i64, len];
    for t in p.tracks(sheet_id) {
        if t.kind != TrackKind::Video || !t.video_enabled {
            continue;
        }
        for c in &t.clips {
            if !c.enabled || c.is_adjustment() || c.title().is_some() {
                continue;
            }
            if c.end() <= start || c.start >= end {
                continue;
            }
            cuts.push((c.start - start).clamp(0, len));
            cuts.push((c.end() - start).clamp(0, len));
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .filter(|w| w[1] > w[0])
        .map(|w| (w[0], w[1]))
        .collect()
}

fn measure_outputs(
    outputs: &mut [PlanOutput<'_>],
    p: &Project,
    sheet_id: &SheetId,
    available: &Availability,
    m: &mut Measuring<'_>,
) -> std::result::Result<(), PlanError> {
    enum Work {
        Light,
        Shots,
    }
    let needs_light = |plan: &RenderPlan, s: &ExportSettings, c: bool| {
        c && s
            .video
            .as_ref()
            .is_some_and(|v| needs_output_light(plan, v))
    };
    let needs_shots = |meta: Option<&MetadataChoice>| {
        meta.is_some_and(|c| c.values == HdrValues::Manual && c.mode.hdr10plus())
    };
    let mut todo: Vec<(usize, Option<usize>, Work)> = Vec::new();
    for (i, o) in outputs.iter().enumerate() {
        if needs_light(o.plan, o.settings, o.metadata.is_some()) {
            todo.push((i, None, Work::Light));
        }
        if needs_shots(o.metadata.as_ref()) {
            todo.push((i, None, Work::Shots));
        }
        for (k, more) in o.more.iter().enumerate() {
            if needs_light(o.plan, more.settings, more.metadata.is_some()) {
                todo.push((i, Some(k), Work::Light));
            }
            if needs_shots(more.metadata.as_ref()) {
                todo.push((i, Some(k), Work::Shots));
            }
        }
    }
    let count = todo.len() as f64;
    for (done, (i, k, work)) in todo.into_iter().enumerate() {
        let o = &mut outputs[i];
        let plan = o.plan;
        let subtitles = o.subtitles;
        let clip_mode = o.clip_mode;
        let range = o.range;
        let (settings, metadata, hdr10plus_shots, path) = match k {
            None => (
                &mut *o.settings,
                &mut *o.metadata,
                &mut *o.hdr10plus_shots,
                o.path,
            ),
            Some(k) => {
                let more = &mut o.more[k];
                (
                    &mut *more.settings,
                    &mut *more.metadata,
                    &mut *more.hdr10plus_shots,
                    more.path,
                )
            }
        };
        match work {
            Work::Light => {
                let light = output_light(
                    plan,
                    settings,
                    available,
                    m.decoder,
                    subtitles,
                    m.control,
                    m.caches,
                    &mut |share| (m.progress)((done as f64 + share) / count),
                )
                .map_err(|e| PlanError::at(path, e))?;
                if let (Some(c), Some(v)) = (metadata.as_mut(), settings.video.as_mut()) {
                    c.measured(light);
                    c.apply(v);
                }
            }
            Work::Shots => {
                let ranges = if clip_mode {
                    vec![(0, plan.frames)]
                } else {
                    primary_shots(p, sheet_id, range)
                };
                let measured = output_hdr10plus_shots(
                    plan,
                    settings,
                    &ranges,
                    available,
                    m.decoder,
                    subtitles,
                    m.control,
                    m.caches,
                    &mut |share| (m.progress)((done as f64 + share) / count),
                )
                .map_err(|e| PlanError::at(path, e))?;
                *hdr10plus_shots = Some(measured);
            }
        }
    }
    Ok(())
}

fn filled_project(
    plans: &[&RenderPlan],
    p: &Project,
    open_decoder: &mut dyn FnMut() -> Option<GpuDecoder>,
) -> Project {
    let ids: Vec<MediaId> = plans
        .iter()
        .flat_map(|plan| &plan.video)
        .flat_map(render::VideoPiece::with_flat_pieces)
        .flat_map(render::VideoPiece::layers)
        .filter_map(|(piece, _)| match piece {
            render::VideoPiece::Source {
                media: Some(media),
                path,
                ..
            } if p.media(*media).is_some_and(|m| m.path == **path) => Some(*media),
            _ => None,
        })
        .collect();
    let mut filled = p.clone();
    fill_hdr_metadata(&mut filled, &ids, open_decoder);
    filled
}

struct Chosen {
    settings: ExportSettings,
    color: Option<ColorChoice>,
    metadata: Option<MetadataChoice>,
}

fn choose_piece_kind(
    p: &Project,
    probed: &mut dyn FnMut(&render::VideoPiece) -> PictureKind,
    piece: &render::VideoPiece,
) -> PictureKind {
    if let render::VideoPiece::Source { media, path, .. } = piece
        && media
            .and_then(|id| p.media(id))
            .is_some_and(|m| m.path != **path)
    {
        return probed(piece);
    }
    picture_kind(p, piece)
}

fn choose_piece_meta(
    p: &Project,
    filled: &Project,
    probed: &mut dyn FnMut(&render::VideoPiece) -> PieceMeta,
    piece: &render::VideoPiece,
) -> PieceMeta {
    if let render::VideoPiece::Source { media, path, .. } = piece
        && media
            .and_then(|id| p.media(id))
            .is_some_and(|m| m.path != **path)
    {
        return probed(piece);
    }
    piece_meta(filled, piece)
}

struct Probed<'a> {
    kinds: &'a mut dyn FnMut(&render::VideoPiece) -> PictureKind,
    files: &'a mut dyn FnMut(&render::VideoPiece) -> PieceMeta,
}

fn choose_output(
    plan: &RenderPlan,
    asked: &ExportSettings,
    (p, filled): (&Project, &Project),
    available: &Availability,
    (lights, measured): (&Lights, bool),
    probed: &mut Probed<'_>,
    todo: &mut Vec<Span>,
) -> Chosen {
    let mut settings = asked.clone();
    let color = choose_color(plan, &settings, available, |piece| {
        choose_piece_kind(p, probed.kinds, piece)
    });
    if let (Some(c), Some(v)) = (&color, settings.video.as_mut()) {
        c.apply(v);
    }
    let fps = plan.fps;
    let colored = settings.video.clone();
    let metadata = choose_metadata(plan, &settings, |piece| {
        let mut m = choose_piece_meta(p, filled, probed.files, piece);
        if let Some(v) = &colored {
            m.measured = measured_light(lights, piece, fps, v, &m, false, None, None);
            if m.measured == Measured::Pending {
                if measured {
                    m.measured = Measured::Failed;
                } else {
                    todo.extend(Span::of(piece, fps, vidcut_render::piece_stamp(piece)));
                }
            }
        }
        m
    });
    if let (Some(c), Some(v)) = (&metadata, settings.video.as_mut()) {
        c.apply(v);
    }
    Chosen {
        settings,
        color,
        metadata,
    }
}

pub fn auto_picks(
    settings: &ExportSettings,
    plans: &[&RenderPlan],
    p: &Project,
    available: &Availability,
    gpu: bool,
    open_decoder: &mut dyn FnMut() -> Option<GpuDecoder>,
) -> Option<AutoChoices> {
    settings.video.as_ref()?;
    let filled = filled_project(plans, p, open_decoder);
    let lights = Lights::default();
    let mut kinds = probed_kinds(None);
    let mut files = probed_files(None);
    let mut probed = Probed {
        kinds: &mut kinds,
        files: &mut files,
    };
    let mut pick = |reset: &dyn Fn(&mut VideoSettings),
                    read: &dyn Fn(&Chosen) -> Option<AutoVal>| {
        let mut asked = settings.clone();
        if let Some(v) = asked.video.as_mut() {
            reset(v);
            preferred(v, gpu);
        }
        let mut out = Vec::new();
        for plan in plans {
            let chosen = choose_output(
                plan,
                &asked,
                (p, &filled),
                available,
                (&lights, false),
                &mut probed,
                &mut Vec::new(),
            );
            if let Some(x) = read(&chosen)
                && !out.contains(&x)
            {
                out.push(x);
            }
        }
        out
    };
    #[derive(PartialEq)]
    enum AutoVal {
        Enc(String),
        Passes(Passes),
        Bits(u8),
        Hdr(HdrMode),
        Meta(HdrMetadata),
    }
    let encoder = |c: &Chosen| {
        c.settings
            .video
            .as_ref()
            .and_then(|v| encode::resolve_video(v, available).ok())
    };
    Some(AutoChoices {
        encoder: pick(&|v| v.encoder = EncoderChoice::Auto, &|c| {
            encoder(c).map(|e| AutoVal::Enc(e.name))
        })
        .into_iter()
        .filter_map(|v| match v {
            AutoVal::Enc(s) => Some(s),
            _ => None,
        })
        .collect(),
        passes: pick(&|v| v.passes = None, &|c| {
            encoder(c).map(|e| AutoVal::Passes(e.passes))
        })
        .into_iter()
        .filter_map(|v| match v {
            AutoVal::Passes(p) => Some(p),
            _ => None,
        })
        .collect(),
        bit_depth: pick(&|v| v.bit_depth = None, &|c| {
            c.color.as_ref().map(|c| AutoVal::Bits(c.bit_depth))
        })
        .into_iter()
        .filter_map(|v| match v {
            AutoVal::Bits(b) => Some(b),
            _ => None,
        })
        .collect(),
        hdr: pick(&|v| v.hdr = HdrMode::Auto, &|c| {
            c.color.as_ref().map(|c| AutoVal::Hdr(c.hdr))
        })
        .into_iter()
        .filter_map(|v| match v {
            AutoVal::Hdr(h) => Some(h),
            _ => None,
        })
        .collect(),
        metadata: pick(&|v| v.hdr_metadata = HdrMetadata::Auto, &|c| {
            c.metadata.as_ref().map(|m| AutoVal::Meta(m.mode))
        })
        .into_iter()
        .filter_map(|v| match v {
            AutoVal::Meta(m) => Some(m),
            _ => None,
        })
        .collect(),
    })
}

fn choose_once(
    asked: &ExportSettings,
    outputs: &mut [PlanOutput<'_>],
    p: &Project,
    available: &Availability,
    lights: &Lights,
    measured: bool,
    open_decoder: &mut dyn FnMut() -> Option<GpuDecoder>,
) -> Vec<Span> {
    let plans: Vec<&RenderPlan> = outputs.iter().map(|o| o.plan).collect();
    let filled = filled_project(&plans, p, open_decoder);
    let mut kinds = probed_kinds(None);
    let mut files = probed_files(None);
    let mut probed = Probed {
        kinds: &mut kinds,
        files: &mut files,
    };
    let mut todo: Vec<Span> = Vec::new();
    for o in outputs {
        let chosen = choose_output(
            o.plan,
            asked,
            (p, &filled),
            available,
            (lights, measured),
            &mut probed,
            &mut todo,
        );
        *o.settings = chosen.settings;
        *o.color = chosen.color;
        *o.metadata = chosen.metadata;
        for m in &mut o.more {
            let chosen = choose_output(
                o.plan,
                m.asked,
                (p, &filled),
                available,
                (lights, measured),
                &mut probed,
                &mut todo,
            );
            *m.settings = chosen.settings;
            *m.color = chosen.color;
            *m.metadata = chosen.metadata;
        }
        if o.plan.colors.is_sdr_range() {
            continue;
        }
        let fps = o.plan.fps;
        let is_manual = |meta: &Option<MetadataChoice>| {
            meta.as_ref()
                .is_some_and(|c| c.values == HdrValues::Manual)
        };
        let videos: Vec<&VideoSettings> = std::iter::once((&*o.settings, &*o.metadata))
            .chain(o.more.iter().map(|m| (&*m.settings, &*m.metadata)))
            .filter(|(_, meta)| !is_manual(meta))
            .filter_map(|(s, _)| s.video.as_ref())
            .collect();
        for (piece, _) in o.plan.video.iter().flat_map(render::VideoPiece::layers) {
            let meta = choose_piece_meta(p, &filled, probed.files, piece);
            if !videos.iter().any(|v| makes_hdr10plus(v, &meta)) {
                continue;
            }
            if let Some(span) = Span::of(piece, fps, vidcut_render::piece_stamp(piece))
                && !matches!(
                    lights.analysis(&span, false, None, None, &mut |_| {}),
                    Ok(Some(_))
                )
            {
                todo.push(span);
            }
        }
    }
    let mut unique: Vec<Span> = Vec::new();
    for s in todo {
        if !unique.contains(&s) {
            unique.push(s);
        }
    }
    unique
}

fn measure_spans(todo: &[Span], lights: &Lights, m: &mut Measuring<'_>) -> Result<()> {
    let weight = |s: &Span| {
        let d = s.to - s.from;
        if d.is_finite() { d.max(0.04) } else { 0.04 }
    };
    let total: f64 = todo.iter().map(weight).sum();
    let mut done = 0.0;
    for s in todo {
        let w = weight(s);
        let measured = lights.analysis(s, true, m.decoder, Some(m.control), &mut |share| {
            (m.progress)((done + share * w) / total)
        });
        if let Err(e) = measured
            && vidcut_media::cancel::is_cancelled(&e)
        {
            return Err(Error::Invalid(vidcut_media::cancel::CANCELLED.into()));
        }
        done += w;
        (m.progress)(done / total);
    }
    Ok(())
}

pub fn preferred(v: &mut VideoSettings, gpu: bool) -> Option<String> {
    if !gpu {
        v.encoder = EncoderChoice::Cpu;
        return None;
    }
    let g = vidcut_media::gpus::in_use().filter(|g| !g.encodes_with(v.encoder))?;
    let why = format!(
        "{} isn't on the GPU in use ({}): it encodes with its own, or the CPU does",
        v.encoder.title(),
        g.name
    );
    v.encoder = EncoderChoice::Auto;
    Some(why)
}

pub fn unavailable(settings: &ExportSettings, available: &Availability, gpu: bool) -> Option<String> {
    let video = settings
        .video
        .as_ref()
        .and_then(|v| video_unavailable(v, available, gpu));
    let audio = settings.audio.as_ref().and_then(|a| {
        encode::resolve_audio(a, 48_000, 2)
            .err()
            .map(|e| e.to_string())
    });
    video.or(audio)
}

pub fn video_unavailable(
    v: &VideoSettings,
    available: &Availability,
    gpu: bool,
) -> Option<String> {
    let mut v = v.clone();
    if !gpu {
        v.encoder = EncoderChoice::Cpu;
    }
    encode::resolve_video(&v, available)
        .err()
        .map(|e| e.to_string())
}

pub fn check<'a>(
    targets: impl IntoIterator<Item = (&'a ExportSettings, &'a Path)>,
    available: &Availability,
) -> std::result::Result<(), (PathBuf, Error)> {
    for (settings, path) in targets {
        if let Some(v) = &settings.video {
            encode::resolve_video(v, available).map_err(|e| (path.to_path_buf(), e))?;
        }
    }
    Ok(())
}
