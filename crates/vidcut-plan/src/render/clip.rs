use std::collections::HashSet;
use std::path::Path;
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_project::composition::composition_size;
use vidcut_project::conform::{self, Rates};
use vidcut_project::model::MediaId;
use vidcut_project::model::{
    Canvas, Clip, ClipId, Generator, Media, Node, Picture, Project, Retime, Timed, TimelineSpace,
    Tool, TrackKind, upscale_of,
};
use vidcut_project::shared::Shared;
use vidcut_project::tape::TapeEntry;
use vidcut_project::time::Rational;

use super::audio::{AudioPiece, SoundFile, SoundMix, SoundSource, push_audio};
use super::near::near;
use super::plan::{RenderPlan, flatten, flatten_video, output_colors, timeline_colors};
use super::video::{VideoPiece, file, image_of, origin_of, push_video, raw_for};
use vidcut_project::pace::{TIME_EPS, at_rate as scale_rate, per_frame, split_source_pos};

#[cfg(test)]
pub(crate) fn composition_alone(
    p: &Project,
    sheet_id: &SheetId,
    clip: ClipId,
) -> Result<RenderPlan> {
    alone(p, sheet_id, clip, None, true)
}

pub(crate) fn node_input(
    p: &Project,
    sheet_id: &SheetId,
    clip: ClipId,
    node: &str,
) -> Result<RenderPlan> {
    let input = node_of(p, sheet_id, clip, node)?
        .input
        .clone()
        .ok_or_else(|| {
            Error::invalid(format!(
                "{node} of {clip} has no input: a track follows the picture that comes in"
            ))
        })?;
    alone(p, sheet_id, clip, Some(&input), true)
}

pub fn node_output(
    p: &Project,
    sheet_id: &SheetId,
    clip: ClipId,
    node: &str,
) -> Result<RenderPlan> {
    let c = p
        .clip(sheet_id, clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?;
    let plain = vidcut_project::model::Composition::plain();
    let comp = c
        .picture
        .as_ref()
        .and_then(|x| x.composition.as_ref())
        .unwrap_or(&plain);
    let n = comp
        .node(node)
        .ok_or_else(|| Error::not_found(format!("{clip} has no node {node}")))?;
    alone(
        p,
        sheet_id,
        clip,
        (n.tool != Tool::MediaOut).then_some(node),
        true,
    )
}

pub(crate) fn own_picture(p: &Project, sheet_id: &SheetId, clip: ClipId) -> Result<RenderPlan> {
    alone(p, sheet_id, clip, None, true)
}

pub(crate) fn lens_source(p: &Project, sheet_id: &SheetId, clip: ClipId) -> Result<RenderPlan> {
    alone(p, sheet_id, clip, None, false)
}

fn node_of<'a>(p: &'a Project, sheet_id: &SheetId, clip: ClipId, node: &str) -> Result<&'a Node> {
    p.clip(sheet_id, clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?
        .clip
        .picture
        .as_ref()
        .and_then(|x| x.composition.as_ref())
        .and_then(|k| k.node(node))
        .ok_or_else(|| Error::not_found(format!("{clip} has no node {node}")))
}

pub(crate) fn with_only(
    p: &Project,
    sheet_id: &SheetId,
    clips: impl IntoIterator<Item = ClipId>,
) -> Project {
    let mut q = p.clone();
    *q.tracks_mut(sheet_id) = p.tracks(sheet_id).only(clips);
    q
}

fn alone(
    p: &Project,
    sheet_id: &SheetId,
    clip: ClipId,
    input: Option<&str>,
    keep_composition: bool,
) -> Result<RenderPlan> {
    let c = p
        .clip(sheet_id, clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?
        .cloned();
    let frames = vidcut_project::composition::Frames::of(p, c.view());
    let clock = &frames.clock;
    let mut alone = match c.is_adjustment() {
        true => near(p, sheet_id, (c.start, c.end())),
        false => with_only(p, sheet_id, [clip]),
    };
    alone.settings = p.flat_settings();
    alone.draft_open(sheet_id);
    let own = &SheetId::Draft;
    for t in alone.timelines.iter_mut() {
        t.own.get_or_insert(Canvas::of(&p.settings));
    }
    (alone.settings.width, alone.settings.height) = composition_size(p, &c);
    let rates = clock.rates.and_then(|[from, to]| Rates::new(from, to));
    if let Some(r) = rates.filter(|_| !c.is_adjustment()) {
        alone.settings.fps = r.to;
    }
    let length = frames.last - frames.first + 1;
    let owner = c
        .is_adjustment()
        .then(|| {
            alone
                .tracks(own)
                .iter()
                .position(|t| t.clip(c.id).is_some())
        })
        .flatten();
    for ti in 0..alone.tracks(own).len() {
        let mut t = alone.tracks_mut(own).track_mut(ti);
        if owner.is_some_and(|at| ti < at && t.kind == TrackKind::Video) {
            continue;
        }
        t.retain_clips(|x| x.id == c.id);
        t.transitions.clear();
        t.video_enabled = true;
        t.each_clip(
            |_| true,
            |x| {
                x.enabled = true;
                if !c.is_adjustment() {
                    x.start = 0;
                    x.duration = length;
                    x.source_in = frames.zero + frames.first;
                    x.phase = 0.0;
                    x.speed = None;
                }
                x.audio = None;
                let rate = x.picture.as_ref().and_then(|p| p.rate);
                x.picture = keep_composition
                    .then(|| x.picture.take())
                    .flatten()
                    .and_then(|p| p.into_inner().composition)
                    .map(|mut composition| {
                        if let Some(input) = &input {
                            composition.cut_at(input);
                        }
                        Shared::new(Picture {
                            composition: Some(composition),
                            rate: rate.filter(|_| c.is_adjustment()),
                            ..Picture::default()
                        })
                    });
            },
        );
    }
    if let Some(r) = rates.filter(|_| c.is_adjustment()) {
        at_rate(p, &mut alone, own, r);
    }
    let (from, to) = alone
        .clip(own, c.id)
        .map_or((0, length), |x| (x.start, x.end()));
    let mut plan = flatten_video(&alone, own, from, to)?;
    plan.bus = 0;
    plan.colors = timeline_colors(p, sheet_id);
    super::plan::tag_text_clip_colors(&mut plan.video, plan.colors);
    plan.output_colors = output_colors(p);
    plan.resize_filter = p.resize_filter();
    Ok(plan)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClipExport {
    pub timeline_effects: bool,
    pub source_resolution: bool,
}

#[cfg(test)]
pub(crate) fn flatten_clip(p: &Project, sheet_id: &SheetId, clip: ClipId) -> Result<RenderPlan> {
    flatten_clip_with(p, sheet_id, clip, ClipExport::default())
}

pub fn flatten_clip_with(
    p: &Project,
    sheet_id: &SheetId,
    clip: ClipId,
    opts: ClipExport,
) -> Result<RenderPlan> {
    let c = p
        .any_clip(sheet_id, clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?
        .cloned();
    let linked = c
        .link
        .into_iter()
        .flat_map(|link| p.tracks(sheet_id).linked(link));
    let linked = linked.map(|(_, x)| x.id);
    let parts: HashSet<ClipId> = std::iter::once(c.id).chain(linked).collect();
    let places = parts.iter().filter_map(|&id| p.tracks(sheet_id).find(id));
    let pictures = places.filter(|at| at.layer == 0);
    let pictures = pictures.filter(|at| p.tracks(sheet_id).at(at.track).kind == TrackKind::Video);
    let owner = pictures.map(|at| at.track).min();
    let over = |track: usize| {
        let t = p.tracks(sheet_id).at(track);
        let shows = t.kind == TrackKind::Video && t.video_enabled;
        opts.timeline_effects && shows && owner.is_some_and(|at| track > at)
    };
    let upper = (0..p.tracks(sheet_id).len()).filter(|&track| over(track));
    let upper = upper.flat_map(|track| p.tracks(sheet_id).at(track).rows());
    let upper = upper
        .flat_map(|row| row.within(c.start, c.end()))
        .filter(|x| x.is_adjustment() || x.title().is_some() || x.generates());
    let kept = parts.iter().copied().chain(upper.map(|x| x.id));
    let mut alone = with_only(p, sheet_id, kept);
    if opts.source_resolution
        && let Some(v) = p.clip_media(&c).and_then(|m| m.info.video.as_ref())
    {
        alone.set_open_size(v.display_size());
    }
    for ti in 0..alone.tracks(sheet_id).len() {
        let mut t = alone.tracks_mut(sheet_id).track_mut(ti);
        if over(ti) {
            let kept: HashSet<ClipId> = (t.view().clips.iter()).map(|x| x.id).collect();
            let has = |id: Option<ClipId>| id.is_some_and(|id| kept.contains(&id));
            t.transitions.retain(|tr| {
                (tr.from.is_none() || has(tr.from))
                    && (tr.to.is_none() || has(tr.to))
                    && (has(tr.from) || has(tr.to))
            });
        } else {
            t.transitions.clear();
        }
    }
    let (rates, fields) = own_rates(p, &c).unwrap_or_default();
    if let Some(r) = rates {
        at_own_rate(p, &mut alone, sheet_id, &c, r);
    }
    let (a, b) = alone
        .any_clip(sheet_id, c.id)
        .map_or((c.start, c.end()), |x| (x.start, x.end()));
    let (mut plan, _) = super::plan::colored(&alone, sheet_id, (a, b), p.height(), false)?;
    if let (Some(r), Some(g)) = (rates, plan.timeline_grade.as_mut()) {
        g.renumber(&r);
    }
    plan.colors = timeline_colors(p, sheet_id);
    super::plan::tag_text_clip_colors(&mut plan.video, plan.colors);
    plan.output_colors = output_colors(p);
    plan.resize_filter = p.resize_filter();
    plan.fields = fields;
    plan.name = c
        .name
        .clone()
        .or_else(|| p.clip_media(&c).map(|m| stem(&m.name)))
        .unwrap_or_else(|| c.id.to_string());
    Ok(plan)
}

fn own_rates(p: &Project, c: &Clip) -> Option<(Option<Rates>, bool)> {
    let m = p.clip_media(c).filter(|m| !m.is_still())?;
    let fields = m.info.video.as_ref()?.fields.is_some();
    let rate = m.rate(p.settings.fps);
    let rate = match fields {
        true => Rational::new(rate.num() * 2, rate.den()).ok()?,
        false => rate,
    };
    Some((Rates::new(p.fps(), rate), fields))
}

fn at_own_rate(p: &Project, alone: &mut Project, own: &SheetId, c: &Clip, r: Rates) {
    let per = r.to.over(r.from);
    let x = c.source_pos();
    let shown = (scale_rate(x, per) + TIME_EPS).floor();
    let lead = x - shown / per.as_f64();
    for ti in 0..alone.tracks(own).len() {
        let mut t = alone.tracks_mut(own).track_mut(ti);
        t.each_clip(
            |_| true,
            |q| {
                if !q.is_block() {
                    let at = (q.source_pos() - lead).max(0.0);
                    (q.source_in, q.phase) = split_source_pos(at);
                }
            },
        );
    }
    at_rate(p, alone, own, r);
}

fn at_rate(p: &Project, alone: &mut Project, own: &SheetId, r: Rates) {
    alone.set_open_fps(r.to);
    conform::content(p, alone.tracks_mut(own), r);
}

pub fn generator_tape(
    p: &Project,
    sheet_id: &SheetId,
    generator: &Generator,
    a: i64,
    b: i64,
) -> Result<RenderPlan> {
    let mut alone = with_only(p, sheet_id, []);
    for ti in 0..alone.tracks(sheet_id).len() {
        let mut t = alone.tracks_mut(sheet_id).track_mut(ti);
        t.transitions.clear();
        t.video_enabled = true;
    }
    let clip = vidcut_project::model::block_clip(
        alone.alloc_clip_id(),
        (0, b),
        vidcut_project::model::ClipSource::Generator(generator.clone()),
    );
    let main = alone
        .tracks(sheet_id)
        .index_of_slot(vidcut_project::model::TrackSlot::MAIN)
        .expect("every project has V1");
    alone
        .tracks_mut(sheet_id)
        .track_mut(main)
        .clips()
        .push(clip);
    let mut plan = flatten(&alone, sheet_id, a, b)?;
    plan.colors = timeline_colors(p, sheet_id);
    super::plan::tag_text_clip_colors(&mut plan.video, plan.colors);
    plan.output_colors = output_colors(p);
    plan.resize_filter = p.resize_filter();
    plan.timeline_grade = None;
    plan.name = vidcut_project::generators::name(generator).to_string();
    Ok(plan)
}

pub fn sound_alone(p: &Project, sheet_id: &SheetId, clip: ClipId) -> Result<RenderPlan> {
    let c = p
        .clip(sheet_id, clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?
        .cloned();
    let parts: Vec<Timed<&Clip>> = std::iter::once(c.id)
        .chain(p.tied(sheet_id, c.id))
        .filter_map(|id| p.clip(sheet_id, id))
        .filter(|x| x.audio.is_some())
        .collect();
    if parts.is_empty() {
        return Err(Error::invalid(format!("{clip} has no sound")));
    }
    let from = parts.iter().map(|x| x.start).min().unwrap_or(0).max(0);
    let to = parts.iter().map(|x| x.end()).max().unwrap_or(0);
    let mut alone = with_only(p, sheet_id, parts.iter().map(|x| x.id));
    for ti in 0..alone.tracks(sheet_id).len() {
        let mut t = alone.tracks_mut(sheet_id).track_mut(ti);
        t.transitions.clear();
        t.muted = false;
        t.solo = false;
        t.solo_safe = false;
        t.volume_db = 0.0;
        t.voice_isolation = None;
        t.dialogue_leveler = None;
        t.duck = None;
        t.inserts.clear();
        t.effects_in = true;
        t.effects_order = Default::default();
        t.trim_db = 0.0;
        t.polarity = false;
        t.dynamics = None;
        t.equalizer = None;
        t.pan = 0.0;
        t.pan_on = true;
        t.outputs = vec![vidcut_project::model::FIRST_BUS];
        t.sends.clear();
        t.vca = None;
        t.automation = Default::default();
        t.each_clip(
            |_| true,
            |x| {
                x.enabled = true;
                if let Some(s) = x.audio.as_mut() {
                    s.gain_db = 0.0;
                    s.gain_keys.clear();
                    s.muted = false;
                    s.pan = 0.0;
                    s.pan_on = true;
                    s.pan_keys.clear();
                    s.equalizer = None;
                    s.dialogue_leveler = None;
                    s.compressor = None;
                    s.noise_reduction = None;
                    s.reverb = None;
                    s.voice_isolation = None;
                }
            },
        );
    }
    let mut plan = flatten(&alone, sheet_id, from, to)?;
    plan.buses.clear();
    plan.bus = 0;
    Ok(plan)
}

pub fn clip_frame(p: &Project, sheet_id: &SheetId, clip: ClipId, at: i64) -> Result<VideoPiece> {
    frame_alone(p, sheet_id, clip, at, |_| None)
}

pub fn graded_frame(p: &Project, sheet_id: &SheetId, clip: ClipId, at: i64) -> Result<VideoPiece> {
    frame_alone(p, sheet_id, clip, at, |picture| {
        Some(Shared::new(Picture {
            grade: Some(picture?.into_inner().grade?),
            ..Picture::default()
        }))
    })
}

fn frame_alone(
    p: &Project,
    sheet_id: &SheetId,
    clip: ClipId,
    at: i64,
    kept: fn(Option<Shared<Picture>>) -> Option<Shared<Picture>>,
) -> Result<VideoPiece> {
    let mut alone = with_only(p, sheet_id, [clip]);
    for ti in 0..alone.tracks(sheet_id).len() {
        let mut t = alone.tracks_mut(sheet_id).track_mut(ti);
        t.transitions.clear();
        t.each_clip(
            |_| true,
            |x| {
                x.picture = kept(x.picture.take());
            },
        );
    }
    flatten_video(&alone, sheet_id, at, at + 1)?
        .video
        .into_iter()
        .next()
        .ok_or_else(|| Error::not_found(format!("no frame {at} of {clip}")))
}

pub fn media_frame(p: &Project, m: &Media, at: i64) -> VideoPiece {
    match &m.info.video {
        Some(_) => VideoPiece::Source {
            pace: Default::default(),
            media: Some(m.id),
            path: m.file(),
            origin: m.origin(),
            source_frame: at,
            phase: 0.0,
            per_frame: per_frame(m, p.settings.fps, p.fps()),
            media_frames: (!m.is_still()).then(|| p.clip_frames(m).max(1)),
            frames: 1,
            image: image_of(m),
            color_space: m.color_space,
            alpha_mode: m.alpha_mode,
            upscale: upscale_of(m.upscale, &p.settings),
            retime: Retime::Nearest,
            placed: Vec::new(),
            cache: Default::default(),
            excluded: false,
            made: None,
            input_lut: m.input_lut_in(&p.settings).map(Path::to_path_buf),
            camera_raw: raw_for(&p.settings.camera_raw, None, m),
        },
        None => VideoPiece::black(1),
    }
}

pub fn media_frame_at(p: &Project, m: &Media, at: f64) -> VideoPiece {
    let first = at.floor();
    let mut piece = media_frame(p, m, first as i64);
    if let VideoPiece::Source { phase, .. } = &mut piece {
        *phase = at - first;
    }
    piece
}

pub fn media_clip_frame(p: &Project, m: &Media, at: i64) -> VideoPiece {
    let ((first, _), shift) = p.on_timeline(m, (at, at));
    let mut piece = media_frame(p, m, first);
    if let VideoPiece::Source { phase, .. } = &mut piece {
        *phase = shift;
    }
    piece
}

pub fn tape(p: &Project, media: &[MediaId]) -> Result<(RenderPlan, Vec<TapeEntry>)> {
    laid_out(p, media, p.fps())
}

pub fn clip_tape(p: &Project, media: MediaId) -> Result<(RenderPlan, Vec<TapeEntry>)> {
    let m = file(p, media)?;
    laid_out(p, std::slice::from_ref(&m.id), m.rate(p.settings.fps))
}

pub fn camera_tape(
    p: &Project,
    camera: &vidcut_project::tape::GridCamera,
    end: i64,
) -> Result<(RenderPlan, Vec<TapeEntry>)> {
    let (fps, rate) = (p.fps(), p.settings.sample_rate);
    let sample = |t: i64| fps.frame_to_sample(t, rate);
    let entries: Vec<TapeEntry> = camera
        .files
        .iter()
        .map(|f| TapeEntry {
            media: f.media,
            start: f.at,
            frames: f.frames,
        })
        .collect();
    if entries.is_empty() {
        return Err(Error::invalid("no media to show"));
    }
    let mut cuts = vec![0, end];
    cuts.extend(entries.iter().flat_map(|e| [e.start, e.start + e.frames]));
    cuts.sort_unstable();
    cuts.dedup();
    let (mut video, mut lane) = (Vec::new(), Vec::new());
    for cut in cuts.windows(2) {
        let (a, b) = (cut[0], cut[1]);
        let samples = sample(b) - sample(a);
        let Some(e) = entries
            .iter()
            .find(|e| (e.start..e.start + e.frames).contains(&a))
        else {
            push_video(&mut video, VideoPiece::black(b - a));
            push_audio(&mut lane, AudioPiece::Silence { samples });
            continue;
        };
        let m = file(p, e.media)?;
        let from = a - e.start;
        let (path, origin) = origin_of(m);
        push_video(
            &mut video,
            VideoPiece::Source {
                pace: Default::default(),
                media: Some(e.media),
                path,
                origin,
                source_frame: from,
                phase: 0.0,
                per_frame: per_frame(m, p.settings.fps, fps),
                media_frames: (!m.is_still()).then(|| p.clip_frames(m).max(1)),
                frames: b - a,
                image: image_of(m),
                color_space: m.color_space,
                alpha_mode: m.alpha_mode,
                upscale: upscale_of(m.upscale, &p.settings),
                retime: Retime::Nearest,
                placed: Vec::new(),
                cache: Default::default(),
                excluded: false,
                made: None,
                input_lut: m.input_lut_in(&p.settings).map(Path::to_path_buf),
                camera_raw: raw_for(&p.settings.camera_raw, None, m),
            },
        );
        push_audio(&mut lane, sound_of(p, m, from, fps, samples));
    }
    Ok((tape_plan(p, fps, end, video, lane), entries))
}

fn tape_plan(
    p: &Project,
    fps: Rational,
    frames: i64,
    video: Vec<VideoPiece>,
    lane: Vec<AudioPiece>,
) -> RenderPlan {
    let s = &p.settings;
    RenderPlan {
        fps,
        width: s.width,
        height: s.height,
        sample_rate: s.sample_rate,
        channels: s.channels,
        frames,
        video,
        audio: vec![lane],
        ducking: Vec::new(),
        strips: Vec::new(),
        buses: Vec::new(),
        bus: 0,
        range: (0, frames),
        lead: 0,
        name: "tape".into(),
        colors: TimelineSpace::Sdr,
        output_colors: None,
        resize_filter: p.resize_filter(),
        output_lut: None,
        timeline_grade: None,
        fields: false,
        fonts: p.fonts(),
    }
}

pub fn places_sound(p: &Project, rows: &[vidcut_project::model::GroupRow]) -> Result<RenderPlan> {
    let s = &p.settings;
    let sample = |t: i64| s.fps.frame_to_sample(t, s.sample_rate);
    let end = rows
        .iter()
        .flat_map(|r| &r.clips)
        .map(|c| c.at + vidcut_project::tape::visible(p, c))
        .max()
        .unwrap_or(0);
    let mut audio = Vec::with_capacity(rows.len());
    for row in rows {
        let mut lane = Vec::new();
        let mut t = 0;
        for (i, c) in row.clips.iter().enumerate() {
            let m = file(p, c.media)?;
            push_audio(
                &mut lane,
                AudioPiece::Silence {
                    samples: sample(c.at) - sample(t),
                },
            );
            let next = row.clips.get(i + 1).map_or(i64::MAX, |n| n.at);
            t = (c.at + vidcut_project::tape::visible(p, c)).min(next);
            let samples = sample(t) - sample(c.at);
            push_audio(&mut lane, sound_of(p, m, c.head, s.fps, samples));
        }
        push_audio(
            &mut lane,
            AudioPiece::Silence {
                samples: sample(end) - sample(t),
            },
        );
        audio.push(lane);
    }
    Ok(RenderPlan {
        fps: s.fps,
        width: s.width,
        height: s.height,
        sample_rate: s.sample_rate,
        channels: s.channels,
        frames: end,
        video: vec![VideoPiece::black(end)],
        audio,
        ducking: Vec::new(),
        strips: Vec::new(),
        buses: Vec::new(),
        bus: 0,
        range: (0, end),
        lead: 0,
        name: "places".into(),
        colors: TimelineSpace::Sdr,
        output_colors: None,
        resize_filter: p.resize_filter(),
        output_lut: None,
        timeline_grade: None,
        fields: false,
        fonts: Vec::new(),
    })
}

fn sound_of(p: &Project, m: &Media, head: i64, fps: Rational, samples: i64) -> AudioPiece {
    if m.info.audio.is_empty() {
        return AudioPiece::Silence { samples };
    }
    let (path, origin) = origin_of(m);
    AudioPiece::Source {
        speed: 1.0,
        joined: false,
        elastic_wave: vidcut_project::model::ElasticWave::Off,
        opens: true,
        from: SoundSource::File(Box::new(SoundFile {
            media: m.id,
            path,
            stream: 0,
            heard: None,
            origin,
        })),
        source_sample: fps.frame_to_sample(head, p.settings.sample_rate),
        samples,
        gain_db: 0.0,
        silent: false,
        fade: None,
        edges: Box::default(),
        isolation: None,
        keyed: None,
        pan: 0.0,
        pan_keyed: None,
        equalizer: None,
        leveler: None,
        compressor: None,
        noise_reduction: None,
        reverb: None,
        plugins: Box::default(),
        clip: None,
        plugin_slots: Box::default(),
    }
}

pub(crate) fn sound_of_media(p: &Project, m: &Media) -> SoundMix {
    let fps = m.rate(p.settings.fps);
    let samples = fps.frame_to_sample(p.clip_frames(m), p.settings.sample_rate);
    SoundMix::of_lanes(vec![vec![sound_of(p, m, 0, fps, samples)]])
}

fn laid_out(p: &Project, media: &[MediaId], fps: Rational) -> Result<(RenderPlan, Vec<TapeEntry>)> {
    let s = &p.settings;
    let sample = |t: i64| fps.frame_to_sample(t, s.sample_rate);
    let (mut video, mut lane) = (Vec::new(), Vec::new());
    let entries = vidcut_project::tape::entries(p, media, fps)?;
    for e in &entries {
        let (id, t, frames) = (e.media, e.start, e.frames);
        let m = file(p, id)?;
        let (path, origin) = origin_of(m);
        if m.info.video.is_some() {
            push_video(
                &mut video,
                VideoPiece::Source {
                    pace: Default::default(),
                    media: Some(id),
                    path,
                    origin,
                    source_frame: 0,
                    phase: 0.0,
                    per_frame: per_frame(m, p.settings.fps, fps),
                    media_frames: (!m.is_still()).then(|| p.clip_frames(m).max(1)),
                    frames,
                    image: image_of(m),
                    color_space: m.color_space,
                    alpha_mode: m.alpha_mode,
                    upscale: upscale_of(m.upscale, &p.settings),
                    retime: Retime::Nearest,
                    placed: Vec::new(),
                    cache: Default::default(),
                    excluded: false,
                    made: None,
                    input_lut: m.input_lut_in(&p.settings).map(Path::to_path_buf),
                    camera_raw: raw_for(&p.settings.camera_raw, None, m),
                },
            );
        } else {
            push_video(&mut video, VideoPiece::black(frames));
        }
        let samples = sample(t + frames) - sample(t);
        push_audio(&mut lane, sound_of(p, m, 0, fps, samples));
    }
    let end = entries.last().map_or(0, |e| e.start + e.frames);
    Ok((tape_plan(p, fps, end, video, lane), entries))
}

fn stem(name: &str) -> String {
    std::path::Path::new(name)
        .file_stem()
        .map_or_else(|| name.to_string(), |s| s.to_string_lossy().into_owned())
}
