use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::model::{
    Grade, Hdr, MediaFile, Project, ProjectFont, ResizeFilter, TimelineColors, TimelineSpace,
    TrackFormat,
};
use crate::time::Rational;

use super::audio::{
    AudioPiece, BusMix, Ducking, SoundMix, Strip, is_first, lead_for, no_lead, planned_audio,
    planned_buses,
};
use super::expand::{Within, expanded, grouped, offline};
use super::follow::resolve_grade_follows;
use super::sounds::MixParts;
use super::video::{Image, VideoPiece, found, image_of, origin_of, push_video};
use super::video_plan::planned_video;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RenderPlan {
    pub fps: Rational,
    pub width: u32,
    pub height: u32,
    pub sample_rate: u32,
    pub channels: u16,
    /// Output length in frames.
    pub frames: i64,
    pub video: Vec<VideoPiece>,
    /// Audio lanes to mix; each covers all of [`samples`](Self::samples).
    pub audio: Vec<Vec<AudioPiece>>,
    /// The ducking of audio lanes (decision D76).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ducking: Vec<Ducking>,
    /// The mix of each track with sound, before the plan's mix. Left out
    /// when the plan has no sound.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strips: Vec<Strip>,
    /// The buses of the timeline, `B1` first, also when no track has sound.
    /// The strips go to them, and the plan's sound is the sound of one of
    /// them. Left out for the sound of one source, where the strips go to
    /// the plan's mix, and for a picture alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buses: Vec<BusMix>,
    /// The bus that the plan's sound is, as an index of `buses`: the
    /// first, or the one that an export names. Left out at 0.
    #[serde(default, skip_serializing_if = "is_first")]
    pub bus: usize,
    /// Timeline range this plan renders, `[start, end)`.
    pub range: (i64, i64),
    /// The frames before the range that the sound of the plan also covers:
    /// the track inserts, bus inserts and spanning clip effects hear them,
    /// and an export leaves them out. Left out at 0.
    #[serde(default, skip_serializing_if = "no_lead")]
    pub lead: i64,
    /// A name for the output (per-clip exports: the clip's name).
    pub name: String,
    /// The timeline color space, resolved. Every mix happens in it
    /// (decision D50). Left out in SDR.
    #[serde(default, skip_serializing_if = "TimelineSpace::is_sdr")]
    pub colors: TimelineSpace,
    /// The output color space of exports, when it differs from the timeline.
    /// Left out when exports follow the timeline color space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_colors: Option<TimelineSpace>,
    /// The resize filter for scaled pictures on this timeline; left out at
    /// `sharper`.
    #[serde(default, skip_serializing_if = "ResizeFilter::is_sharper")]
    pub resize_filter: ResizeFilter,
    /// The `.cube`, `.vlt`, `.clf` or `.xml` file that the whole frame goes
    /// through after its subtitles, before the output's colors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_lut: Option<PathBuf>,
    /// The timeline grade: a tree of correctors and mixers on the whole
    /// frame after the tracks mix, before its subtitles. Left out when
    /// there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline_grade: Option<Grade>,
    /// Each field of an interlaced source is a frame of its own: an
    /// interlaced picture shows its second field in the later half of its
    /// frame. Left out when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fields: bool,
    /// The font files of the project that the text in the plan can use.
    /// Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fonts: Vec<ProjectFont>,
}

pub fn timeline_colors(p: &Project) -> TimelineSpace {
    match p.timeline_colors() {
        TimelineColors::Sdr => TimelineSpace::Sdr,
        TimelineColors::P3D65 => TimelineSpace::P3D65,
        TimelineColors::P3D65Gamma24 => TimelineSpace::P3D65Gamma24,
        TimelineColors::P3Dci => TimelineSpace::P3Dci,
        TimelineColors::P3D60 => TimelineSpace::P3D60,
        TimelineColors::Rec2020 => TimelineSpace::Rec2020,
        TimelineColors::Pq => TimelineSpace::Pq,
        TimelineColors::Hlg => TimelineSpace::Hlg,
        TimelineColors::DaVinciWideGamut => TimelineSpace::DaVinciWideGamut,
        TimelineColors::Auto => auto_colors(p),
    }
}

pub fn output_colors(p: &Project) -> Option<TimelineSpace> {
    p.output_colors().space()
}

fn may_be_hdr(p: &Project) -> bool {
    p.media.iter().any(|m| {
        if m.color_space.is_tagged() {
            m.info
                .video
                .as_ref()
                .is_some_and(|v| v.hdr.is_some() || v.raw.is_some())
        } else {
            m.color_space.hdr().is_some()
        }
    })
}

pub fn auto_colors(p: &Project) -> TimelineSpace {
    let end = p.end();
    if end <= 0 || !may_be_hdr(p) {
        return TimelineSpace::Sdr;
    }
    let Ok(video) = video_span(p, 0, end) else {
        return TimelineSpace::Sdr;
    };
    colors_in(p, &video)
}

pub(super) fn colors_in(p: &Project, video: &[VideoPiece]) -> TimelineSpace {
    let share = crate::render::picture_share(video, |piece| {
        let hdr = match piece {
            VideoPiece::Source {
                media,
                color_space,
                camera_raw,
                ..
            } if color_space.is_tagged() => {
                camera_raw.as_ref().and_then(|r| r.hdr()).or_else(|| {
                    p.media(media)
                        .and_then(|m| m.info.video.as_ref())
                        .and_then(|v| v.hdr)
                })
            }
            VideoPiece::Source { color_space, .. } => color_space.hdr(),
            _ => None,
        };
        crate::export::color::PictureKind { hdr, depth: 0 }
    });
    TimelineSpace::from_hdr(share.mostly_hdr().then(|| share.transfer()))
}

impl RenderPlan {
    pub fn mixes(&self) -> Vec<MixParts<'_>> {
        let own = MixParts {
            audio: &self.audio,
            strips: &self.strips,
            buses: &self.buses,
            ducking: &self.ducking,
        };
        own.with_inner()
    }

    pub fn broken_composition(&self) -> Option<&str> {
        self.video
            .iter()
            .flat_map(VideoPiece::layers)
            .flat_map(|(layer, _)| layer.placed())
            .find(|p| p.picture.composition.as_ref().is_some_and(|c| !c.shows()))
            .map(|p| p.clip.as_str())
    }

    pub fn changes_light(&self) -> bool {
        let graded = |g: &Option<Grade>| g.as_ref().is_some_and(Grade::is_active);
        self.output_lut.is_some()
            || graded(&self.timeline_grade)
            || self
                .video
                .iter()
                .flat_map(VideoPiece::with_flat_pieces)
                .flat_map(VideoPiece::layers)
                .any(|(p, _)| {
                    matches!(
                        p,
                        VideoPiece::Source {
                            input_lut: Some(_),
                            ..
                        }
                    ) || matches!(
                        p,
                        VideoPiece::Flat {
                            timeline_grade: Some(g),
                            ..
                        } if g.is_active()
                    ) || p.placed().iter().any(|placed| {
                        graded(&placed.picture.grade) || graded(&placed.picture.pre_clip_grade)
                    })
                })
    }

    pub fn lut_stamps(&self) -> BTreeMap<PathBuf, String> {
        let files: BTreeSet<&Path> = self
            .video
            .iter()
            .flat_map(VideoPiece::lut_files)
            .chain(self.output_lut.as_deref())
            .collect();
        files
            .into_iter()
            .map(|f| (f.to_path_buf(), crate::cube::stamp(f)))
            .collect()
    }

    /// The name of what the plan makes, for a cache. It changes with each
    /// setting and with each file that was saved again.
    pub fn digest(&self) -> Result<String> {
        let bytes = serde_json::to_vec(&(self, self.lut_stamps()))
            .map_err(|e| Error::internal(format!("the render plan: {e}")))?;
        Ok(crate::fingerprint::digest(&bytes))
    }

    pub fn samples(&self) -> i64 {
        self.fps.frame_to_sample(self.frames, self.sample_rate)
    }

    pub fn output_space(&self, hdr: Option<Hdr>) -> TimelineSpace {
        match hdr {
            Some(h) => TimelineSpace::from_hdr(Some(h)),
            None => {
                let target = self.output_colors.unwrap_or(self.colors);
                if target.is_sdr_range() {
                    target
                } else {
                    TimelineSpace::Sdr
                }
            }
        }
    }

    pub fn force_highest_raw_quality(&mut self) {
        for piece in &mut self.video {
            piece.force_highest_raw_quality();
        }
    }
}

impl Project {
    pub(crate) fn media_origin(&self, media: &str) -> Result<(MediaFile, f64)> {
        Ok(origin_of(found(self.media(media), media)?))
    }

    pub fn media_image(&self, media: &str) -> Option<Image> {
        image_of(self.media(media)?)
    }
}

pub fn flatten(p: &Project, a: i64, b: i64) -> Result<RenderPlan> {
    flatten_lanes(p, a, b).map(|(plan, _)| plan)
}

#[derive(Debug, Clone, PartialEq)]
pub struct LaneTrack {
    pub track: String,
    pub volume_db: f64,
}

pub fn flatten_lanes(p: &Project, a: i64, b: i64) -> Result<(RenderPlan, Vec<LaneTrack>)> {
    colored(p, (a, b), p.height(), false)
}

pub fn flatten_lanes_in_colors(
    p: &Project,
    a: i64,
    b: i64,
    colors: TimelineSpace,
) -> Result<(RenderPlan, Vec<LaneTrack>)> {
    let (mut plan, lanes) = plan_lanes(p, (a, b), p.height(), false)?;
    plan.colors = colors;
    tag_text_clip_colors(&mut plan.video, plan.colors);
    Ok((plan, lanes))
}

pub fn flatten_led(p: &Project, a: i64, b: i64) -> Result<RenderPlan> {
    colored(p, (a, b), p.height(), true).map(|(plan, _)| plan)
}

pub fn flatten_video(p: &Project, a: i64, b: i64) -> Result<RenderPlan> {
    let mut plan = flatten_video_in_colors(p, a, b, TimelineSpace::Sdr)?;
    plan.colors = match p.timeline_colors() {
        TimelineColors::Auto if (a, b) == (0, p.end()) => colors_in(p, &plan.video),
        _ => timeline_colors(p),
    };
    tag_text_clip_colors(&mut plan.video, plan.colors);
    Ok(plan)
}

pub fn flatten_video_in_colors(
    p: &Project,
    a: i64,
    b: i64,
    colors: TimelineSpace,
) -> Result<RenderPlan> {
    if a < 0 || b <= a {
        return Err(Error::invalid(format!("nothing to render in {a}..{b}")));
    }
    with_prepared(p, |p| {
        let s = &p.flat_settings();
        let (mut video, timeline_grade) = planned_picture(p, (a, b), p.height())?;
        tag_text_clip_colors(&mut video, colors);
        Ok(RenderPlan {
            fps: s.fps,
            width: s.width,
            height: s.height,
            sample_rate: s.sample_rate,
            channels: s.channels,
            frames: b - a,
            video,
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: p.monitor(),
            range: (a, b),
            lead: 0,
            name: "timeline".into(),
            colors,
            output_colors: output_colors(p),
            resize_filter: p.resize_filter(),
            output_lut: s.output_lut.clone(),
            timeline_grade,
            fields: false,
            fonts: p.fonts(),
        })
    })
}

pub fn video_span(p: &Project, a: i64, b: i64) -> Result<Vec<VideoPiece>> {
    if a < 0 || b <= a {
        return Err(Error::invalid(format!("nothing to render in {a}..{b}")));
    }
    with_prepared(p, |p| {
        with_expanded(p, |p, within| planned_video(p, within, p.height(), (a, b)))
    })
}

pub fn patch_video(
    video: &[VideoPiece],
    (lo, hi): (i64, i64),
    replacement: Vec<VideoPiece>,
) -> Vec<VideoPiece> {
    let mut out = Vec::with_capacity(video.len() + replacement.len());
    let mut replacement = Some(replacement);
    let mut pos = 0i64;
    let mut tail_merged = false;
    for piece in video {
        let len = piece.frames();
        let end = pos + len;
        if end <= lo {
            out.push(piece.clone());
        } else if pos >= hi {
            if let Some(rep) = replacement.take() {
                for r in rep {
                    push_video(&mut out, r);
                }
            }
            if !tail_merged {
                push_video(&mut out, piece.clone());
                tail_merged = true;
            } else {
                out.push(piece.clone());
            }
        } else {
            if pos < lo {
                push_video(&mut out, piece.part(0, lo - pos));
            }
            if let Some(rep) = replacement.take() {
                for r in rep {
                    push_video(&mut out, r);
                }
            }
            if end > hi {
                push_video(&mut out, piece.part(hi - pos, end - hi));
                tail_merged = true;
            }
        }
        pos = end;
    }
    if let Some(rep) = replacement {
        for r in rep {
            push_video(&mut out, r);
        }
    }
    out
}

fn tag_placed_text_clip_colors(placed: &mut [super::video::Placed], colors: TimelineSpace) {
    for p in placed {
        let Some(comp) = p.picture.composition.as_mut() else {
            continue;
        };
        for n in &mut comp.nodes {
            if let crate::model::Tool::TextPlus(t) = &mut n.tool {
                for s in &mut t.shading {
                    if s.uses_clip_image() {
                        s.timeline_colors = colors;
                    }
                }
            }
        }
    }
}

pub fn tag_text_clip_colors(pieces: &mut [VideoPiece], colors: TimelineSpace) {
    for piece in pieces {
        match piece {
            VideoPiece::Source { placed, .. }
            | VideoPiece::Generated { placed, .. }
            | VideoPiece::Adjustment { placed, .. } => {
                tag_placed_text_clip_colors(placed, colors);
            }
            VideoPiece::Flat { pieces, placed, .. } => {
                tag_placed_text_clip_colors(placed, colors);
                let mut inner = pieces.to_vec();
                tag_text_clip_colors(&mut inner, colors);
                *pieces = inner.into();
            }
            VideoPiece::Mix { under, over } => {
                tag_text_clip_colors(std::slice::from_mut(under.as_mut()), colors);
                for o in over {
                    tag_text_clip_colors(std::slice::from_mut(&mut o.piece), colors);
                }
            }
            VideoPiece::Black { .. } => {}
        }
    }
}

pub(super) fn colored(
    p: &Project,
    (a, b): (i64, i64),
    height: u32,
    led: bool,
) -> Result<(RenderPlan, Vec<LaneTrack>)> {
    let (mut plan, lanes) = plan_lanes(p, (a, b), height, led)?;
    plan.colors = match p.timeline_colors() {
        TimelineColors::Auto if (a, b) == (0, p.end()) => colors_in(p, &plan.video),
        _ => timeline_colors(p),
    };
    tag_text_clip_colors(&mut plan.video, plan.colors);
    Ok((plan, lanes))
}

pub(crate) fn with_prepared<T>(p: &Project, f: impl FnOnce(&Project) -> Result<T>) -> Result<T> {
    let lowered = crate::nesting::lowered(p);
    let p = lowered.as_ref().unwrap_or(p);
    let flat = crate::layers::flattened(p);
    let p = flat.as_ref().unwrap_or(p);
    let offline = offline(p);
    let p = offline.as_ref().unwrap_or(p);
    let grouped = grouped(p);
    f(grouped.as_ref().unwrap_or(p))
}

fn with_expanded<T>(
    p: &Project,
    f: impl FnOnce(&Project, Option<&Within>) -> Result<T>,
) -> Result<T> {
    match &expanded(p) {
        Some((q, w)) => f(q, Some(w)),
        None => f(p, None),
    }
}

fn planned_picture(
    p: &Project,
    (a, b): (i64, i64),
    height: u32,
) -> Result<(Vec<VideoPiece>, Option<Grade>)> {
    with_expanded(p, |p, within| {
        let video = planned_video(p, within, height, (a, b))?;
        let grade = p.timeline_grade().cloned().map(|mut g| {
            resolve_grade_follows(p, &mut g, (a, b), a, None);
            g
        });
        Ok((video, grade))
    })
}

pub(super) fn sound_mix(p: &Project, a: i64, b: i64) -> Result<(SoundMix, i64)> {
    with_prepared(p, |p| {
        let s = p.flat_settings();
        let lead = lead_for(p, a, s.fps);
        let span = (a - lead, b);
        let (audio, lanes, strips) = planned_audio(p, span)?;
        let mix = SoundMix {
            audio,
            strips,
            buses: planned_buses(p, span)?,
            ducking: crate::render::ducking::planned(p, &lanes, span)?,
            lead: s.fps.frame_to_sample(a, s.sample_rate)
                - s.fps.frame_to_sample(a - lead, s.sample_rate),
        };
        Ok((mix, lead))
    })
}

fn plan_lanes(
    p: &Project,
    (a, b): (i64, i64),
    height: u32,
    led: bool,
) -> Result<(RenderPlan, Vec<LaneTrack>)> {
    if a < 0 || b <= a {
        return Err(Error::invalid(format!("nothing to render in {a}..{b}")));
    }
    with_prepared(p, |p| {
        let s = &p.flat_settings();
        let (video, timeline_grade) = planned_picture(p, (a, b), height)?;
        let lead = match led {
            true => lead_for(p, a, s.fps),
            false => 0,
        };
        let span = (a - lead, b);
        let (audio, lanes, strips) = planned_audio(p, span)?;
        let mut buses = planned_buses(p, span)?;
        let bus = match p.monitor_track() {
            Some(id) => {
                let idx = buses.len();
                let format = p.track(id).map_or(TrackFormat::Stereo, |t| t.format);
                buses.push(BusMix {
                    id: id.to_string(),
                    format,
                    gain_db: 0.0,
                    silent: false,
                    outputs: Vec::new(),
                    sends: Vec::new(),
                    pan: 0.0,
                    vca_faders: Vec::new(),
                    vca_mutes: Vec::new(),
                    inserts: Vec::new(),
                    effects_order: Default::default(),
                    dynamics: None,
                    key: None,
                    key_bus: None,
                });
                idx
            }
            None => p.monitor(),
        };
        let ducking = crate::render::ducking::planned(p, &lanes, span)?;
        let plan = RenderPlan {
            fps: s.fps,
            width: s.width,
            height: s.height,
            sample_rate: s.sample_rate,
            channels: s.channels,
            frames: b - a,
            video,
            audio,
            ducking,
            strips,
            buses,
            bus,
            range: (a, b),
            lead,
            name: "timeline".into(),
            colors: TimelineSpace::Sdr,
            output_colors: output_colors(p),
            resize_filter: p.resize_filter(),
            output_lut: s.output_lut.clone(),
            timeline_grade,
            fields: false,
            fonts: p.fonts(),
        };
        Ok((plan, lanes))
    })
}
