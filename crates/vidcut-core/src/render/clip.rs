use std::collections::HashSet;
use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::model::{
    Clip, Generator, Media, Node, Picture, Project, Retime, TimelineSettings, TimelineSpace, Tool,
    TrackKind,
};
use crate::ops::conform::{self, Rates};
use crate::shared::Shared;
use crate::time::Rational;

use super::audio::{AudioPiece, SoundFile, SoundMix, SoundSource, push_audio};
use super::pace::{per_frame, shown_frame};
use super::plan::{RenderPlan, flatten, output_colors, timeline_colors};
use super::video::{VideoPiece, found, image_of, origin_of, push_video, raw_for, upscale_of};

pub fn composition_size(p: &Project, c: &Clip) -> (u32, u32) {
    let own = p.media(&c.media).and_then(|m| m.info.video.as_ref());
    own.map_or_else(
        || {
            let f = p.format();
            (f.width, f.height)
        },
        crate::model::VideoInfo::display_size,
    )
}

pub fn composition_alone(p: &Project, clip: &str) -> Result<RenderPlan> {
    alone(p, clip, None, true)
}

pub fn node_input(p: &Project, clip: &str, node: &str) -> Result<RenderPlan> {
    let input = node_of(p, clip, node)?.input.clone().ok_or_else(|| {
        Error::invalid(format!(
            "{node} of {clip} has no input: a track follows the picture that comes in"
        ))
    })?;
    alone(p, clip, Some(&input), true)
}

pub fn node_output(p: &Project, clip: &str, node: &str) -> Result<RenderPlan> {
    let c = p
        .clip(clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?;
    let plain = crate::model::Composition::plain();
    let comp = c
        .picture
        .as_ref()
        .and_then(|x| x.composition.as_ref())
        .unwrap_or(&plain);
    let n = comp
        .node(node)
        .ok_or_else(|| Error::not_found(format!("{clip} has no node {node}")))?;
    alone(p, clip, (n.tool != Tool::MediaOut).then_some(node), true)
}

pub fn own_picture(p: &Project, clip: &str) -> Result<RenderPlan> {
    alone(p, clip, None, true)
}

pub fn lens_source(p: &Project, clip: &str) -> Result<RenderPlan> {
    alone(p, clip, None, false)
}

fn node_of<'a>(p: &'a Project, clip: &str, node: &str) -> Result<&'a Node> {
    p.clip(clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?
        .picture
        .as_ref()
        .and_then(|x| x.composition.as_ref())
        .and_then(|k| k.node(node))
        .ok_or_else(|| Error::not_found(format!("{clip} has no node {node}")))
}

fn alone(
    p: &Project,
    clip: &str,
    input: Option<&str>,
    keep_composition: bool,
) -> Result<RenderPlan> {
    let c = p
        .clip(clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?
        .clone();
    let frames = crate::composition::Frames::of(p, &c);
    let clock = &frames.clock;
    let mut alone = p.clone();
    alone.settings = p.flat_settings();
    alone.recent.clear();
    for t in alone.timelines.iter_mut() {
        t.own.get_or_insert(TimelineSettings::of(&p.settings));
    }
    (alone.settings.width, alone.settings.height) = composition_size(p, &c);
    let rates = clock.rates.and_then(|[from, to]| Rates::new(from, to));
    if let Some(r) = rates.filter(|_| !c.adjustment) {
        alone.settings.fps = r.to;
    }
    let length = frames.last - frames.first + 1;
    let owner = c
        .adjustment
        .then(|| alone.tracks.iter().position(|t| t.clip(&c.id).is_some()))
        .flatten();
    for ti in 0..alone.tracks.len() {
        let mut t = alone.tracks.track_mut(ti);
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
                if !c.adjustment {
                    x.start = 0;
                    x.duration = length;
                    x.source_in = frames.zero + frames.first;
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
                            rate: rate.filter(|_| c.adjustment),
                            ..Picture::default()
                        })
                    });
            },
        );
    }
    if let Some(r) = rates.filter(|_| c.adjustment) {
        at_rate(p, &mut alone, r);
    }
    let (from, to) = alone
        .clip(&c.id)
        .map_or((0, length), |x| (x.start, x.end()));
    let mut plan = flatten(&alone, from, to)?;
    plan.audio.clear();
    plan.strips.clear();
    plan.buses.clear();
    plan.bus = 0;
    plan.colors = timeline_colors(p);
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

pub fn flatten_clip(p: &Project, clip: &str) -> Result<RenderPlan> {
    flatten_clip_with(p, clip, ClipExport::default())
}

pub fn flatten_clip_with(p: &Project, clip: &str, opts: ClipExport) -> Result<RenderPlan> {
    let c = p
        .any_clip(clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?
        .clone();
    let linked = c.link.into_iter().flat_map(|link| p.tracks.linked(link));
    let linked = linked.map(|(_, x)| x.id.clone());
    let parts: HashSet<String> = std::iter::once(c.id.clone()).chain(linked).collect();
    let owner = p
        .tracks
        .iter()
        .position(|t| t.kind == TrackKind::Video && t.clips.iter().any(|x| parts.contains(&x.id)));
    let mut alone = p.clone();
    if opts.source_resolution
        && let Some(v) = p.media(&c.media).and_then(|m| m.info.video.as_ref())
    {
        alone.set_open_size(v.display_size());
    }
    for ti in 0..alone.tracks.len() {
        let mut t = alone.tracks.track_mut(ti);
        let upper_video = opts.timeline_effects
            && t.kind == TrackKind::Video
            && t.video_enabled
            && owner.is_some_and(|at| ti > at);
        t.retain_clips(|x| {
            parts.contains(&x.id)
                || (upper_video
                    && (x.adjustment || x.title.is_some() || x.generates())
                    && x.start < c.end()
                    && x.end() > c.start)
        });
        if upper_video {
            let kept: HashSet<String> = (t.view().clips.iter()).map(|x| x.id.clone()).collect();
            let has = |id: &Option<String>| id.as_deref().is_some_and(|id| kept.contains(id));
            t.transitions.retain(|tr| {
                (tr.from.is_none() || has(&tr.from))
                    && (tr.to.is_none() || has(&tr.to))
                    && (has(&tr.from) || has(&tr.to))
            });
        } else {
            t.transitions.clear();
        }
    }
    let (rates, fields) = own_rates(p, &c).unwrap_or_default();
    if let Some(r) = rates {
        at_own_rate(p, &mut alone, &c, r);
    }
    let (a, b) = alone
        .any_clip(&c.id)
        .map_or((c.start, c.end()), |x| (x.start, x.end()));
    let (mut plan, _) = super::plan::colored(&alone, (a, b), p.height(), false)?;
    if let (Some(r), Some(g)) = (rates, plan.timeline_grade.as_mut()) {
        g.renumber(&r);
    }
    plan.colors = timeline_colors(p);
    super::plan::tag_text_clip_colors(&mut plan.video, plan.colors);
    plan.output_colors = output_colors(p);
    plan.resize_filter = p.resize_filter();
    plan.fields = fields;
    plan.name = c
        .name
        .clone()
        .or_else(|| p.media(&c.media).map(|m| stem(&m.name)))
        .unwrap_or_else(|| c.id.clone());
    Ok(plan)
}

fn own_rates(p: &Project, c: &Clip) -> Option<(Option<Rates>, bool)> {
    let m = p.media(&c.media).filter(|m| !m.is_still())?;
    let fields = m.info.video.as_ref()?.fields.is_some();
    let rate = m.rate(p.settings.fps);
    let rate = match fields {
        true => Rational::new(rate.num() * 2, rate.den()).ok()?,
        false => rate,
    };
    Some((Rates::new(p.fps(), rate), fields))
}

fn at_own_rate(p: &Project, alone: &mut Project, c: &Clip, r: Rates) {
    let per = r.to.over(r.from);
    let x = c.source_in as f64 + c.phase;
    let lead = x - shown_frame(per, x) as f64 / per.as_f64();
    for ti in 0..alone.tracks.len() {
        let mut t = alone.tracks.track_mut(ti);
        t.each_clip(
            |_| true,
            |q| {
                if !q.is_block() {
                    let at = (q.source_in as f64 + q.phase - lead).max(0.0);
                    (q.source_in, q.phase) = (at.floor() as i64, at - at.floor());
                }
            },
        );
    }
    at_rate(p, alone, r);
}

fn at_rate(p: &Project, alone: &mut Project, r: Rates) {
    alone.set_open_fps(r.to);
    conform::played(p, &mut alone.tracks, Some(r));
}

pub fn generator_tape(p: &Project, generator: &Generator, a: i64, b: i64) -> Result<RenderPlan> {
    let mut alone = p.clone();
    for ti in 0..alone.tracks.len() {
        let mut t = alone.tracks.track_mut(ti);
        t.retain_clips(|_| false);
        t.transitions.clear();
        t.video_enabled = true;
    }
    let clip = crate::ops::block_clip(
        String::from("generator"),
        (0, b),
        None,
        Some(generator.clone()),
        false,
    );
    alone
        .rows_mut(crate::ops::MAIN)
        .expect("every project has V1")
        .clips()
        .push(clip);
    let mut plan = flatten(&alone, a, b)?;
    plan.colors = timeline_colors(p);
    super::plan::tag_text_clip_colors(&mut plan.video, plan.colors);
    plan.output_colors = output_colors(p);
    plan.resize_filter = p.resize_filter();
    plan.timeline_grade = None;
    plan.name = crate::generators::name(generator).to_string();
    Ok(plan)
}

pub fn compound_tape(p: &Project, id: &str) -> Result<RenderPlan> {
    let mut alone = p.clone();
    crate::ops::compound::open_pooled(&mut alone, id)?;
    let k = alone
        .pooled_compound(id)
        .ok_or_else(|| Error::not_found(format!("no compound clip {id}")))?;
    let (frames, name) = (crate::ops::compound::length(&alone, k), k.name.clone());
    if k.multicam {
        alone.tracks.retain(|t| t.number() == 1);
    }
    let mut plan = flatten(&alone, 0, frames)?;
    plan.timeline_grade = None;
    plan.name = name;
    Ok(plan)
}

pub fn timeline_tape(p: &Project, id: &str) -> Result<RenderPlan> {
    let mut alone = p.clone();
    let tid = crate::ops::timelines::open(&mut alone, id)?;
    let name = alone
        .find_timeline(&tid)
        .map_or_else(|| tid.clone(), |t| t.name.clone());
    let frames = alone.end();
    let mut plan = flatten(&alone, 0, frames)?;
    plan.name = name;
    Ok(plan)
}

pub fn sound_alone(p: &Project, clip: &str) -> Result<RenderPlan> {
    let c = p
        .clip(clip)
        .ok_or_else(|| Error::not_found(format!("no clip {clip}")))?
        .clone();
    let parts: Vec<&Clip> = std::iter::once(c.id.clone())
        .chain(p.tied(&c.id))
        .filter_map(|id| p.clip(&id))
        .filter(|x| x.audio.is_some())
        .collect();
    if parts.is_empty() {
        return Err(Error::invalid(format!("{clip} has no sound")));
    }
    let from = parts.iter().map(|x| x.start).min().unwrap_or(0).max(0);
    let to = parts.iter().map(|x| x.end()).max().unwrap_or(0);
    let ids: HashSet<String> = parts.iter().map(|x| x.id.clone()).collect();
    let mut alone = p.clone();
    for ti in 0..alone.tracks.len() {
        let mut t = alone.tracks.track_mut(ti);
        t.retain_clips(|x| ids.contains(&x.id));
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
        t.outputs = vec![crate::model::FIRST_BUS.to_string()];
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
    let mut plan = flatten(&alone, from, to)?;
    plan.buses.clear();
    plan.bus = 0;
    Ok(plan)
}

pub fn clip_frame(p: &Project, clip: &str, at: i64) -> Result<VideoPiece> {
    frame_alone(p, clip, at, |_| None)
}

pub fn graded_frame(p: &Project, clip: &str, at: i64) -> Result<VideoPiece> {
    frame_alone(p, clip, at, |picture| {
        Some(Shared::new(Picture {
            grade: Some(picture?.into_inner().grade?),
            ..Picture::default()
        }))
    })
}

fn frame_alone(
    p: &Project,
    clip: &str,
    at: i64,
    kept: fn(Option<Shared<Picture>>) -> Option<Shared<Picture>>,
) -> Result<VideoPiece> {
    let mut alone = p.clone();
    for ti in 0..alone.tracks.len() {
        let mut t = alone.tracks.track_mut(ti);
        t.retain_clips(|x| x.id == clip);
        t.transitions.clear();
        t.each_clip(
            |_| true,
            |x| {
                x.picture = kept(x.picture.take());
            },
        );
    }
    flatten(&alone, at, at + 1)?
        .video
        .into_iter()
        .next()
        .ok_or_else(|| Error::not_found(format!("no frame {at} of {clip}")))
}

pub fn media_frame(p: &Project, m: &Media, at: i64) -> VideoPiece {
    match &m.info.video {
        Some(_) => VideoPiece::Source {
            pace: Default::default(),
            media: m.id.clone(),
            path: m.file(),
            origin: m.origin(),
            source_frame: at,
            phase: 0.0,
            per_frame: per_frame(m, p.settings.fps, p.fps()),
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

/// A media item's place on a source tape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TapeEntry {
    pub media: String,
    /// First tape frame.
    pub start: i64,
    pub frames: i64,
}

pub fn tape(p: &Project, media: &[String]) -> Result<(RenderPlan, Vec<TapeEntry>)> {
    laid_out(p, media, p.fps())
}

pub fn clip_tape(p: &Project, media: &str) -> Result<(RenderPlan, Vec<TapeEntry>)> {
    let m = found(p.media(media), media)?;
    laid_out(p, std::slice::from_ref(&m.id), m.rate(p.settings.fps))
}

pub fn camera_tape(
    p: &Project,
    camera: &crate::multicam::GridCamera,
    end: i64,
) -> Result<(RenderPlan, Vec<TapeEntry>)> {
    let (fps, rate) = (p.fps(), p.settings.sample_rate);
    let sample = |t: i64| fps.frame_to_sample(t, rate);
    let entries: Vec<TapeEntry> = camera
        .files
        .iter()
        .map(|f| TapeEntry {
            media: f.media.clone(),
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
        let m = found(p.media(&e.media), &e.media)?;
        let from = a - e.start;
        let (path, origin) = origin_of(m);
        push_video(
            &mut video,
            VideoPiece::Source {
                pace: Default::default(),
                media: e.media.clone(),
                path,
                origin,
                source_frame: from,
                phase: 0.0,
                per_frame: per_frame(m, p.settings.fps, fps),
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

pub fn places_sound(p: &Project, rows: &[crate::model::GroupRow]) -> Result<RenderPlan> {
    let s = &p.settings;
    let sample = |t: i64| s.fps.frame_to_sample(t, s.sample_rate);
    let end = rows
        .iter()
        .flat_map(|r| &r.clips)
        .map(|c| c.at + crate::multicam::visible(p, c))
        .max()
        .unwrap_or(0);
    let mut audio = Vec::with_capacity(rows.len());
    for row in rows {
        let mut lane = Vec::new();
        let mut t = 0;
        for (i, c) in row.clips.iter().enumerate() {
            let m = found(p.media(&c.media), &c.media)?;
            push_audio(
                &mut lane,
                AudioPiece::Silence {
                    samples: sample(c.at) - sample(t),
                },
            );
            let next = row.clips.get(i + 1).map_or(i64::MAX, |n| n.at);
            t = (c.at + crate::multicam::visible(p, c)).min(next);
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
        elastic_wave: crate::model::ElasticWave::Off,
        opens: true,
        from: SoundSource::File(Box::new(SoundFile {
            media: m.id.clone(),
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
    }
}

pub(crate) fn sound_of_media(p: &Project, m: &Media) -> SoundMix {
    let fps = m.rate(p.settings.fps);
    let samples = fps.frame_to_sample(p.clip_frames(m), p.settings.sample_rate);
    SoundMix::of_lanes(vec![vec![sound_of(p, m, 0, fps, samples)]])
}

fn laid_out(p: &Project, media: &[String], fps: Rational) -> Result<(RenderPlan, Vec<TapeEntry>)> {
    let s = &p.settings;
    let sample = |t: i64| fps.frame_to_sample(t, s.sample_rate);
    let (mut video, mut lane, mut entries) = (Vec::new(), Vec::new(), Vec::new());
    let mut t = 0;
    for id in media {
        let m = found(p.media(id), id)?;
        let frames = p.frames_of(m, fps);
        if frames <= 0 {
            continue;
        }
        let (path, origin) = origin_of(m);
        if m.info.video.is_some() {
            push_video(
                &mut video,
                VideoPiece::Source {
                    pace: Default::default(),
                    media: id.to_string(),
                    path,
                    origin,
                    source_frame: 0,
                    phase: 0.0,
                    per_frame: per_frame(m, p.settings.fps, fps),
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
        entries.push(TapeEntry {
            media: id.to_string(),
            start: t,
            frames,
        });
        t += frames;
    }
    if entries.is_empty() {
        return Err(Error::invalid("no media to show"));
    }
    Ok((tape_plan(p, fps, t, video, lane), entries))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanPiece {
    pub media: String,
    pub range: (i64, i64),
}

pub fn span_pieces(entries: &[TapeEntry], mark_in: i64, mark_out: i64) -> Vec<SpanPiece> {
    let mut out = Vec::new();
    for e in entries {
        let end = e.start + e.frames;
        let a = mark_in.max(e.start);
        let b = mark_out.min(end);
        if b > a {
            out.push(SpanPiece {
                media: e.media.clone(),
                range: (a - e.start, b - e.start),
            });
        }
    }
    out
}

pub fn active_span(
    entries: &[TapeEntry],
    mark_in: Option<i64>,
    mark_out: Option<i64>,
) -> Option<(i64, i64)> {
    match (mark_in, mark_out) {
        (None, None) => None,
        (Some(i), Some(o)) => (o > i).then_some((i, o)),
        (Some(i), None) => {
            let end = entries
                .iter()
                .find(|e| e.start <= i && i < e.start + e.frames)
                .map(|e| e.start + e.frames)?;
            (end > i).then_some((i, end))
        }
        (None, Some(o)) => {
            let frame = o - 1;
            let start = entries
                .iter()
                .find(|e| e.start <= frame && frame < e.start + e.frames)
                .map(|e| e.start)?;
            (o > start).then_some((start, o))
        }
    }
}

pub fn crossing_span(
    entries: &[TapeEntry],
    mark_in: Option<i64>,
    mark_out: Option<i64>,
) -> Option<(i64, i64)> {
    let (i, o) = (mark_in?, mark_out?);
    (span_pieces(entries, i, o).len() > 1).then_some((i, o))
}

fn stem(name: &str) -> String {
    std::path::Path::new(name)
        .file_stem()
        .map_or_else(|| name.to_string(), |s| s.to_string_lossy().into_owned())
}
