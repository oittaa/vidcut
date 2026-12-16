use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use vidcut_project::model::SheetId;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::error::{Error, Result};
use vidcut_project::model::MediaId;
use vidcut_project::model::{
    ClipId, Grade, Hdr, MediaFile, Project, ProjectFont, ResizeFilter, TimelineColors,
    TimelineSpace, TrackFormat,
};
use vidcut_project::time::Rational;

use super::audio::{
    AudioPiece, BusMix, Ducking, SoundMix, Strip, is_first, lead_for, no_lead, planned_audio,
    planned_buses,
};
use super::expand::{Within, expanded, grouped, offline};
use super::follow::resolve_grade_follows;
use super::sounds::MixParts;
use super::video::{VideoPiece, file, origin_of};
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

pub fn timeline_colors(p: &Project, sheet_id: &SheetId) -> TimelineSpace {
    unpictured_colors(p).unwrap_or_else(|| pictured_colors(p, sheet_id))
}

pub fn unpictured_colors(p: &Project) -> Option<TimelineSpace> {
    Some(match p.timeline_colors() {
        TimelineColors::Sdr => TimelineSpace::Sdr,
        TimelineColors::P3D65 => TimelineSpace::P3D65,
        TimelineColors::P3D65Gamma24 => TimelineSpace::P3D65Gamma24,
        TimelineColors::P3Dci => TimelineSpace::P3Dci,
        TimelineColors::P3D60 => TimelineSpace::P3D60,
        TimelineColors::Rec2020 => TimelineSpace::Rec2020,
        TimelineColors::Pq => TimelineSpace::Pq,
        TimelineColors::Hlg => TimelineSpace::Hlg,
        TimelineColors::DaVinciWideGamut => TimelineSpace::DaVinciWideGamut,
        TimelineColors::Auto if may_be_hdr(p) => return None,
        TimelineColors::Auto => TimelineSpace::Sdr,
    })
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

pub fn auto_colors(p: &Project, sheet_id: &SheetId) -> TimelineSpace {
    match may_be_hdr(p) {
        true => pictured_colors(p, sheet_id),
        false => TimelineSpace::Sdr,
    }
}

fn pictured_colors(p: &Project, sheet_id: &SheetId) -> TimelineSpace {
    match video_span(p, sheet_id, 0, p.end(sheet_id)) {
        Ok(video) => colors_in(p, &video),
        Err(_) => TimelineSpace::Sdr,
    }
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
                    media
                        .and_then(|id| p.media(id))
                        .and_then(|m| m.info.video.as_ref())
                        .and_then(|v| v.hdr)
                })
            }
            VideoPiece::Source { color_space, .. } => color_space.hdr(),
            _ => None,
        };
        vidcut_project::export::color::PictureKind { hdr, depth: 0 }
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

    pub fn broken_composition(&self) -> Option<ClipId> {
        self.video
            .iter()
            .flat_map(VideoPiece::layers)
            .flat_map(|(layer, _)| layer.placed())
            .filter(|p| p.picture.composition.as_ref().is_some_and(|c| !c.shows()))
            .find_map(|p| p.clip)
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
            .map(|f| (f.to_path_buf(), vidcut_project::cube::stamp(f)))
            .collect()
    }

    /// The name of what the plan makes, for a cache. It changes with each
    /// setting and with each file that was saved again.
    pub fn digest(&self) -> Result<String> {
        let bytes = serde_json::to_vec(&(self, self.lut_stamps()))
            .map_err(|e| Error::internal(format!("the render plan: {e}")))?;
        Ok(vidcut_project::fingerprint::digest(&bytes))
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

pub fn flatten(p: &Project, sheet_id: &SheetId, a: i64, b: i64) -> Result<RenderPlan> {
    flatten_lanes(p, sheet_id, a, b).map(|(plan, _)| plan)
}

#[derive(Debug, Clone, PartialEq)]
pub struct LaneTrack {
    pub track: String,
    pub volume_db: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub plan: Arc<RenderPlan>,
    pub lanes: Vec<LaneTrack>,
}

pub fn flatten_lanes(
    p: &Project,
    sheet_id: &SheetId,
    a: i64,
    b: i64,
) -> Result<(RenderPlan, Vec<LaneTrack>)> {
    colored(p, sheet_id, (a, b), p.height(), false)
}

pub fn flatten_led(p: &Project, sheet_id: &SheetId, a: i64, b: i64) -> Result<RenderPlan> {
    colored(p, sheet_id, (a, b), p.height(), true).map(|(plan, _)| plan)
}

pub fn flatten_video(p: &Project, sheet_id: &SheetId, a: i64, b: i64) -> Result<RenderPlan> {
    let mut plan = flatten_video_in_colors(p, sheet_id, a, b, TimelineSpace::Sdr)?;
    plan.colors = match p.timeline_colors() {
        TimelineColors::Auto if (a, b) == (0, p.end(sheet_id)) => colors_in(p, &plan.video),
        _ => timeline_colors(p, sheet_id),
    };
    tag_text_clip_colors(&mut plan.video, plan.colors);
    Ok(plan)
}

pub fn flatten_video_in_colors(
    p: &Project,
    sheet_id: &SheetId,
    a: i64,
    b: i64,
    colors: TimelineSpace,
) -> Result<RenderPlan> {
    if a < 0 || b <= a {
        return Err(Error::invalid(format!("nothing to render in {a}..{b}")));
    }
    with_near(p, sheet_id, (a, b), |p| {
        let mut plan = framed(p, (a, b));
        (plan.video, plan.timeline_grade) = planned_picture(p, sheet_id, (a, b), p.height())?;
        plan.colors = colors;
        tag_text_clip_colors(&mut plan.video, colors);
        Ok(plan)
    })
}

pub fn video_span(p: &Project, sheet_id: &SheetId, a: i64, b: i64) -> Result<Vec<VideoPiece>> {
    if a < 0 || b <= a {
        return Err(Error::invalid(format!("nothing to render in {a}..{b}")));
    }
    with_near(p, sheet_id, (a, b), |p| {
        with_expanded(p, sheet_id, |p, within| {
            planned_video(p, sheet_id, within, p.height(), (a, b))
        })
    })
}

fn tag_placed_text_clip_colors(placed: &mut [super::video::Placed], colors: TimelineSpace) {
    for p in placed {
        let Some(comp) = p.picture.composition.as_mut() else {
            continue;
        };
        for n in &mut comp.nodes {
            if let vidcut_project::model::Tool::TextPlus(t) = &mut n.tool {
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
    sheet_id: &SheetId,
    (a, b): (i64, i64),
    height: u32,
    led: bool,
) -> Result<(RenderPlan, Vec<LaneTrack>)> {
    let (mut plan, lanes) = plan_lanes(p, sheet_id, (a, b), height, led)?;
    plan.colors = match p.timeline_colors() {
        TimelineColors::Auto if (a, b) == (0, p.end(sheet_id)) => colors_in(p, &plan.video),
        _ => timeline_colors(p, sheet_id),
    };
    tag_text_clip_colors(&mut plan.video, plan.colors);
    Ok((plan, lanes))
}

pub fn with_prepared<T>(
    p: &Project,
    sheet_id: &SheetId,
    f: impl FnOnce(&Project) -> Result<T>,
) -> Result<T> {
    let lowered = vidcut_project::nesting::lowered(p, sheet_id);
    let p = lowered.as_ref().unwrap_or(p);
    let flat = vidcut_project::layers::flattened(p, sheet_id);
    let p = flat.as_ref().unwrap_or(p);
    let offline = offline(p, sheet_id);
    let p = offline.as_ref().unwrap_or(p);
    let grouped = grouped(p, sheet_id);
    f(grouped.as_ref().unwrap_or(p))
}

pub(super) fn with_near<T>(
    p: &Project,
    sheet_id: &SheetId,
    (a, b): (i64, i64),
    f: impl FnOnce(&Project) -> Result<T>,
) -> Result<T> {
    let near = (a > 0 || b < p.end(sheet_id)).then(|| super::near::near(p, sheet_id, (a, b)));
    with_prepared(near.as_ref().unwrap_or(p), sheet_id, f)
}

pub(super) fn with_expanded<T>(
    p: &Project,
    sheet_id: &SheetId,
    f: impl FnOnce(&Project, Option<&Within>) -> Result<T>,
) -> Result<T> {
    match &expanded(p, sheet_id) {
        Some((q, w)) => f(q, Some(w)),
        None => f(p, None),
    }
}

fn planned_picture(
    p: &Project,
    sheet_id: &SheetId,
    (a, b): (i64, i64),
    height: u32,
) -> Result<(Vec<VideoPiece>, Option<Grade>)> {
    with_expanded(p, sheet_id, |p, within| {
        let video = planned_video(p, sheet_id, within, height, (a, b))?;
        let grade = p.timeline_grade().cloned().map(|mut g| {
            resolve_grade_follows(p, sheet_id, &mut g, (a, b), a, None);
            g
        });
        Ok((video, grade))
    })
}

pub(super) fn sound_mix(
    p: &Project,
    sheet_id: &SheetId,
    a: i64,
    b: i64,
) -> Result<(SoundMix, i64)> {
    with_prepared(p, sheet_id, |p| {
        let s = p.flat_settings();
        let lead = lead_for(p, sheet_id, a, s.fps);
        let span = (a - lead, b);
        let (audio, lanes, strips) = planned_audio(p, sheet_id, span)?;
        let mix = SoundMix {
            audio,
            strips,
            buses: planned_buses(p, sheet_id, span)?,
            ducking: crate::render::ducking::planned(p, sheet_id, &lanes, span)?,
            lead: s.fps.frame_to_sample(a, s.sample_rate)
                - s.fps.frame_to_sample(a - lead, s.sample_rate),
        };
        Ok((mix, lead))
    })
}

pub fn framed(p: &Project, (a, b): (i64, i64)) -> RenderPlan {
    let s = p.flat_settings();
    RenderPlan {
        fps: s.fps,
        width: s.width,
        height: s.height,
        sample_rate: s.sample_rate,
        channels: s.channels,
        frames: b - a,
        video: Vec::new(),
        audio: Vec::new(),
        ducking: Vec::new(),
        strips: Vec::new(),
        buses: Vec::new(),
        bus: p.monitor(),
        range: (a, b),
        lead: 0,
        name: "timeline".into(),
        colors: TimelineSpace::Sdr,
        output_colors: output_colors(p),
        resize_filter: p.resize_filter(),
        output_lut: s.output_lut,
        timeline_grade: None,
        fields: false,
        fonts: p.fonts(),
    }
}

fn heard(p: &Project, sheet_id: &SheetId, plan: &mut RenderPlan) -> Result<Vec<LaneTrack>> {
    let span = (plan.range.0 - plan.lead, plan.range.1);
    let (audio, lanes, strips) = planned_audio(p, sheet_id, span)?;
    plan.audio = audio;
    plan.strips = strips;
    plan.buses = planned_buses(p, sheet_id, span)?;
    if let Some(id) = p.monitor_track(sheet_id) {
        plan.bus = plan.buses.len();
        plan.buses.push(BusMix {
            id: id.to_string(),
            format: p
                .track(sheet_id, id)
                .map_or(TrackFormat::Stereo, |t| t.format),
            ..BusMix::default()
        });
    }
    plan.ducking = crate::render::ducking::planned(p, sheet_id, &lanes, span)?;
    Ok(lanes)
}

fn plan_lanes(
    p: &Project,
    sheet_id: &SheetId,
    (a, b): (i64, i64),
    height: u32,
    led: bool,
) -> Result<(RenderPlan, Vec<LaneTrack>)> {
    if a < 0 || b <= a {
        return Err(Error::invalid(format!("nothing to render in {a}..{b}")));
    }
    with_prepared(p, sheet_id, |p| {
        let mut plan = framed(p, (a, b));
        (plan.video, plan.timeline_grade) = planned_picture(p, sheet_id, (a, b), height)?;
        if led {
            plan.lead = lead_for(p, sheet_id, a, plan.fps);
        }
        let lanes = heard(p, sheet_id, &mut plan)?;
        Ok((plan, lanes))
    })
}

pub fn flatten_sound(p: &Project, sheet_id: &SheetId, a: i64, b: i64) -> Result<Sound> {
    with_prepared(p, sheet_id, |p| {
        let mut plan = framed(p, (a, b));
        let lanes = heard(p, sheet_id, &mut plan)?;
        Ok(Sound {
            plan: plan.into(),
            lanes,
        })
    })
}

pub fn media_origin(p: &Project, media: MediaId) -> Result<(MediaFile, f64)> {
    Ok(origin_of(file(p, media)?))
}
