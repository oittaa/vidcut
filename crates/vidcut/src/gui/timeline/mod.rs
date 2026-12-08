pub mod automation;
pub mod cues;
pub mod edits;
pub mod fades;
pub mod geometry;
pub mod gesture;
pub mod paint;
pub mod smart;
pub mod stacked;
pub mod takes;
pub mod tools;
mod view;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, FontId, Key, Pos2, Rect, RichText, Sense, pos2, vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use vidcut_core::automation::Param;
use vidcut_core::model::{
    ADAPTIVE_MOST, Clip, ClipCache, ClipRetime, Ease, ElasticWave, MarkPart, PictureTool,
    PictureTransition, Project, Speed, Track, TrackFormat, TrackKind, USUAL_X_LEVEL, USUAL_X_POINT,
};
use vidcut_core::ops::implied::Implied;
use vidcut_core::ops::{self, Edge, MAIN};
use vidcut_core::render_cache::Part;
use vidcut_core::request::{ClipView, EditTool, Page, ViewerMode};
use vidcut_core::shortcuts::Action;

use crate::gui::compound::NewCompound;
use crate::gui::shortcuts::Fired;
use crate::gui::subclip::NewSubclip;
use crate::gui::theme;
use crate::gui::workspace::{Workspace, dim};
use crate::live::PlayerId;
use geometry::{Heights, Hit, MARK_BAND, NEW_TRACK_STRIP, Rows, Scale, Snap, hit_rows};
use gesture::{Ctx, Drag, Gesture, HELD_FRAME, Preview, swipe};
use paint::{Assets, Look};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Out,
    In,
    Both,
    Audio,
}

pub(crate) fn all_edit_points(p: &Project) -> Vec<i64> {
    let mut v: Vec<i64> = p.tracks.iter().flat_map(Track::edit_points).collect();
    v.sort_unstable();
    v.dedup();
    v
}

pub(crate) fn edit_at(p: &Project, at: i64) -> Option<EditSel> {
    [TrackKind::Video, TrackKind::Audio]
        .into_iter()
        .find_map(|kind| {
            let mut rows = p.tracks_of(kind);
            rows.sort_by_key(|&i| p.tracks[i].number());
            rows.into_iter().find_map(|i| {
                let t = &p.tracks[i];
                let ends = t.clips.iter().any(|c| c.end() == at);
                let starts = t.clips.iter().any(|c| c.start == at);
                let side = match (ends, starts) {
                    (true, true) => Side::Both,
                    (false, true) => Side::In,
                    (true, false) => Side::Out,
                    (false, false) => return None,
                };
                Some(EditSel {
                    at,
                    side,
                    track: TrackRef::of(&t.id)?,
                })
            })
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditSel {
    pub at: i64,
    pub side: Side,
    pub track: TrackRef,
}

impl EditSel {
    pub fn same(&self, other: &Self) -> bool {
        self.track == other.track
            && self.at == other.at
            && (self.side == Side::Audio) == (other.side == Side::Audio)
    }
}

pub(crate) fn gap_at(t: &Track, f: i64) -> Option<(i64, i64)> {
    if t.clips.iter().any(|c| c.start <= f && f < c.end()) {
        return None;
    }
    let next = t.clips.iter().map(|c| c.start).filter(|&s| s > f).min()?;
    let prev = t.clips.iter().map(Clip::end).filter(|&e| e <= f).max();
    Some((prev.unwrap_or(0), next))
}

const GAP_EDGE: f32 = 10.0;

fn gap_grab(p: &Project, rows: &Rows, scale: &Scale, pos: Pos2) -> Option<Gesture> {
    let row = rows.at(pos.y)?;
    let t = p.track(&row.track)?;
    let (a, b) = gap_at(t, scale.frame(pos.x).floor() as i64)?;
    let near = |x: i64| (pos.x - scale.xf(x)).abs() <= GAP_EDGE;
    let edge = match (near(a), near(b)) {
        (_, true) => Edge::Tail,
        (true, false) => Edge::Head,
        (false, false) => return None,
    };
    Some(Gesture::GapTrim {
        track: t.id.clone(),
        gap: (a, b),
        edge,
    })
}

pub(crate) fn ripples(p: &Project, clip: &str) -> bool {
    p.find_clip(clip).is_some_and(|(ti, ci)| {
        let start = p.tracks[ti].clips[ci].start;
        p.tracks[ti].id == MAIN
            || p.track(MAIN)
                .is_none_or(|v1| v1.clips.iter().all(|x| x.end() <= start))
    })
}

fn blade_at(p: &Project, id: &str, scale: &Scale, x: f32, playhead: Option<i64>) -> Option<i64> {
    let under = scale.under(x);
    let at = playhead
        .filter(|&h| ((h - under) as f64 * scale.ppf).abs() <= f64::from(geometry::SNAP_PX))
        .unwrap_or(under);
    p.clip(id)
        .filter(|c| c.start < at && at < c.end())
        .map(|_| at)
}

fn linked_edits(p: &Project, found: Vec<EditSel>) -> Vec<EditSel> {
    let mut out = found.clone();
    for e in &found {
        let Some(t) = p.track(&e.track.id()) else {
            continue;
        };
        for c in t
            .clips
            .iter()
            .filter(|c| c.start == e.at || c.end() == e.at)
        {
            let head = c.start == e.at;
            for id in p.tied(&c.id) {
                let (Some(x), Some(track)) = (p.clip(&id), TrackRef::of_clip(p, &id)) else {
                    continue;
                };
                let at = if head { x.start } else { x.end() };
                let s = EditSel {
                    at,
                    side: Side::Both,
                    track,
                };
                if !out.iter().any(|y| y.same(&s)) {
                    out.push(s);
                }
            }
        }
    }
    out
}

fn hit_edit(p: &Project, what: &Hit) -> Option<EditSel> {
    let (id, at, side) = match what {
        Hit::Edge(id, Edge::Head) => (id, p.clip(id)?.start, Side::In),
        Hit::Edge(id, Edge::Tail) => (id, p.clip(id)?.end(), Side::Out),
        Hit::Roll { outgoing, .. } => (outgoing, p.clip(outgoing)?.end(), Side::Both),
        Hit::AudioEdit { clip, edge } => (clip, audio_edge(p, clip, *edge)?, Side::Audio),
        _ => return None,
    };
    let track = TrackRef::of_clip(p, id)?;
    Some(EditSel { at, side, track })
}

pub(crate) fn repaint_in(ctx: &egui::Context, wait: Duration) {
    ctx.request_repaint_after(wait);
}

pub(crate) fn audio_edge(p: &Project, id: &str, edge: Edge) -> Option<i64> {
    let c = p.clip(id)?;
    let s = if geometry::sounds(c) {
        c
    } else {
        let link = c.link?;
        p.tracks_of(TrackKind::Audio)
            .into_iter()
            .map(|i| &p.tracks[i])
            .flat_map(|t| {
                t.clips
                    .iter()
                    .filter(move |x| x.link == Some(link))
                    .map(move |x| (t.number(), x))
            })
            .min_by_key(|&(n, _)| std::cmp::Reverse(n))?
            .1
    };
    Some(if edge == Edge::Tail { s.end() } else { s.start })
}

pub(crate) fn audio_edit_at(p: &Project, t: &Track, at: i64) -> Option<(String, Edge)> {
    let edges: Vec<(&Clip, i64, i64)> = if t.kind == TrackKind::Video {
        geometry::band(p, t)
            .into_iter()
            .map(|b| (b.picture, b.sound.start, b.sound.end()))
            .collect()
    } else {
        t.clips
            .iter()
            .filter(|c| geometry::sounds(c))
            .map(|c| (c, c.start, c.end()))
            .collect()
    };
    [Edge::Tail, Edge::Head].into_iter().find_map(|edge| {
        edges
            .iter()
            .find(|&&(_, head, tail)| at == if edge == Edge::Tail { tail } else { head })
            .map(|(c, ..)| (c.id.clone(), edge))
    })
}

#[derive(Debug)]
pub struct SentTrim {
    until: u64,
    project: Arc<Project>,
    since: std::time::Instant,
}

pub(crate) fn edit_exists(p: &Project, e: &EditSel) -> bool {
    let Some(t) = p.track(&e.track.id()) else {
        return false;
    };
    match e.side {
        Side::Audio => audio_edit_at(p, t, e.at).is_some(),
        _ => t.clips.iter().any(|c| c.start == e.at || c.end() == e.at),
    }
}

pub(crate) fn audio_at_cut(p: &Project, t: &Track, picture: i64) -> i64 {
    audio_points(p, t)
        .into_iter()
        .find(|&(cut, _)| cut == picture)
        .map_or(picture, |(_, at)| at)
}

pub(crate) fn audio_points(p: &Project, t: &Track) -> Vec<(i64, i64)> {
    if t.kind == TrackKind::Video {
        return geometry::band(p, t)
            .iter()
            .flat_map(|b| {
                [
                    (b.picture.start, b.sound.start),
                    (b.picture.end(), b.sound.end()),
                ]
            })
            .collect();
    }
    audio_edits(t).collect()
}

fn audio_edits(t: &Track) -> impl Iterator<Item = (i64, i64)> + '_ {
    t.clips
        .iter()
        .filter(|c| geometry::sounds(c))
        .flat_map(|c| [(c.start, c.start), (c.end(), c.end())])
}

pub(crate) fn nearest_edit(t: &Track, near: i64, side: Side) -> Option<i64> {
    let points: Vec<(i64, i64)> = match side {
        Side::Out => t.clips.iter().map(|c| (c.end(), c.end())).collect(),
        Side::In => t.clips.iter().map(|c| (c.start, c.start)).collect(),
        Side::Both => t.edit_points().into_iter().map(|e| (e, e)).collect(),
        Side::Audio => audio_edits(t).collect(),
    };
    closest_cut(points, near)
}

fn closest_cut(points: Vec<(i64, i64)>, near: i64) -> Option<i64> {
    points
        .into_iter()
        .min_by_key(|&(cut, _)| ((cut - near).abs(), cut))
        .map(|(_, at)| at)
}

pub const ZOOM: std::ops::RangeInclusive<f64> = 0.01..=40.0;
const WHEEL_ZOOM_POINTS: f32 = 200.0;
pub const BORING_SECS: std::ops::RangeInclusive<f64> = 1.0..=300.0;
pub const JUMP_FRAMES: std::ops::RangeInclusive<i64> = 1..=120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackRef {
    pub audio: bool,
    pub n: u16,
}

impl TrackRef {
    pub const MAIN: Self = Self { audio: false, n: 1 };

    pub fn of(id: &str) -> Option<Self> {
        let (kind, n) = id.split_at_checked(1)?;
        Some(Self {
            audio: match kind {
                "V" => false,
                "A" => true,
                _ => return None,
            },
            n: n.parse().ok()?,
        })
    }

    pub fn of_clip(p: &Project, id: &str) -> Option<Self> {
        let (t, _) = p.find_clip(id)?;
        Self::of(&p.tracks[t].id)
    }

    pub fn id(self) -> String {
        format!("{}{}", if self.audio { 'A' } else { 'V' }, self.n)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub fixed_playhead: bool,
    pub snapping: bool,
    pub trim_to_audio: bool,
    pub linked_selection: bool,
    pub safe_edit: bool,
    pub names: bool,
    pub durations: bool,
    pub status: bool,
    pub clip_view: ClipView,
    pub waveforms: bool,
    pub subtitle_tracks: bool,
    pub stacked_timelines: bool,
    pub fixed_at: f32,
    pub non_rectified: bool,
    pub full_waveforms: bool,
    pub waveform_borders: bool,
    pub waveform_zoom: f32,
    pub ppf: f64,
    pub boring: bool,
    pub boring_secs: f64,
    pub jump_frames: i64,
    pub dynamic_mode: tools::DynamicMode,
    pub minimize_subtitles: bool,
    pub extend_beyond: bool,
    pub exclusive_solo: bool,
    pub multiview: bool,
    pub layers: bool,
    pub layered: bool,
    pub preview_marks: bool,
    pub selection_follows_playhead: bool,
    pub flag_color: String,
    pub hidden_flags: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            fixed_playhead: true,
            snapping: true,
            trim_to_audio: false,
            linked_selection: true,
            safe_edit: false,
            names: true,
            durations: true,
            status: true,
            clip_view: ClipView::Filmstrip,
            waveforms: true,
            subtitle_tracks: true,
            stacked_timelines: false,
            fixed_at: 0.5,
            non_rectified: true,
            full_waveforms: true,
            waveform_borders: false,
            waveform_zoom: 1.0,
            ppf: 4.0,
            boring: false,
            boring_secs: 30.0,
            jump_frames: 10,
            dynamic_mode: tools::DynamicMode::Slip,
            minimize_subtitles: false,
            extend_beyond: false,
            exclusive_solo: false,
            multiview: true,
            layers: false,
            layered: false,
            preview_marks: true,
            selection_follows_playhead: false,
            flag_color: ops::MARKER_COLORS[0].to_string(),
            hidden_flags: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub(super) struct DragPreviewCache {
    base: Arc<Project>,
    preview: Preview,
    moved: Option<Arc<Project>>,
}

#[derive(Debug)]
pub(super) struct DrawnCache {
    project: Arc<Project>,
    placed: Option<Arc<paint::Placed>>,
    pool: Option<Arc<HashMap<String, usize>>>,
    sync: Option<Arc<HashMap<String, i64>>>,
}

fn drag_moved_with(
    cache: &mut Option<DragPreviewCache>,
    p: &Arc<Project>,
    preview: &Preview,
) -> Option<Arc<Project>> {
    if !preview.has_moved() {
        *cache = None;
        return None;
    }
    if let Some(c) = cache.as_ref()
        && Arc::ptr_eq(&c.base, p)
        && c.preview.same_move(preview)
    {
        return c.moved.clone();
    }
    let moved = preview.moved(p).map(Arc::new);
    *cache = Some(DragPreviewCache {
        base: p.clone(),
        preview: preview.clone(),
        moved: moved.clone(),
    });
    moved
}

#[derive(Debug)]
pub struct ActiveDrag {
    pub drag: Drag,
    pub upper: bool,
    pub preview: Preview,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowKey {
    pub timeline: Option<String>,
    pub compound_depth: usize,
    pub at: i64,
    pub clip: Option<String>,
}

#[derive(Debug)]
pub struct TimelineView {
    pub options: Options,
    pub epoch: Instant,
    pub snap_flipped: bool,
    pub scroll: f64,
    pub rows_lift: f32,
    pub heights: HashMap<String, view::TrackHeights>,
    pub resizing: Option<(String, f32)>,
    pub placing_playhead: bool,
    pub drag: Option<ActiveDrag>,
    pub edit: Option<EditSel>,
    pub edits: Vec<EditSel>,
    pub gap: Option<(TrackRef, i64, i64)>,
    pub chosen: (Vec<String>, Vec<String>),
    pub trim_open: bool,
    pub transition: Option<(TrackRef, i64)>,
    pub transition_menu: Option<bool>,
    pub ruler_menu: Option<bool>,
    pub fade_dialog: Option<fades::FadeDialog>,
    pub fade_in_frames: bool,
    pub transition_frames: Option<(TrackRef, i64, i64)>,
    pub transition_color: Option<(TrackRef, i64, [u8; 3], egui::Id)>,
    pub transition_values: Option<(TrackRef, i64, PictureTransition)>,
    pub clip_menu: Option<(bool, String)>,
    pub keys: Vec<(String, i64)>,
    pub keys_copied: Option<String>,
    pub key_menu: Option<(bool, String, i64)>,
    pub elastic_key: Option<(String, i64)>,
    pub elastic_view: Option<(String, String)>,
    pub clear_timing: Option<Vec<String>>,
    pub scrub_sent: Option<i64>,
    pub swipe: Option<(f64, Instant)>,
    pub smart: smart::Idle,
    pub marker_dialog: Option<MarkerDialog>,
    pub duration_dialog: Option<String>,
    pub delete_track: Option<String>,
    pub speed_dialog: Option<SpeedDialog>,
    pub speed_ripple: bool,
    pub section_list: Option<SectionSpeed>,
    pub section_dialog: Option<SectionSpeed>,
    pub silence: Option<tools::SilenceDialog>,
    pub normalize: Option<super::normalize::NormalizeDialog>,
    pub normalize_last: Option<super::normalize::Choice>,
    pub batch_fades: Option<super::batch_fades::BatchDialog>,
    pub batch_last: Option<super::batch_fades::Settings>,
    pub equalizer: Option<super::equalizer::Draft>,
    pub track_naming: Option<(String, String)>,
    pub leveler: Option<super::leveler::GainDrag>,
    pub steady: Option<super::stabilize::Drag>,
    pub compressor: Option<super::compressor::CompressorDialog>,
    pub noise: Option<super::noise::NoiseDialog>,
    pub reverb: Option<super::reverb::ReverbDialog>,
    pub plugin: Option<super::plugin_window::PluginDialog>,
    pub attributes: Option<super::attributes::AttributesDialog>,
    pub paste_last: Option<super::attributes::PasteChoice>,
    pub boring_dialog: Option<(f64, i64)>,
    pub dynamic: Option<tools::Dynamic>,
    pub tool: EditTool,
    pub tool_hold: Option<(Action, EditTool, bool)>,
    pub strip_drag: Option<(EditSel, i64)>,
    pub landing: Option<(i64, Instant, i64)>,
    pub heard: bool,
    pub layout: Option<Layout>,
    pub tracks: usize,
    pub rev: u64,
    pub sent_trim: Option<SentTrim>,
    pub enlarged: Option<String>,
    pub(super) drawn: Option<DrawnCache>,
    pub(super) drag_cache: Option<DragPreviewCache>,
    pub cue_menu: Option<cues::CueMenu>,
    pub(super) adding: Option<crate::gui::export::Ask>,
    pub cue_dialog: Option<crate::gui::subtitles::CueDialog>,
    pub(crate) cue_landings: Vec<crate::gui::subtitles::Landing>,
    pub(super) cue_listed: Option<String>,
    pub track_dialog: Option<crate::gui::subtitles::TrackDialog>,
    pub(super) adding_title: Option<crate::gui::export::Ask>,
    pub title_dialog: Option<crate::gui::titles::TitleDialog>,
    pub(crate) title_grab: crate::gui::onscreen::Grab,
    pub(crate) picture_grab: crate::gui::placing::Grab,
    pub(super) files: Option<crate::gui::subtitles::Files>,
    pub(super) retime: Option<crate::gui::retime::Retime>,
    pub(crate) subtitles_sent: Option<crate::gui::subtitles::SubtitlesKey>,
    pub project: Option<std::path::PathBuf>,
    pub takes: Option<takes::TakePanel>,
    pub stacked: stacked::StackedTimelines,
    pub follow_key: Option<FollowKey>,
}

impl Default for TimelineView {
    fn default() -> Self {
        Self {
            options: Options::default(),
            epoch: Instant::now(),
            snap_flipped: false,
            scroll: 0.0,
            rows_lift: 0.0,
            heights: HashMap::new(),
            resizing: None,
            placing_playhead: false,
            drag: None,
            edit: None,
            trim_open: false,
            edits: Vec::new(),
            gap: None,
            chosen: Default::default(),
            transition: None,
            transition_menu: None,
            ruler_menu: None,
            fade_dialog: None,
            fade_in_frames: false,
            transition_frames: None,
            transition_color: None,
            transition_values: None,
            clip_menu: None,
            keys: Vec::new(),
            keys_copied: None,
            key_menu: None,
            elastic_key: None,
            elastic_view: None,
            clear_timing: None,
            scrub_sent: None,
            swipe: None,
            smart: smart::Idle::default(),
            marker_dialog: None,
            duration_dialog: None,
            delete_track: None,
            speed_dialog: None,
            speed_ripple: false,
            section_list: None,
            section_dialog: None,
            enlarged: None,
            silence: None,
            normalize: None,
            equalizer: None,
            track_naming: None,
            leveler: None,
            steady: None,
            compressor: None,
            noise: None,
            reverb: None,
            plugin: None,
            attributes: None,
            paste_last: None,
            normalize_last: None,
            batch_fades: None,
            batch_last: None,
            boring_dialog: None,
            dynamic: None,
            tool: EditTool::Selection,
            tool_hold: None,
            strip_drag: None,
            landing: None,
            heard: false,
            layout: None,
            tracks: 0,
            rev: 0,
            sent_trim: None,
            drawn: None,
            drag_cache: None,
            cue_menu: None,
            adding: None,
            cue_dialog: None,
            cue_landings: Vec::new(),
            cue_listed: None,
            track_dialog: None,
            adding_title: None,
            title_dialog: None,
            title_grab: Default::default(),
            picture_grab: Default::default(),
            files: None,
            retime: None,
            subtitles_sent: None,
            project: None,
            takes: None,
            stacked: stacked::StackedTimelines::default(),
            follow_key: None,
        }
    }
}

impl TimelineView {
    pub fn switch_project(&mut self, project: Option<std::path::PathBuf>) {
        *self = Self {
            options: std::mem::take(&mut self.options),
            snap_flipped: self.snap_flipped,
            fade_in_frames: self.fade_in_frames,
            normalize_last: self.normalize_last.take(),
            batch_last: self.batch_last.take(),
            heard: self.heard,
            project,
            ..Self::default()
        };
    }

    pub fn set_edit(&mut self, e: Option<EditSel>) {
        self.gap = None;
        self.trim_open &= e.is_some();
        self.edit = e;
        self.edits.clear();
    }

    pub fn toggle_edit(&mut self, e: EditSel) {
        if let Some(main) = self.edit.filter(|x| x.same(&e)) {
            self.edit = (main.side != e.side).then_some(e);
            return;
        }
        let had = self.edits.iter().position(|x| x.same(&e));
        if let Some(i) = had
            && self.edits.remove(i).side == e.side
        {
            return;
        }
        self.edits.extend(self.edit.take());
        self.edit = Some(e);
    }

    pub fn selected_edits(&self) -> Vec<EditSel> {
        self.edits.iter().copied().chain(self.edit).collect()
    }

    pub fn lead_edit(&self) -> Option<EditSel> {
        self.edit.or_else(|| self.edits.last().copied())
    }

    fn drawn_cache(&mut self, p: &Arc<Project>) -> &mut DrawnCache {
        let same = self
            .drawn
            .as_ref()
            .is_some_and(|c| Arc::ptr_eq(&c.project, p));
        if !same {
            self.drawn = Some(DrawnCache {
                project: p.clone(),
                placed: None,
                pool: None,
                sync: None,
            });
        }
        self.drawn.as_mut().expect("set above")
    }

    fn placed_for(&mut self, p: &Arc<Project>) -> Arc<paint::Placed> {
        let cache = self.drawn_cache(p);
        cache
            .placed
            .get_or_insert_with(|| Arc::new(paint::placed(p)))
            .clone()
    }

    fn pool_for(&mut self, p: &Arc<Project>) -> Arc<HashMap<String, usize>> {
        let cache = self.drawn_cache(p);
        cache
            .pool
            .get_or_insert_with(|| Arc::new(paint::pool_index(p)))
            .clone()
    }

    fn sync_for(&mut self, p: &Arc<Project>) -> Arc<HashMap<String, i64>> {
        let cache = self.drawn_cache(p);
        cache
            .sync
            .get_or_insert_with(|| Arc::new(ops::linked::offsets(p)))
            .clone()
    }

    fn drag_moved(&mut self, p: &Arc<Project>) -> Option<Arc<Project>> {
        let Some(d) = &self.drag else {
            self.drag_cache = None;
            return None;
        };
        drag_moved_with(&mut self.drag_cache, p, &d.preview)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpeedDialog {
    pub percent: f64,
    pub reverse: bool,
    pub freeze: bool,
    pub ripple: bool,
    pub retime: ClipRetime,
    pub stretch: bool,
}

impl SpeedDialog {
    pub const PERCENT: std::ops::RangeInclusive<f64> =
        *Speed::RANGE.start() * 100.0..=*Speed::RANGE.end() * 100.0;

    pub fn of(speed: f64, ripple: bool) -> Self {
        SpeedDialog {
            percent: if speed == 0.0 {
                100.0
            } else {
                speed.abs() * 100.0
            },
            reverse: speed < 0.0,
            freeze: speed == 0.0,
            ripple,
            retime: ClipRetime::Project,
            stretch: false,
        }
    }

    pub fn set_percent(&mut self, percent: f64) {
        self.percent = percent.clamp(*Self::PERCENT.start(), *Self::PERCENT.end());
    }

    pub fn speed(&self) -> f64 {
        if self.freeze {
            0.0
        } else if self.reverse {
            -self.percent / 100.0
        } else {
            self.percent / 100.0
        }
    }

    pub fn params(&self, clips: &[String]) -> Value {
        let keyframes = if self.stretch { "stretch" } else { "maintain" };
        json!({
            "clips": clips, "speed": self.speed(), "ripple": self.ripple, "keyframes": keyframes,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SectionSpeed {
    pub clip: String,
    pub at: i64,
    pub percent: f64,
    pub anchor: Rect,
}

#[derive(Debug, Clone)]
pub struct MarkerDialog {
    pub id: String,
    pub name: String,
    pub note: String,
    pub keywords: String,
    pub color: String,
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub upper_ruler: Rect,
    pub upper: Rows,
    pub upper_scale: Scale,
    pub lower_ruler: Rect,
    pub lower: Rows,
    pub lower_scale: Scale,
}

const UPPER_RULER: f32 = 24.0;
const UPPER_TRACK: f32 = 18.0;
const UPPER_OTHER: f32 = 18.0;
const LOWER_ROWS: [f32; 3] = [130.0, 80.0, 60.0];
const LOWER_SUBTITLE: f32 = 40.0;
const LOWER_SUBTITLE_MINIMIZED: f32 = 22.0;
const LEAST_ROW: f32 = 22.0;
const PICTURES_LEAST: f32 = 40.0;
const LOWER_RULER: f32 = 30.0;
const AUDIO_PAGE_ROW: f32 = 96.0;
const TRAY_GAP: f32 = 4.0;
const PATH_BAR: f32 = 24.0;
const HEADER: f32 = 200.0;
const BOX_CONTROL: f32 = 18.0;
const SWATCH: f32 = 20.0;
const SWATCH_GAP: f32 = 4.0;
const RING: f32 = 3.0;
const BADGE: f32 = 24.0;
const EDGE_GLOW: f32 = 0.68;

mod icon {
    pub use egui_phosphor::regular::{
        ARROW_SQUARE_IN as INSERT_CLIP, ARROWS_IN_LINE_HORIZONTAL as DYNAMIC_TRIM,
        ARROWS_IN_LINE_VERTICAL as SHRINK, ARROWS_LEFT_RIGHT as RIPPLE,
        ARROWS_OUT_LINE_HORIZONTAL as SYNC_LOCK, ARROWS_OUT_LINE_VERTICAL as ENLARGE,
        BOOKMARK_SIMPLE as MARKER, BRACKETS_SQUARE as TRIM_TOOL, CARET_DOWN as CLIP_FILTER,
        CURSOR as SELECTION_TOOL, DIAMONDS_FOUR as KEYFRAMES, EYE as VIDEO_ON,
        EYE_SLASH as VIDEO_OFF, FILM_STRIP as VIDEO_ONLY, KNIFE as BLADE_TOOL,
        LAYOUT as VIEW_OPTIONS, LINK as LINKED, LINK_BREAK as UNLINKED,
        LIST_PLUS as TIMELINE_ACTIONS, LOCK_KEY as POSITION_LOCK, LOCK_SIMPLE as LOCKED,
        LOCK_SIMPLE_OPEN as UNLOCKED, MAGNET as SNAP, MUSIC_NOTES as AUDIO_ONLY,
        PENCIL_SIMPLE as EDIT_ACTIONS, SCISSORS as SPLIT, SLIDERS_HORIZONTAL as TIMELINE_OPTIONS,
        SPEAKER_HIGH as AUDIO_ON, SPEAKER_SLASH as AUDIO_OFF, SWAP as REPLACE_CLIP,
        TRAY_ARROW_DOWN as OVERWRITE_CLIP,
    };
}

fn upper_others(p: &Project) -> f32 {
    (p.tracks.len().saturating_sub(1) + p.subtitles.len()).min(6) as f32
}

fn upper_height(p: &Project, one: bool) -> f32 {
    match one {
        true => 0.0,
        false => UPPER_RULER + UPPER_TRACK + UPPER_OTHER * upper_others(p) + 6.0,
    }
}

fn tracks_least(p: &Project, one: bool) -> f32 {
    upper_height(p, one) + LOWER_RULER + 2.0 + LOWER_ROWS[0]
}

fn icon_toggle(ui: &mut egui::Ui, icon: &str, name: &str, on: bool) -> egui::Response {
    let size = (ui.max_rect().width() - 4.0).clamp(11.0, 15.0);
    let r = ui.add(egui::Button::selectable(on, RichText::new(icon).size(size)));
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    r
}

fn spread(area: Rect, n: usize) -> Vec<Rect> {
    let w = area.width() / n as f32;
    (0..n)
        .map(|i| {
            let x = area.left() + w * i as f32;
            Rect::from_min_max(pos2(x, area.top()), pos2(x + w, area.bottom()))
        })
        .collect()
}

fn slot(ui: &mut egui::Ui, cell: Rect) -> egui::Ui {
    let row = Rect::from_center_size(cell.center(), vec2(cell.width(), BOX_CONTROL + 4.0));
    ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    )
}

pub(super) fn label_line(ui: &egui::Ui, label: Rect) {
    let x = label.left().round() - 0.5;
    ui.painter().vline(
        x,
        label.y_range(),
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
}

fn format_label(ui: &egui::Ui, at: Rect, t: &Track) {
    ui.painter()
        .with_clip_rect(at.intersect(ui.clip_rect()))
        .text(
            at.right_center() - vec2(2.0, 0.0),
            Align2::RIGHT_CENTER,
            t.format.label(),
            egui::TextStyle::Small.resolve(ui.style()),
            theme::colors().text_dim,
        );
}

pub(super) fn track_color_menu(ui: &mut egui::Ui, current: Option<&str>) -> Option<String> {
    let mut picked = None;
    if ui
        .add(egui::Button::selectable(current.is_none(), "Default Color"))
        .clicked()
    {
        picked = Some(String::new());
    }
    for (name, [r, g, b]) in ops::track_colors() {
        let title = theme::color_title(name);
        let clicked = ui
            .horizontal(|ui| {
                let (swatch, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                let color = egui::Color32::from_rgb(*r, *g, *b);
                ui.painter().rect_filled(swatch, 2.0, color);
                ui.add(egui::Button::selectable(current == Some(*name), title))
                    .clicked()
            })
            .inner;
        if clicked {
            picked = Some(name.to_string());
        }
    }
    picked
}

fn track_title(t: &Track) -> String {
    t.name.clone().unwrap_or_else(|| match t.kind {
        TrackKind::Video => format!("Video {}", t.number()),
        TrackKind::Audio => format!("Audio {}", t.number()),
    })
}

fn every_track(p: &Project, kind: Option<TrackKind>, field: &str, on: bool, label: &str) -> Value {
    let commands: Vec<Value> = (p.tracks.iter())
        .filter(|x| kind.is_none_or(|k| x.kind == k))
        .map(|x| {
            let mut params = json!({ "track": x.id });
            params[field] = json!(on);
            json!({ "method": "track.set", "params": params })
        })
        .collect();
    json!({ "commands": commands, "label": label })
}

fn kind_title(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Video => "All Video Tracks",
        TrackKind::Audio => "All Audio Tracks",
    }
}

fn header_button(ui: &mut egui::Ui, at: Rect, icon: &str, name: &str, lit: bool) -> egui::Response {
    let r = ui.put(
        at,
        egui::Button::selectable(lit, RichText::new(icon).size(13.0)),
    );
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, lit, name));
    r
}

fn colored_header_button(
    ui: &mut egui::Ui,
    at: Rect,
    icon: &str,
    name: &str,
    (lit, red): (bool, bool),
) -> egui::Response {
    if !red {
        return header_button(ui, at, icon, name, lit);
    }
    let text = RichText::new(icon).size(13.0).color(theme::colors().error);
    let r = ui.put(at, egui::Button::selectable(lit, text));
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, lit, name));
    r
}

fn held_header_button(ui: &mut egui::Ui, at: Rect, icon: &str, name: &str, lit: bool) {
    let text = RichText::new(icon).size(13.0).color(theme::AUTOMATION);
    let mut held = ui.new_child(egui::UiBuilder::new().max_rect(at).disabled());
    let r = held.put(at, egui::Button::selectable(lit, text));
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, false, lit, name));
}

fn marker_field() -> f32 {
    let n = ops::MARKER_COLORS.len() as f32;
    n * SWATCH + (n - 1.0) * SWATCH_GAP
}

fn marker_colors(ui: &mut egui::Ui, color: &mut String) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = SWATCH_GAP;
        for name in ops::MARKER_COLORS {
            if color_button(ui, name, color == name).clicked() {
                *color = name.to_string();
            }
        }
    });
}

fn color_button(ui: &mut egui::Ui, name: &str, on: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::Vec2::splat(SWATCH), Sense::click());
    let title = theme::color_title(name);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &title));
    let c = theme::colors();
    let painter = ui.painter();
    painter.rect_filled(rect, egui::CornerRadius::same(3), paint::marker_color(name));
    let ring = if on {
        Some(egui::Stroke::new(2.0, c.text))
    } else if r.hovered() {
        Some(egui::Stroke::new(1.0, c.text_dim))
    } else {
        None
    };
    if let Some(ring) = ring {
        painter.rect_stroke(
            rect.expand(RING),
            egui::CornerRadius::same(5),
            ring,
            egui::StrokeKind::Inside,
        );
    }
    r.on_hover_text(title)
}

fn options_path() -> std::path::PathBuf {
    crate::paths::config_dir().join("timeline.json")
}

impl Options {
    fn shown_flags(&self) -> u16 {
        (ops::MARKER_COLORS.iter().enumerate())
            .filter(|(_, c)| !self.hidden_flags.iter().any(|h| h == *c))
            .fold(0, |shown, (i, _)| shown | 1 << i)
    }

    pub fn load() -> Self {
        std::fs::read_to_string(options_path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub(super) fn save(&self) {
        if let Some(dir) = options_path().parent()
            && std::fs::create_dir_all(dir).is_ok()
        {
            let _ = vidcut_core::temp::write(&options_path(), json!(self).to_string().as_bytes());
        }
    }
}

impl Workspace {
    pub(crate) fn fast_nudge(&self) -> i64 {
        i64::from(self.snap.fast_nudge_frames.max(1))
    }

    fn snapping(&self) -> bool {
        self.timeline.options.snapping != self.timeline.snap_flipped
    }

    fn blade_snap(&self) -> Option<i64> {
        self.snapping().then_some(self.snap.timeline.position)
    }

    pub(crate) fn linked_selection(&self) -> bool {
        self.timeline.options.linked_selection || self.effects_page.page == Page::Cut
    }

    fn paired_rows(&self) -> bool {
        self.linked_selection() && self.effects_page.page != Page::Edit
    }

    fn volume_shown(&self) -> bool {
        self.effects_page.page != Page::Cut
    }

    fn fades_shown(&self) -> bool {
        matches!(self.effects_page.page, Page::Audio | Page::Edit)
    }

    fn layers_shown(&self) -> bool {
        self.timeline.options.layers && matches!(self.effects_page.page, Page::Audio | Page::Edit)
    }

    pub(crate) fn layering(&self) -> bool {
        let page = matches!(self.effects_page.page, Page::Audio | Page::Edit);
        page && (self.timeline.options.layered || self.timeline.options.layers)
    }

    fn look(&self) -> Look {
        let o = &self.timeline.options;
        Look {
            names: o.names,
            durations: o.durations,
            status: o.status,
            clip_view: o.clip_view,
            waveforms: o.waveforms,
            wave: self.wave_look(),
            below: self.effects_page.page == Page::Edit,
            target: false,
            fades: self.fades_shown(),
            lanes: self.effects_page.page == Page::Audio,
            layers: self.layers_shown(),
            volume: self.volume_shown(),
            elastic: self.effects_page.page == Page::Audio,
            flags: match self.effects_page.page {
                Page::Edit => o.shown_flags(),
                _ => 0,
            },
        }
    }

    fn audio_trim(&self, p: &Project) -> Vec<String> {
        if !self.timeline.options.trim_to_audio {
            return Vec::new();
        }
        match self.timeline.drag.as_ref().map(|d| &d.drag.gesture) {
            Some(Gesture::Trim { clip, .. }) => vec![clip.clone()],
            Some(Gesture::Slip { clips } | Gesture::Edits { clips, .. }) => clips.clone(),
            Some(Gesture::Roll { outgoing, .. }) => {
                let incoming = p.find_clip(outgoing).and_then(|(ti, ci)| {
                    let t = &p.tracks[ti];
                    let end = t.clips[ci].end();
                    t.clips.iter().find(|c| c.start == end)
                });
                std::iter::once(outgoing.clone())
                    .chain(incoming.map(|c| c.id.clone()))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    fn is_target(&self, track: &str) -> bool {
        self.target.as_deref() == Some(track) || (self.target.is_none() && track == MAIN)
    }

    pub(crate) fn shown_project(&mut self) -> Option<Arc<Project>> {
        let p = self.project_shared()?;
        if let Some(s) = &self.timeline.sent_trim {
            if p.rev < s.until && s.since.elapsed() < std::time::Duration::from_secs(1) {
                return Some(s.project.clone());
            }
            self.timeline.sent_trim = None;
        }
        Some(p)
    }

    pub(crate) fn trim_sent(&mut self, trimmed: Project) {
        self.trim_sent_shared(Arc::new(trimmed));
    }

    fn trim_sent_shared(&mut self, project: Arc<Project>) {
        let rev = self.project().map_or(0, |p| p.rev);
        let until = match &self.timeline.sent_trim {
            Some(s) if rev < s.until => s.until + 1,
            _ => rev + 1,
        };
        self.timeline.sent_trim = Some(SentTrim {
            until,
            project,
            since: std::time::Instant::now(),
        });
    }

    fn one_timeline(&self) -> bool {
        matches!(self.effects_page.page, Page::Audio | Page::Edit)
    }

    fn edit_tool(&self) -> Option<EditTool> {
        (self.effects_page.page == Page::Edit).then_some(self.timeline.tool)
    }

    pub(crate) fn trim_ripple(&self) -> edits::Ripple {
        match self.edit_tool() {
            None => edits::Ripple::Setting,
            Some(EditTool::Trim) => edits::Ripple::Across,
            Some(_) => edits::Ripple::Off,
        }
    }

    fn tool_hit(&self, rows: &Rows, pos: Pos2, what: Hit) -> Hit {
        let upper_half = || {
            rows.at(pos.y)
                .is_some_and(|r| pos.y < r.rect.rect.center().y)
        };
        match (self.edit_tool(), what) {
            (Some(EditTool::Blade), Hit::Edge(id, _) | Hit::Slip(id)) => Hit::Clip(id),
            (Some(EditTool::Trim), Hit::Clip(id)) if upper_half() => Hit::Slip(id),
            (_, what) => what,
        }
    }

    fn tool_count(&self) -> usize {
        match self.edit_tool() {
            Some(_) => 6,
            None => 6,
        }
    }

    pub(crate) fn timeline_least(&mut self, spacing: &egui::style::Spacing) -> Option<f32> {
        let p = self.shown_project()?;
        let one = self.one_timeline();
        let tray = self.tray_height(spacing);
        let bar = if p.compound_path.is_empty() {
            0.0
        } else {
            PATH_BAR + 2.0
        };
        Some(tracks_least(&p, one) + bar + if tray > 0.0 { tray + TRAY_GAP } else { 0.0 })
    }

    pub(crate) fn timeline_wanted(&mut self) -> Option<f32> {
        let p = self.shown_project()?;
        let upper = upper_height(&p, self.one_timeline());
        let edit_rows = self.effects_page.page == Page::Edit;
        let rows: f32 = p
            .tracks
            .iter()
            .map(|t| match t.kind {
                _ if edit_rows => self.row_height(t),
                TrackKind::Audio => LOWER_ROWS[2],
                _ if t.id == MAIN => LOWER_ROWS[0],
                _ => LOWER_ROWS[1],
            })
            .sum::<f32>()
            + self.subtitle_row().unwrap_or(0.0) * p.subtitles.len() as f32;
        let bar = if p.compound_path.is_empty() {
            0.0
        } else {
            PATH_BAR + 2.0
        };
        Some(upper + LOWER_RULER + 2.0 + rows + NEW_TRACK_STRIP + bar)
    }

    pub(crate) fn timeline_panel(&mut self, ui: &mut egui::Ui) {
        let Some(p) = self.shown_project() else {
            return;
        };
        self.take_edit_only(ui);
        self.history_update(ui.ctx());
        if self.timeline.elastic_view.is_some() && self.elastic_clip(&p).is_none() {
            self.timeline.elastic_view = None;
        }
        self.clear_timing_dialog(ui.ctx());
        self.timeline_toolbar(ui, &p);
        let full = ui.available_rect_before_wrap();
        if self.stacked_active() {
            self.stacked_timeline_body(ui, &p, full);
        } else {
            self.sync_stacked(&p);
            self.timeline_pane_body(ui, &p, full);
        }
        self.marker_window(ui.ctx());
        self.subclip_windows_tick(ui.ctx());
        self.compound_window_tick(ui.ctx());
        self.multicam_window_tick(ui.ctx());
        self.smart_switch_window_tick(ui.ctx());
        self.compound_tc_window_tick(ui.ctx());
        self.duration_window(ui.ctx());
        self.delete_track_window(ui.ctx());
        self.clear_automation_window(ui.ctx());
        self.fade_window(ui.ctx());
        self.speed_window(ui.ctx());
        self.section_list(ui);
        self.section_window(ui.ctx());
        self.silence_window(ui.ctx());
        self.normalize_window(ui.ctx());
        self.bus_format_window(ui.ctx());
        self.batch_fades_window(ui.ctx());
        self.compressor_window(ui.ctx());
        self.noise_window(ui.ctx());
        self.reverb_window(ui.ctx());
        self.plugin_window(ui.ctx());
        self.boring_window(ui.ctx());
        self.subtitle_windows(ui.ctx());
        self.title_tick();
        self.dynamic_tick(ui.ctx());
    }

    pub(super) fn timeline_pane_body(&mut self, ui: &mut egui::Ui, p: &Arc<Project>, full: Rect) {
        let p = p.clone();
        let trimmed = self.trim_drawn(&p);
        let before = match trimmed {
            None => self.history_shown(),
            Some(_) => None,
        };
        let shape: &Project = before.as_deref().unwrap_or(&p);
        let path_bar = (!p.compound_path.is_empty())
            .then(|| Rect::from_min_max(pos2(full.left(), full.bottom() - PATH_BAR), full.max));
        let full = match path_bar {
            Some(b) => Rect::from_min_max(full.min, pos2(full.right(), b.top() - 2.0)),
            None => full,
        };
        let one = self.one_timeline();
        let room = full.height() - tracks_least(shape, one) - TRAY_GAP;
        let tray_h = self.tray_height(ui.spacing()).min(room);
        let tray = (tray_h > 0.0)
            .then(|| Rect::from_min_max(pos2(full.left(), full.bottom() - tray_h), full.max));
        let full = match tray {
            Some(t) => Rect::from_min_max(full.min, pos2(full.right(), t.top() - TRAY_GAP)),
            None => full,
        };
        let audio_page = self.effects_page.page == Page::Audio;
        let (upper_h, gap) = match one {
            true => (0.0, 0.0),
            false => (upper_height(shape, false) - 6.0, 6.0),
        };
        let upper_rect = Rect::from_min_size(
            pos2(full.left() + HEADER, full.top()),
            vec2(full.width() - HEADER, upper_h),
        );
        let lower_rect = Rect::from_min_max(pos2(full.left(), upper_rect.bottom() + gap), full.max);
        ui.painter().rect_filled(
            Rect::from_min_max(full.min, pos2(upper_rect.left() - 1.0, upper_rect.bottom())),
            0.0,
            theme::colors().panel_dark,
        );
        let upper_resp = ui.allocate_rect(upper_rect, Sense::click_and_drag());
        upper_resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Unknown, true, "Timeline overview")
        });
        let lower_resp = ui.allocate_rect(lower_rect, Sense::click_and_drag());

        let fps = p.fps().as_f64();
        let end = shape.end();
        let span = ((end as f64 * 1.01).max(fps * 10.0)).ceil() as i64;
        let upper_scale = Scale::fit(upper_rect.left(), upper_rect.width(), span);
        let content = Rect::from_min_max(
            pos2(lower_rect.left() + HEADER, lower_rect.top()),
            lower_rect.max,
        );
        let swallowed = self.history_swallows(ui, upper_rect.union(lower_rect), before.is_some());
        let marks = self.history_marks(ui.ctx());
        let playhead = match &trimmed {
            Some((_, at)) => *at,
            None => self.landed_playhead(),
        };
        let glided = match &trimmed {
            Some(_) => playhead as f64,
            None => self.glided_playhead(playhead),
        };
        let lower_scale = self.lower_scale(content, glided);
        if trimmed.is_none() {
            self.glide_repaint(ui.ctx(), upper_scale.ppf.max(lower_scale.ppf));
        }
        let lower_scale = match marks.as_ref().filter(|m| m.focus).and_then(focus) {
            Some((from, to))
                if lower_scale.xf(to) < content.left()
                    || lower_scale.xf(from) > content.right() =>
            {
                Scale::anchored(
                    content.center().x,
                    (from + to) as f64 / 2.0,
                    self.timeline.options.ppf,
                )
            }
            _ => lower_scale,
        };
        let upper_ruler =
            Rect::from_min_size(upper_rect.min, vec2(upper_rect.width(), UPPER_RULER));
        let upper = match one {
            true => Rows::none(upper_rect),
            false => Rows::layout(
                shape,
                Rect::from_min_max(
                    pos2(upper_rect.left(), upper_ruler.bottom() + 1.0),
                    upper_rect.max,
                ),
                Heights {
                    of: &|t| match t.id == MAIN {
                        true => UPPER_TRACK,
                        false => UPPER_OTHER,
                    },
                    subtitle: Some(UPPER_OTHER),
                    fit: true,
                },
                4.0,
                0.0,
                None,
                0.0,
                self.paired_rows(),
            ),
        };
        let lower_ruler = Rect::from_min_size(content.min, vec2(content.width(), LOWER_RULER));
        let edit_rows = self.effects_page.page == Page::Edit;
        let cut_rows = |t: &Track| match t.kind {
            TrackKind::Audio => LOWER_ROWS[2],
            _ if t.id == MAIN => LOWER_ROWS[0],
            _ => LOWER_ROWS[1],
        };
        let edit_height = |t: &Track| self.row_height(t);
        let rows_area = Rect::from_min_max(
            pos2(content.left(), lower_ruler.bottom() + 2.0),
            content.max,
        );
        let mut lower = match audio_page {
            true => Rows::audio_page(
                shape,
                rows_area,
                AUDIO_PAGE_ROW,
                NEW_TRACK_STRIP,
                self.timeline.rows_lift,
            ),
            false => Rows::layout(
                shape,
                rows_area,
                Heights {
                    of: if edit_rows { &edit_height } else { &cut_rows },
                    subtitle: self.subtitle_row(),
                    fit: !edit_rows,
                },
                LEAST_ROW,
                NEW_TRACK_STRIP,
                (self.timeline.enlarged.as_deref())
                    .filter(|_| self.effects_page.page != Page::Edit),
                self.timeline.rows_lift,
                self.paired_rows(),
            ),
        };
        lower.layers = self.layers_shown();
        lower.layered = self.layering();
        self.timeline.rows_lift = self.timeline.rows_lift.min(lower.overflow(NEW_TRACK_STRIP));
        let rows_clip =
            Rect::from_min_max(pos2(lower_rect.left(), lower.area.top()), lower_rect.max);
        let layout = Layout {
            upper_ruler,
            upper,
            upper_scale,
            lower_ruler,
            lower,
            lower_scale,
        };
        self.timeline.layout = Some(layout.clone());

        let dragged = match (&trimmed, &before) {
            (None, None) => self.timeline.drag_moved(&p),
            _ => None,
        };
        let drawn_arc: Arc<Project> = match (trimmed, &before, dragged) {
            (Some((q, _)), _, _) => Arc::new(q),
            (None, Some(q), _) => q.clone(),
            (None, None, Some(q)) => q,
            (None, None, None) => p.clone(),
        };
        let drawn: &Project = &drawn_arc;
        let edits_on: &Project = before.as_deref().unwrap_or(&p);
        let cached = self.snap.render_cache.clone();
        let cache_line: &[Part] = if Arc::ptr_eq(&drawn_arc, &p) {
            &cached
        } else {
            &[]
        };
        let placed = self.timeline.placed_for(&drawn_arc);
        let none = Vec::new();
        let placed_on = |t: &Track| placed.get(&t.id).unwrap_or(&none);
        let pool_index = self.timeline.pool_for(&drawn_arc);
        let pool = paint::Pool::new(drawn, &pool_index);
        let tiles = self.tiles.take();
        let (waveforms, missing) = (self.snap.waveforms.clone(), self.snap.missing.clone());
        let transcribed = self.snap.transcribed.clone();
        let title_thumbs = self.title_thumbs.prepare(ui.ctx(), &drawn_arc);
        let chosen_keys = self.timeline.keys.clone();
        let audio_trim = self.audio_trim(drawn);
        let empty_sync = HashMap::new();
        let sync_arc = match self.effects_page.page {
            Page::Cut => None,
            _ => Some(self.timeline.sync_for(&drawn_arc)),
        };
        let sync: &HashMap<String, i64> = sync_arc.as_deref().unwrap_or(&empty_sync);
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let fading = match self.timeline.drag.as_ref().map(|d| &d.drag.gesture) {
            Some(Gesture::FadeLength { clip, .. } | Gesture::FadeCurve { clip, .. }) => {
                Some(clip.clone())
            }
            _ => None,
        };
        let elastic_view = self.elastic_clip(drawn).map(str::to_string);
        let assets = Assets {
            waveforms: &waveforms,
            tiles: tiles.as_ref(),
            missing: &missing,
            transcribed: &transcribed,
            pool,
            titles: &title_thumbs,
            keys: &chosen_keys,
            audio_trim: &audio_trim,
            sync,
            pointer,
            fading: fading.as_deref(),
            elastic_view: elastic_view.as_deref(),
        };
        let overview = Assets {
            audio_trim: &[],
            pointer: None,
            fading: None,
            ..assets
        };
        let look = self.look();
        let preview_mark = (self.preview_mark(drawn))
            .map(|(_, i)| i)
            .filter(|i| i.on_timeline())
            .map(|i| i.frame());
        let smart = (end > 0).then(|| {
            let at = ops::nearest_edit(drawn, playhead);
            self.timeline.smart.smart(ui.ctx(), drawn, at, playhead)
        });
        let chosen = match self.linked_selection() {
            true => ops::linked::with_ties(drawn, &self.snap.selection.clips),
            false => self.snap.selection.clips.clone(),
        };
        let selected: HashSet<&str> = chosen.iter().map(String::as_str).collect();
        let picked_cues: HashSet<&str> = self
            .snap
            .selection
            .cues
            .iter()
            .map(String::as_str)
            .collect();
        let typing: Vec<(&str, &str)> = self
            .timeline
            .cue_landings
            .iter()
            .map(crate::gui::subtitles::Landing::cue_text)
            .chain(
                self.timeline
                    .cue_dialog
                    .as_ref()
                    .map(|d| (d.cue.as_str(), d.text.as_str())),
            )
            .collect();
        if !one {
            let painter = ui.painter_at(upper_rect);
            paint::ruler(
                &painter,
                upper_ruler,
                &upper_scale,
                drawn,
                smart.as_ref(),
                preview_mark,
                true,
            );
            paint::cache_line(&painter, upper_ruler, &upper_scale, cache_line);
            for row in &layout.upper.rows {
                if let Some(s) = drawn.subtitle_track(&row.track) {
                    cues::paint_track(
                        &painter,
                        &row.rect,
                        &upper_scale,
                        s,
                        &drawn.speakers,
                        &picked_cues,
                        true,
                        &typing,
                    );
                    continue;
                }
                let Some(t) = drawn.track(&row.track) else {
                    continue;
                };
                let compact = Look {
                    clip_view: ClipView::None,
                    waveforms: false,
                    durations: false,
                    fades: false,
                    lanes: false,
                    names: look.names && row.track == MAIN,
                    target: self.is_target(&row.track),
                    ..look
                };
                paint::track(
                    &painter,
                    &row.rect,
                    &upper_scale,
                    drawn,
                    t,
                    &selected,
                    &overview,
                    compact,
                    placed_on(t),
                    &layout.upper.bands,
                );
            }
            self.paint_boring(&painter, &layout.upper, &upper_scale, drawn);
            self.paint_silence(&painter, &layout.upper, &upper_scale, drawn);
            if let Some(m) = &marks {
                paint::marks(&painter, &layout.upper, &upper_scale, drawn, m);
            }
            if let Some(s) = &smart {
                smart::flash(&painter, &layout.upper, &upper_scale, s);
            }
            self.paint_edit_selection(
                ui.ctx(),
                &painter,
                &layout.upper,
                &upper_scale,
                (edits_on, drawn),
                6.0,
            );
            paint::playhead(
                &painter,
                upper_scale.x(glided),
                upper_ruler,
                layout.upper.span().1,
                self.playhead_color(),
            );
        }
        {
            let painter = ui.painter_at(lower_rect);
            painter.rect_filled(
                Rect::from_min_max(
                    lower_rect.min,
                    pos2(content.left() - 1.0, lower_rect.bottom()),
                ),
                0.0,
                theme::colors().panel_dark,
            );
            let ruler_painter = painter;
            let painter =
                ruler_painter.with_clip_rect(rows_clip.intersect(ruler_painter.clip_rect()));
            for row in &layout.lower.rows {
                let band = Rect::from_min_max(
                    pos2(lower_rect.left() + 1.0, row.rect.rect.top()),
                    pos2(content.left() - 2.0, row.rect.rect.bottom()),
                );
                if self.is_target(&row.track) {
                    painter.rect_filled(band, 2.0, theme::colors().panel_target);
                    painter.rect_filled(
                        Rect::from_min_size(band.min, vec2(3.0, band.height())),
                        2.0,
                        theme::colors().accent,
                    );
                } else {
                    painter.rect_filled(band, 2.0, theme::colors().panel);
                }
            }
            paint::ruler(
                &ruler_painter,
                lower_ruler,
                &lower_scale,
                drawn,
                smart.as_ref(),
                preview_mark,
                false,
            );
            paint::cache_line(&ruler_painter, lower_ruler, &lower_scale, cache_line);
            for row in &layout.lower.rows {
                if let Some(s) = drawn.subtitle_track(&row.track) {
                    cues::paint_track(
                        &painter,
                        &row.rect,
                        &lower_scale,
                        s,
                        &drawn.speakers,
                        &picked_cues,
                        false,
                        &typing,
                    );
                    continue;
                }
                let Some(t) = drawn.track(&row.track) else {
                    continue;
                };
                let look = Look {
                    clip_view: match row.rect.rect.height() >= PICTURES_LEAST {
                        true => look.clip_view,
                        false => ClipView::None,
                    },
                    durations: look.durations && row.rect.rect.height() >= 40.0,
                    target: self.is_target(&row.track),
                    ..look
                };
                paint::track(
                    &painter,
                    &row.rect,
                    &lower_scale,
                    drawn,
                    t,
                    &selected,
                    &assets,
                    look,
                    placed_on(t),
                    &layout.lower.bands,
                );
            }
            if audio_page {
                self.paint_automation(&painter, &layout.lower, &lower_scale, drawn);
            }
            if let Some(s) = &smart {
                smart::flash(&painter, &layout.lower, &lower_scale, s);
            }
            self.paint_gap(&painter, &layout.lower, &lower_scale, drawn);
            self.paint_edit_selection(
                ui.ctx(),
                &painter,
                &layout.lower,
                &lower_scale,
                (edits_on, drawn),
                12.0,
            );
            if let Some(e) = self.timeline.edit
                && self.timeline.transition == Some((e.track, e.at))
                && let Some(row) = layout.lower.get(&e.track.id())
                && let Some(x) = self.trim_transition(&p, e)
            {
                let r = Rect::from_x_y_ranges(
                    lower_scale.xf(e.at - x.before)..=lower_scale.xf(e.at + x.after),
                    row.rect.rect.top()..=row.rect.audio_top.max(row.rect.rect.top() + 4.0),
                );
                painter.rect_stroke(
                    r,
                    2.0,
                    egui::Stroke::new(2.0, theme::colors().error),
                    egui::StrokeKind::Inside,
                );
            }
            self.paint_silence(&painter, &layout.lower, &lower_scale, drawn);
            if let Some(m) = &marks {
                paint::marks(&painter, &layout.lower, &lower_scale, drawn, m);
            }
            let bottom = layout.lower.span().1.min(layout.lower.area.bottom());
            if self.snap.show_playhead_shadow
                && let Some((a, b)) = paint::playhead_shadow_span(
                    glided,
                    self.snap.pre_playhead_shadow_frames,
                    self.snap.post_playhead_shadow_frames,
                )
            {
                paint::playhead_shadow(
                    &ruler_painter,
                    lower_scale.x(a),
                    lower_scale.x(b),
                    lower_ruler,
                    bottom,
                );
            }
            paint::playhead(
                &ruler_painter,
                lower_scale.x(glided),
                lower_ruler,
                bottom,
                self.playhead_color(),
            );
        }
        self.tiles = tiles;
        let mut headers = ui.new_child(egui::UiBuilder::new().max_rect(lower_rect));
        headers.set_clip_rect(rows_clip.intersect(ui.clip_rect()));
        match audio_page {
            true => self.audio_headers(&mut headers, lower_rect, &layout.lower, &p),
            false => {
                self.track_headers(&mut headers, lower_rect, &layout.lower, &p);
                let header = Rect::from_min_max(
                    lower_rect.min,
                    pos2(content.left() - 1.0, lower_rect.bottom()),
                );
                self.track_dividers(&headers, header, &layout.lower, &p);
            }
        }
        self.row_scrollbar(ui, &layout.lower);
        let upper_box =
            Rect::from_min_max(full.min, pos2(upper_rect.left() - 1.0, upper_rect.bottom()));
        let lower_box = Rect::from_min_max(
            lower_rect.min,
            pos2(content.left() - 1.0, layout.lower_ruler.bottom()),
        );
        self.timeline_boxes(ui, upper_box, lower_box, &layout.upper, &p);

        if let Some(d) = &self.timeline.drag
            && let Some(pos) = ui.input(|i| i.pointer.latest_pos())
        {
            let pointer = match &d.drag.gesture {
                Gesture::Trim {
                    edge: Edge::Head, ..
                }
                | Gesture::CueTrim {
                    edge: Edge::Head, ..
                } => Some(paint::TrimPointer::Start),
                Gesture::Trim {
                    edge: Edge::Tail, ..
                }
                | Gesture::CueTrim {
                    edge: Edge::Tail, ..
                } => Some(paint::TrimPointer::End),
                Gesture::Roll { .. } | Gesture::AudioRoll { .. } | Gesture::Fade { .. } => {
                    Some(paint::TrimPointer::Roll)
                }
                Gesture::GapTrim { edge, .. } => Some(match edge {
                    Edge::Head => paint::TrimPointer::Start,
                    Edge::Tail => paint::TrimPointer::End,
                }),
                Gesture::Edits { lead, .. } => Some(match lead.side {
                    Side::In => paint::TrimPointer::Start,
                    Side::Out => paint::TrimPointer::End,
                    Side::Both | Side::Audio => paint::TrimPointer::Roll,
                }),
                Gesture::Slip { .. } => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    None
                }
                Gesture::Slide { .. } => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
                    None
                }
                Gesture::Mark { .. } | Gesture::Marker { .. } | Gesture::PreviewMark { .. } => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    None
                }
                Gesture::Volume { .. } => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    None
                }
                Gesture::Key { .. }
                | Gesture::NewKey { .. }
                | Gesture::KeyHandle { .. }
                | Gesture::FadeCurve { .. } => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    None
                }
                Gesture::FadeLength { .. } | Gesture::Elastic { .. } => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    None
                }
                _ => None,
            };
            if let Some(kind) = pointer {
                ui.ctx().set_cursor_icon(egui::CursorIcon::None);
                let painter = ui.ctx().layer_painter(egui::LayerId::new(
                    egui::Order::Tooltip,
                    egui::Id::unique("timeline-pointer"),
                ));
                paint::trim_pointer(&painter, pos, kind);
            }
        }

        let on_stripe = self.timeline.drag.is_none()
            && self.stripe_hover(ui, &p, &layout.lower, &layout.lower_scale);
        if self.timeline.drag.is_none()
            && before.is_none()
            && !on_stripe
            && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
        {
            let preview = self.preview_mark(&p);
            for (rows, scale, area, ruler) in [
                (&layout.upper, &upper_scale, upper_rect, upper_ruler),
                (&layout.lower, &lower_scale, content, lower_ruler),
            ] {
                if !area.contains(pos) {
                    continue;
                }
                if mark_grab(&p, ruler, scale, pos, preview.as_ref()).is_some() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    continue;
                }
                if let Some(why) = paint::cache_reasons(ruler, scale, cache_line, pos) {
                    egui::Tooltip::always_open(
                        ui.ctx().clone(),
                        ui.layer_id(),
                        egui::Id::unique("render-cache-line"),
                        egui::PopupAnchor::Pointer,
                    )
                    .gap(12.0)
                    .show(|ui| ui.add(egui::Label::new(why).extend()));
                    continue;
                }
                if let Some(row) = rows.at(pos.y).filter(|r| geometry::is_subtitle(&r.track)) {
                    self.cue_hover(ui, &p, row, scale, pos);
                    continue;
                }
                if self.automation_hover(ui, &p, rows, scale, pos) {
                    continue;
                }
                match self.elastic_on(&p, rows, scale, pos, false) {
                    Some((_, geometry::OnElastic::Key(_) | geometry::OnElastic::Edge(_))) => {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                        continue;
                    }
                    Some((_, geometry::OnElastic::Close)) => {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        continue;
                    }
                    _ => {}
                }
                if let Some((_, on)) = self.fade_on(&p, rows, scale, pos, false) {
                    ui.ctx().set_cursor_icon(match on {
                        geometry::OnFade::Length(_) => egui::CursorIcon::ResizeHorizontal,
                        geometry::OnFade::Curve(_) => egui::CursorIcon::Grab,
                    });
                    continue;
                }
                let (track, what) = hit_rows(&p, rows, scale, pos);
                let what = self.tool_hit(rows, pos, what);
                let tool = self.edit_tool();
                let on_volume = rows
                    .at(pos.y)
                    .filter(|_| self.volume_shown())
                    .and_then(|r| {
                        let t = p.track(&r.track)?;
                        geometry::volume_target(t, scale, &r.rect, pos, &self.timeline.keys)
                    });
                let on_key = on_volume
                    .as_ref()
                    .is_some_and(|(_, _, on)| *on != geometry::OnVolume::Line);
                let on_volume = on_volume.is_some();
                let on_label = geometry::speed_label_at(&p, rows, scale, pos)
                    .is_some_and(|(_, l)| l.speed > 0.0);
                if let Hit::AudioEdit { clip, edge } = &what
                    && let Some(row) = track.as_deref().and_then(|t| rows.get(t))
                    && let Some(at) = audio_edge(&p, clip, *edge)
                {
                    let x = scale.xf(at);
                    let band = egui::Rangef::new(row.rect.audio_top, row.rect.rect.bottom());
                    ui.painter().rect_filled(
                        Rect::from_x_y_ranges(x - 3.0..=x + 3.0, band),
                        1.0,
                        Color32::from_rgb(255, 210, 60),
                    );
                }
                if tool == Some(EditTool::Blade)
                    && let Hit::Clip(id) = &what
                    && let Some(row) = track.as_deref().and_then(|t| rows.get(t))
                {
                    let Some(at) = blade_at(&p, id, scale, pos.x, self.blade_snap()) else {
                        continue;
                    };
                    let x = scale.xf(at);
                    let red = Color32::from_rgb(235, 70, 70);
                    let painter = ui.painter();
                    painter.vline(x, row.rect.rect.y_range(), egui::Stroke::new(1.5, red));
                    let galley = painter.layout_no_wrap(
                        p.timecode(at),
                        FontId::monospace(11.0),
                        Color32::WHITE,
                    );
                    let tip = pos2(x + 6.0, row.rect.rect.top() + 2.0);
                    painter.rect_filled(
                        Rect::from_min_size(tip - vec2(3.0, 1.0), galley.size() + vec2(6.0, 2.0)),
                        3.0,
                        Color32::from_black_alpha(200),
                    );
                    painter.galley(tip, galley, Color32::WHITE);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                    continue;
                }
                if let Hit::Clip(id) | Hit::Slip(id) = &what
                    && let Some(row) = track.as_deref().and_then(|t| rows.get(t))
                    && let Some(c) = p.clip(id)
                    && let Some(handle) = geometry::slip_handle(&row.rect, scale, c)
                {
                    let grabbed = matches!(what, Hit::Slip(_)) && !on_volume;
                    let (fill, ink) = if grabbed {
                        (Color32::from_rgb(255, 210, 60), Color32::BLACK)
                    } else {
                        (Color32::from_black_alpha(150), Color32::WHITE)
                    };
                    let handle = handle.shrink2(vec2(1.0, 2.0));
                    ui.painter().rect_filled(handle, 3.0, fill);
                    ui.painter().text(
                        handle.center(),
                        egui::Align2::CENTER_CENTER,
                        "↔",
                        egui::FontId::proportional(11.0),
                        ink,
                    );
                }
                let green = Color32::from_rgb(90, 220, 120);
                let ends: Vec<(f32, f32)> = match &what {
                    Hit::Edge(id, edge) => p
                        .clip(id)
                        .map(|c| match edge {
                            Edge::Head => (scale.xf(c.start), 1.0),
                            Edge::Tail => (scale.xf(c.end()), -1.0),
                        })
                        .into_iter()
                        .collect(),
                    Hit::Roll { outgoing, .. } => p
                        .clip(outgoing)
                        .map(|c| vec![(scale.xf(c.end()), -1.0), (scale.xf(c.end()), 1.0)])
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                if let Some(row) = track.as_deref().and_then(|t| rows.get(t)) {
                    let ys = row.rect.rect.y_range();
                    for (x, side) in &ends {
                        let span = |w: f32| {
                            let far = x + side * w;
                            Rect::from_x_y_ranges(x.min(far)..=x.max(far), ys)
                        };
                        ui.painter()
                            .rect_filled(span(18.0), 0.0, green.gamma_multiply(0.25));
                        ui.painter().rect_filled(span(4.0), 0.0, green);
                    }
                }
                let on_fade = rows
                    .at(pos.y)
                    .and_then(|r| {
                        geometry::fade_edge_at(&p, p.track(&r.track)?, scale, &r.rect, pos)
                    })
                    .is_some();
                let pointer = match &what {
                    _ if on_fade => Some(paint::TrimPointer::Roll),
                    Hit::Edge(_, Edge::Head) => Some(paint::TrimPointer::Start),
                    Hit::Edge(_, Edge::Tail) => Some(paint::TrimPointer::End),
                    Hit::Roll { .. } | Hit::AudioEdit { .. } => Some(paint::TrimPointer::Roll),
                    _ => None,
                };
                if on_label {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                } else if on_key {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                } else if on_volume {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                } else if let Some(kind) = pointer {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::None);
                    let painter = ui.ctx().layer_painter(egui::LayerId::new(
                        egui::Order::Tooltip,
                        egui::Id::unique("timeline-pointer"),
                    ));
                    paint::trim_pointer(&painter, pos, kind);
                } else if let Hit::Slip(_) = what {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                } else if let (Some(EditTool::Trim), Hit::Clip(_)) = (tool, &what) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
                }
            }
        }

        let now =
            self.timeline.epoch + std::time::Duration::from_secs_f64(ui.input(|i| i.time).max(0.0));
        self.take_panel(ui, &p, &layout);
        let swallowed = swallowed || self.timeline.takes.is_some();
        for (resp, is_upper) in [(&upper_resp, true), (&lower_resp, false)] {
            if swallowed {
                continue;
            }
            let striped =
                !is_upper && self.stripe_press(ui, resp, &p, &layout.lower, &layout.lower_scale);
            let automated =
                !is_upper && audio_page && self.automation_pointer(ui, resp, &p, &layout);
            let viewed = !is_upper && self.view_drag(ui, resp, &p, &layout, now);
            if resp.drag_started() && !striped && !automated && !viewed {
                self.start_drag(ui, &p, is_upper, &layout);
            }
            self.wheel(ui, resp, &p, is_upper, &layout, now);
            if !striped && !automated && !viewed {
                self.clicks(ui, resp, &p, is_upper, &layout);
            }
        }
        self.pointer_playhead(ui, &p, &layout);
        self.scroll_rows(ui, rows_clip, &layout.lower);
        self.end_swipe(ui.ctx(), now);
        self.run_drag(ui, &p, &layout, now);
        self.stripe_drag(ui, &p, &layout.lower_scale);
        if let Some(d) = &self.timeline.drag {
            let (rows, scale) = if d.upper {
                (&layout.upper, &layout.upper_scale)
            } else {
                (&layout.lower, &layout.lower_scale)
            };
            let painter = ui.painter_at(if d.upper { upper_rect } else { rows_clip });
            paint::preview(&painter, rows, scale, &p, &d.preview);
            self.drag_tooltip(ui, &d.preview);
        }
        if let Some(rect) = tray {
            let scale = layout.lower_scale;
            let span = (scale.frame(content.left()), scale.frame(content.right()));
            self.keyframe_tray(ui, rect, HEADER, span);
        }
        if let Some(rect) = path_bar {
            self.compound_path_bar(ui, rect, &p);
        }
    }

    fn compound_path_bar(&mut self, ui: &mut egui::Ui, rect: Rect, p: &Project) {
        let c = theme::colors();
        ui.painter().rect_filled(rect, 0.0, c.panel_dark);
        ui.painter()
            .hline(rect.x_range(), rect.top(), egui::Stroke::new(1.0, c.line));
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 2.0))),
            |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    let root = p.timeline().map_or("Close", |t| t.name.as_str());
                    if ui
                        .add(egui::Button::new(root).frame(false))
                        .double_clicked()
                    {
                        self.send("compound.close", json!({ "to": 0 }));
                    }
                    for (i, oc) in p.compound_path.iter().enumerate() {
                        let name = p
                            .compound(&oc.compound)
                            .map_or("Compound Clip", |k| k.name.as_str());
                        ui.label(dim("›"));
                        if i + 1 == p.compound_path.len() {
                            ui.label(RichText::new(name).strong());
                        } else if ui
                            .add(egui::Button::new(name).frame(false))
                            .double_clicked()
                        {
                            self.send("compound.close", json!({ "to": i + 1 }));
                        }
                    }
                });
            },
        );
    }

    fn playhead_color(&self) -> Color32 {
        if self.timeline.dynamic.is_some() {
            Color32::from_rgb(240, 200, 40)
        } else {
            theme::colors().playhead
        }
    }

    fn lower_scale(&mut self, content: Rect, playhead: f64) -> Scale {
        let ppf = self.timeline.options.ppf;
        if self.timeline.options.fixed_playhead {
            return Scale::anchored(self.fixed_x(content), playhead, ppf);
        }
        let visible = f64::from(content.width()) / ppf;
        let first = self.timeline.scroll;
        let p = playhead;
        if p < first || p > first + visible * 0.98 {
            self.timeline.scroll = (p - visible * 0.05).max(0.0);
        }
        Scale::anchored(content.left(), self.timeline.scroll, ppf)
    }

    fn timeline_toolbar(&mut self, ui: &mut egui::Ui, p: &Project) {
        use Toolbar as T;
        let page = self.effects_page.page;
        let filter = p
            .timeline()
            .map(|t| t.clip_filter.clone())
            .unwrap_or_default();
        let row = crate::gui::row::Row {
            left: match page {
                vidcut_core::request::Page::Export => &[T::Title, T::Render, T::Clips],
                vidcut_core::request::Page::Color => &[T::Title, T::Clips, T::Filter],
                vidcut_core::request::Page::Audio if p.automation_on() => &[
                    T::Title,
                    T::Monitor,
                    T::BusAssign,
                    T::Automation,
                    T::FollowsEdit,
                    T::Pencil,
                    T::Recording,
                ],
                vidcut_core::request::Page::Audio => {
                    &[T::Title, T::Monitor, T::BusAssign, T::Automation]
                }
                vidcut_core::request::Page::Edit => &[
                    T::ViewOptions,
                    T::Title,
                    T::Insert,
                    T::Overwrite,
                    T::Replace,
                    T::Snap,
                    T::Linked,
                    T::PositionLock,
                    T::Flag,
                ],
                _ => &[T::Title],
            },
            fill: None,
            right: &[T::Marks, T::ZoomOut, T::ZoomIn, T::Summary],
            leaving: &[
                T::Marks,
                T::Summary,
                T::ZoomOut,
                T::ZoomIn,
                T::Flag,
                T::PositionLock,
                T::Linked,
                T::Snap,
                T::Replace,
                T::Overwrite,
                T::Insert,
            ],
            group: |t| match t {
                T::ViewOptions
                | T::Title
                | T::Render
                | T::Clips
                | T::Filter
                | T::Monitor
                | T::BusAssign
                | T::Automation
                | T::FollowsEdit
                | T::Pencil
                | T::Recording => 0,
                T::Marks | T::ZoomOut | T::ZoomIn => 1,
                T::Summary => 2,
                T::Insert | T::Overwrite | T::Replace => 3,
                T::Snap | T::Linked | T::PositionLock => 4,
                T::Flag => 5,
            },
        };
        ui.horizontal(|ui| {
            self.fit_row(ui, row, |ws, ui, t| match t {
                T::Title => ui.label(RichText::new("Timeline").strong()),
                T::ViewOptions => {
                    let glyph = RichText::new(icon::VIEW_OPTIONS).size(15.0);
                    let r = ui.menu_button(glyph, |ui| ws.view_options_menu(ui));
                    r.response.on_hover_text("Timeline View Options")
                }
                T::Insert | T::Overwrite | T::Replace | T::Snap | T::Linked | T::PositionLock => {
                    ws.edit_tools(ui, p, t)
                }
                T::Flag => ws.flag_tool(ui),
                T::Render => ws.render_range_menu(ui),
                T::Clips => {
                    let r = ui.selectable_label(!ws.export.hide_clips, "Clips");
                    if r.clicked() {
                        ws.export.hide_clips = !ws.export.hide_clips;
                    }
                    if !filter.is_all() {
                        crate::gui::clip_filter::underline(ui, &r);
                    }
                    r
                }
                T::Filter => {
                    let mut to = None;
                    let ctx = crate::gui::clip_filter::Context {
                        project: p,
                        selected: ws.selected_strip_clips(p),
                        current: ws.current_strip_clip(p),
                        open_bin: (ws.left == crate::gui::title_browser::LeftTab::Pool)
                            .then_some(ws.snap.pool.bin.as_str()),
                    };
                    let r = ui.menu_button(icon::CLIP_FILTER, |ui| {
                        to = crate::gui::clip_filter::menu(ui, &filter, &ctx);
                    });
                    if let Some(f) = to {
                        ws.send("timeline.set", json!({ "clip_filter": f }));
                    }
                    r.response
                }
                T::Monitor => ws.monitor_menu(ui, p),
                T::BusAssign => {
                    let can = p.compound_path.is_empty();
                    let r = ui.add_enabled(
                        can,
                        egui::Button::selectable(ws.bus_assign_open(), "Bus Assign"),
                    );
                    if r.clicked() {
                        if ws.bus_assign_open() {
                            ws.close_bus_assign();
                        } else {
                            let _ = ws.open_bus_assign();
                        }
                    }
                    r
                }
                T::Automation => {
                    let r = ui.selectable_label(p.automation_on(), "Automation");
                    if r.clicked() {
                        ws.toggle_automation();
                    }
                    r
                }
                T::FollowsEdit => {
                    let on = p.settings.automation_follows_edit;
                    let r = ui.selectable_label(on, "Follows Edit");
                    if r.clicked() {
                        ws.send("project.set", json!({ "automation_follows_edit": !on }));
                    }
                    r
                }
                T::Pencil => {
                    let on = ws.automation.pencil;
                    let r = ui.selectable_label(on, "Pencil");
                    if r.clicked() {
                        ws.automation.pencil = !on;
                    }
                    r
                }
                T::Recording => ws.recording_menu(ui, p),
                T::Summary => ui.label(dim(format!(
                    "{} clips, {}",
                    p.tracks.iter().map(|t| t.clips.len()).sum::<usize>(),
                    ws.tc(p.end())
                ))),
                T::ZoomIn => {
                    let r = ui.small_button("+");
                    if r.clicked() {
                        let o = &mut ws.timeline.options;
                        o.ppf = (o.ppf * 1.5).min(*ZOOM.end());
                        o.save();
                    }
                    r
                }
                T::ZoomOut => {
                    let r = ui.small_button("−");
                    if r.clicked() {
                        let o = &mut ws.timeline.options;
                        o.ppf = (o.ppf / 1.5).max(*ZOOM.start());
                        o.save();
                    }
                    r
                }
                T::Marks => {
                    let marks = match (p.marks.mark_in, p.marks.mark_out) {
                        (None, None) => "no In/Out".to_string(),
                        (a, b) => format!(
                            "In {}  Out {}",
                            a.map_or("-".into(), |f| ws.tc(f)),
                            b.map_or("-".into(), |f| ws.tc(f - 1)),
                        ),
                    };
                    ui.label(dim(marks))
                }
            });
        });
    }

    fn timeline_boxes(
        &mut self,
        ui: &mut egui::Ui,
        upper: Rect,
        lower: Rect,
        rows: &Rows,
        p: &Project,
    ) {
        if self.one_timeline() {
            let area = lower.shrink2(vec2(3.0, 0.0));
            let split = area.left() + area.width() * 3.0 / (3 + self.tool_count()) as f32;
            let menus = Rect::from_min_max(area.min, pos2(split, area.bottom()));
            self.timeline_menus(ui, menus, p);
            let tools = Rect::from_min_max(pos2(split, area.top()), area.max);
            self.timeline_tools(ui, tools, p);
            return;
        }
        let strip = upper.right() - geometry::HEADER_LABEL;
        label_line(ui, Rect::from_min_max(pos2(strip, upper.top()), upper.max));
        let menus = Rect::from_min_max(upper.min, pos2(strip, upper.bottom()));
        self.timeline_menus(ui, menus, p);
        for row in &rows.rows {
            let r = row.rect.rect;
            let at = Rect::from_min_max(pos2(strip, r.top()), pos2(upper.right(), r.bottom()));
            self.track_label(ui, at, &row.track, p, true);
        }
        self.timeline_tools(ui, lower.shrink2(vec2(3.0, 0.0)), p);
    }

    fn timeline_menus(&mut self, ui: &mut egui::Ui, menus: Rect, p: &Project) {
        let mut slots = spread(menus, 3).into_iter();
        let named = |r: egui::Response, name: &str| {
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            r.on_hover_text(name);
        };
        let glyph = |g: &str| RichText::new(g).size(15.0);
        let mut menu = |ui: &mut egui::Ui| {
            let mut child = slot(ui, slots.next().unwrap_or(menus));
            child.spacing_mut().button_padding = vec2(3.0, 1.0);
            child
        };
        let r = menu(ui).menu_button(glyph(icon::TIMELINE_OPTIONS), |ui| self.options_menu(ui, p));
        named(r.response, "Timeline Options");
        let r = menu(ui).menu_button(glyph(icon::TIMELINE_ACTIONS), |ui| {
            self.timeline_actions_menu(ui, p, true)
        });
        named(r.response, "Timeline Actions");
        let r = menu(ui).menu_button(glyph(icon::EDIT_ACTIONS), |ui| self.edit_actions_menu(ui));
        named(r.response, "Edit Actions");
    }

    fn take_edit_only(&mut self, ui: &egui::Ui) {
        let id = egui::Id::unique("edit-only-rev");
        let seen = ui.data(|d| d.get_temp::<u64>(id).unwrap_or(0));
        if self.snap.edit_only_rev != seen {
            ui.data_mut(|d| d.insert_temp(id, self.snap.edit_only_rev));
            self.video_only = self.snap.video_only;
            self.audio_only = self.snap.audio_only;
        }
        let id = egui::Id::unique("source-controls-rev");
        let seen = ui.data(|d| d.get_temp::<u64>(id).unwrap_or(0));
        if self.snap.source_controls_rev != seen {
            ui.data_mut(|d| d.insert_temp(id, self.snap.source_controls_rev));
            self.source_controls = self.snap.source_controls.clone();
        }
    }

    fn source_shape(&self, p: &Project) -> Option<(bool, Vec<TrackFormat>)> {
        if self.snap.open_generator().is_some() {
            return Some((true, Vec::new()));
        }
        if let Some(k) = self.snap.open_compound() {
            let sound = k.has_sound().then_some(TrackFormat::Stereo);
            return (!self.snap.decompose_on_edit).then(|| {
                (
                    k.has_picture() || !k.has_sound(),
                    sound.into_iter().collect(),
                )
            });
        }
        if let Some(t) = self.snap.open_source_timeline() {
            let k = p.compound(&t.id)?;
            let sound = k.has_sound().then_some(TrackFormat::Stereo);
            return (!self.snap.decompose_on_edit).then(|| {
                (
                    k.has_picture() || !k.has_sound(),
                    sound.into_iter().collect(),
                )
            });
        }
        if self.snap.viewer != vidcut_core::request::ViewerMode::SourceClip {
            return None;
        }
        let m = p.media(self.snap.source_media.as_deref()?)?;
        let formats = m.info.sound_tracks().iter().map(|t| t.format).collect();
        Some((m.info.video.is_some(), formats))
    }

    fn source_rows(&self, p: &Project) -> (Vec<TrackFormat>, Vec<(String, String)>) {
        let Some((picture, formats)) = self.source_shape(p) else {
            return (Vec::new(), Vec::new());
        };
        let target = self.target.as_deref().filter(|t| p.track(t).is_some());
        let rows = self
            .source_controls
            .rows_of(picture, formats.len(), self.audio_only, target);
        (formats, rows)
    }

    fn source_control(&mut self, ui: &mut egui::Ui, at: Rect, id: &str, rows: &[(String, String)]) {
        let on = !self.source_controls.off.contains(id);
        let r = header_button(ui, at, id, &format!("Source {id}"), on);
        if r.clicked() {
            let mut off = self.source_controls.off.clone();
            if on {
                off.insert(id.to_string());
            } else {
                off.remove(id);
            }
            self.source_controls.off = off.clone();
            self.send("gui.source_tracks", json!({ "off": off }));
        }
        if !id.starts_with('A') {
            return;
        }
        r.context_menu(|ui| {
            for (other, _) in rows.iter().filter(|(o, _)| o.starts_with('A') && o != id) {
                if ui.button(other).clicked() {
                    let next = self.source_controls.swapped(id, other);
                    self.send("gui.source_tracks", json!({ "rows": next.rows }));
                    self.source_controls = next;
                    ui.close();
                }
            }
        });
    }

    fn empty_source_slot(
        &mut self,
        ui: &mut egui::Ui,
        at: Rect,
        t: &Track,
        rows: &[(String, String)],
    ) {
        let want = match t.kind {
            TrackKind::Video => "V1",
            TrackKind::Audio => "A1",
        };
        if rows.iter().all(|(id, _)| id != want) {
            return;
        }
        let r = ui.interact(at, egui::Id::unique(("source-slot", &t.id)), Sense::click());
        let name = format!("Source Slot {}", t.id);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        r.context_menu(|ui| {
            if ui.button(want).clicked() {
                self.target = (t.id != MAIN).then(|| t.id.clone());
                ui.close();
            }
        });
    }

    fn track_name_edit(&mut self, ui: &mut egui::Ui, t: &Track) {
        let field = egui::Id::unique(("track-name", &t.id));
        let Some((_, text)) = self.timeline.track_naming.as_mut() else {
            return;
        };
        let r = ui.add(
            egui::TextEdit::singleline(text)
                .id(field)
                .font(egui::TextStyle::Small)
                .desired_width(f32::INFINITY),
        );
        if r.has_focus() {
            return;
        }
        let text = text.trim().to_string();
        self.timeline.track_naming = None;
        if !ui.input(|i| i.key_pressed(egui::Key::Escape)) && text != track_title(t) {
            self.send("track.set", json!({ "track": t.id, "name": text }));
        }
    }

    fn source_only_rows(
        &mut self,
        ui: &mut egui::Ui,
        lower_rect: Rect,
        rows: &Rows,
        p: &Project,
        source: &(Vec<TrackFormat>, Vec<(String, String)>),
    ) {
        let (formats, all) = source;
        let mut lone: Vec<(usize, &String, &String)> = all
            .iter()
            .filter(|(id, row)| id.starts_with('A') && p.track(row).is_none())
            .filter_map(|(id, row)| Some((row[1..].parse().ok()?, id, row)))
            .collect();
        lone.sort();
        let Some(bottom) = rows
            .rows
            .iter()
            .filter(|r| p.track(&r.track).is_some())
            .map(|r| r.rect.rect.bottom())
            .reduce(f32::max)
        else {
            return;
        };
        for (k, (_, id, row)) in lone.into_iter().enumerate() {
            let top = bottom + k as f32 * geometry::SOURCE_ROW;
            let line = Rect::from_min_max(
                pos2(lower_rect.left() + 2.0, top),
                pos2(lower_rect.left() + HEADER - 4.0, top + geometry::SOURCE_ROW),
            );
            if !line.intersects(rows.area) {
                continue;
            }
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(line));
            child.set_clip_rect(line.intersect(child.clip_rect()));
            let (at, rest) = geometry::source_strip(line);
            self.source_control(&mut child, at, id, all);
            let format = id[1..]
                .parse::<usize>()
                .ok()
                .and_then(|n| formats.get(n - 1))
                .map_or(String::new(), |f| f.label());
            let c = theme::colors();
            let font = egui::TextStyle::Small.resolve(child.style());
            let painter = child.painter();
            painter.text(
                rest.right_center() - vec2(4.0, 0.0),
                Align2::RIGHT_CENTER,
                row,
                font.clone(),
                c.text_dim,
            );
            painter.text(
                rest.right_center() - vec2(geometry::HEADER_LABEL + 6.0, 0.0),
                Align2::RIGHT_CENTER,
                format,
                font,
                c.text_dim,
            );
        }
    }

    pub(crate) fn edit_only_toggles(&mut self, ui: &mut egui::Ui, size: f32) {
        let video = self.video_only;
        let r = ui.add(egui::Button::selectable(
            video,
            RichText::new(icon::VIDEO_ONLY).size(size),
        ));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, video, "Video Only"));
        if r.on_hover_text("Insert Video Only").clicked() {
            let on = !video;
            self.video_only = on;
            if on {
                self.audio_only = false;
            }
            self.send("gui.only", json!({ "video_only": on }));
        }
        let audio = self.audio_only;
        let r = ui.add(egui::Button::selectable(
            audio,
            RichText::new(icon::AUDIO_ONLY).size(size),
        ));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, audio, "Audio Only"));
        if r.on_hover_text("Insert Audio Only").clicked() {
            let on = !audio;
            self.audio_only = on;
            if on {
                self.video_only = false;
            }
            self.send("gui.only", json!({ "audio_only": on }));
        }
    }

    fn timeline_tools(&mut self, ui: &mut egui::Ui, area: Rect, p: &Project) {
        let mut slots = spread(area, self.tool_count()).into_iter();
        let mut tool = |ui: &mut egui::Ui| {
            let mut child = slot(ui, slots.next().unwrap_or(area));
            child.spacing_mut().button_padding = vec2(2.0, 0.0);
            child.spacing_mut().interact_size.y = BOX_CONTROL;
            child
        };
        match self.edit_tool() {
            Some(_) => {
                self.tool_button(
                    &mut tool(ui),
                    (icon::SELECTION_TOOL, "Selection Mode"),
                    Action::SelectionTool,
                    EditTool::Selection,
                );
                self.tool_button(
                    &mut tool(ui),
                    (icon::TRIM_TOOL, "Trim Edit Mode"),
                    Action::TrimTool,
                    EditTool::Trim,
                );
            }
            None => {
                let ripple = p.settings.ripple_on;
                if icon_toggle(&mut tool(ui), icon::RIPPLE, "Ripple On", ripple)
                    .on_hover_text("Ripple On")
                    .clicked()
                {
                    self.send("project.set", json!({ "ripple_on": !ripple }));
                }
            }
        }
        let mode = match self.timeline.options.dynamic_mode {
            tools::DynamicMode::Slip => "Dynamic Trim Mode (Slip)",
            tools::DynamicMode::Slide => "Dynamic Trim Mode (Slide)",
        };
        let r = icon_toggle(
            &mut tool(ui),
            icon::DYNAMIC_TRIM,
            "Dynamic Trim",
            self.timeline.dynamic.is_some(),
        )
        .on_hover_text(mode);
        if r.clicked() {
            self.toggle_dynamic();
        }
        r.context_menu(|ui| {
            let o = &mut self.timeline.options;
            let before = o.dynamic_mode;
            ui.radio_value(&mut o.dynamic_mode, tools::DynamicMode::Slip, "Slip");
            ui.radio_value(&mut o.dynamic_mode, tools::DynamicMode::Slide, "Slide");
            if o.dynamic_mode != before {
                o.save();
                ui.close();
            }
        });
        match self.edit_tool() {
            Some(_) => self.tool_button(
                &mut tool(ui),
                (icon::BLADE_TOOL, "Blade Edit Mode"),
                Action::BladeTool,
                EditTool::Blade,
            ),
            None => {
                if icon_toggle(&mut tool(ui), icon::SPLIT, "Split", false)
                    .on_hover_text("Split")
                    .clicked()
                {
                    self.split_at_playhead();
                }
            }
        }
        if icon_toggle(&mut tool(ui), icon::MARKER, "Marker", false)
            .on_hover_text("Add Marker")
            .clicked()
        {
            self.send("markers.add", json!({ "at": self.snap.timeline.position }));
        }
        if self.edit_tool().is_none()
            && icon_toggle(&mut tool(ui), icon::SNAP, "Snap", self.snapping())
                .on_hover_text("Snap")
                .clicked()
        {
            self.toggle_snap();
        }
        if icon_toggle(&mut tool(ui), icon::KEYFRAMES, "Keyframes", self.key_tray)
            .on_hover_text("Keyframes")
            .clicked()
        {
            self.key_tray = !self.key_tray;
        }
    }

    fn toggle_snap(&mut self) {
        self.timeline.options.snapping = !self.timeline.options.snapping;
        self.timeline.options.save();
    }

    fn edit_tools(&mut self, ui: &mut egui::Ui, p: &Project, which: Toolbar) -> egui::Response {
        let named = |ws: &Self, name: &str, action: Action| ws.snap.bindings.named(name, action);
        match which {
            Toolbar::Insert => {
                let tip = named(self, "Insert Clip", Action::SmartInsert);
                let r = icon_toggle(ui, icon::INSERT_CLIP, "Insert Clip", false).on_hover_text(tip);
                if r.clicked() {
                    self.edit_function("edit.insert");
                }
                r
            }
            Toolbar::Overwrite => {
                let tip = named(self, "Overwrite Clip", Action::Overwrite);
                let r = icon_toggle(ui, icon::OVERWRITE_CLIP, "Overwrite Clip", false)
                    .on_hover_text(tip);
                if r.clicked() {
                    self.edit_function("edit.overwrite");
                }
                r
            }
            Toolbar::Replace => {
                let tip = named(self, "Replace Clip", Action::ReplaceClip);
                let r =
                    icon_toggle(ui, icon::REPLACE_CLIP, "Replace Clip", false).on_hover_text(tip);
                if r.clicked() {
                    self.replace_clip();
                }
                r
            }
            Toolbar::Snap => {
                let tip = named(self, "Snap", Action::Snapping);
                let r = icon_toggle(ui, icon::SNAP, "Snap", self.snapping()).on_hover_text(tip);
                if r.clicked() {
                    self.toggle_snap();
                }
                r
            }
            Toolbar::Linked => {
                let linked = self.timeline.options.linked_selection;
                let glyph = if linked { icon::LINKED } else { icon::UNLINKED };
                let tip = named(self, "Linked Selection", Action::LinkedSelection);
                let r = icon_toggle(ui, glyph, "Linked Selection", linked).on_hover_text(tip);
                if r.clicked() {
                    self.timeline.options.linked_selection = !linked;
                    self.timeline.options.save();
                }
                r
            }
            _ => {
                let on = p.settings.position_lock;
                let r = icon_toggle(ui, icon::POSITION_LOCK, "Position Lock", on)
                    .on_hover_text("Position Lock");
                if r.clicked() {
                    self.send("project.set", json!({ "position_lock": !on }));
                }
                r
            }
        }
    }

    fn tool_button(
        &mut self,
        ui: &mut egui::Ui,
        (glyph, name): (&str, &str),
        action: Action,
        which: EditTool,
    ) {
        let label = self.snap.bindings.named(name, action);
        if icon_toggle(ui, glyph, name, self.timeline.tool == which)
            .on_hover_text(label)
            .clicked()
        {
            self.timeline.tool = which;
        }
    }

    fn options_menu(&mut self, ui: &mut egui::Ui, p: &Project) {
        let mut ripple = p.settings.ripple_on;
        if self.edit_tool().is_none() && ui.checkbox(&mut ripple, "Ripple On").changed() {
            self.send("project.set", json!({ "ripple_on": ripple }));
        }
        let snap = self.snap.bindings.named("Snap", Action::Snapping);
        let linked = self
            .snap
            .bindings
            .named("Linked Selection", Action::LinkedSelection);
        let cut = self.effects_page.page == Page::Cut;
        let edit = self.effects_page.page == Page::Edit;
        let o = &mut self.timeline.options;
        let before = o.clone();
        ui.checkbox(&mut o.snapping, snap);
        if !edit {
            ui.checkbox(&mut o.fixed_playhead, "Fixed Playhead");
        }
        ui.checkbox(&mut o.trim_to_audio, "Trim to Audio");
        if !cut {
            ui.checkbox(&mut o.linked_selection, linked);
        }
        ui.checkbox(&mut o.safe_edit, "Trim with Safe Edit");
        ui.separator();
        if !edit {
            ui.checkbox(&mut o.names, "Display Clip Names");
            ui.checkbox(&mut o.durations, "Display Clip Durations");
        }
        ui.checkbox(&mut o.status, "Display Clip Status");
        if !edit {
            view::clip_view_items(ui, &mut o.clip_view);
            ui.checkbox(&mut o.waveforms, "Waveforms");
        }
        ui.checkbox(&mut o.minimize_subtitles, "Minimize Subtitle Track");
        ui.separator();
        ui.checkbox(&mut o.boring, "Boring Detector");
        let open_boring = ui.button("Analyze Timeline Edits…").clicked();
        if *o != before {
            o.save();
        }
        if open_boring {
            self.timeline.boring_dialog = Some((
                self.timeline.options.boring_secs,
                self.timeline.options.jump_frames,
            ));
            ui.close();
        }
    }

    pub(super) fn speech_item(&mut self, ui: &mut egui::Ui) {
        if ui.button("Create Subtitles from Audio…").clicked() {
            self.open_speech();
            ui.close();
        }
    }

    pub(super) fn timeline_actions_menu(&mut self, ui: &mut egui::Ui, p: &Project, speech: bool) {
        let selected = self.snap.selection.clips.clone();
        let with = |want: fn(&vidcut_core::model::Clip) -> bool| {
            selected.iter().any(|id| p.clip(id).is_some_and(want))
        };
        if speech {
            self.speech_item(ui);
        }
        let video = with(|c| c.video);
        if ui
            .add_enabled(video, egui::Button::new("Detect Scene Cuts"))
            .clicked()
        {
            self.send("edit.detect_scene_cuts", json!({ "clips": selected }));
            ui.close();
        }
        if !video {
            super::dialog::why(ui, "select clips with video");
        }
        ui.separator();
        if ui.button("Add Video Track").clicked() {
            self.send("track.add", json!({ "kind": "video" }));
            ui.close();
        }
        if ui.button("Add Audio Track").clicked() {
            self.send("track.add", json!({ "kind": "audio" }));
            ui.close();
        }
        if ui.button("Add Subtitle Track").clicked() {
            self.send("track.add", json!({ "kind": "subtitle" }));
            ui.close();
        }
        ui.separator();
        let at = self.snap.timeline.position;
        let bindings = self.snap.bindings.clone();
        if ui
            .button(bindings.named("Split Clips", Action::Split))
            .clicked()
        {
            self.split_at_playhead();
            ui.close();
        }
        if ui.button("Join Match Edit Clips").clicked() {
            self.send(
                "edit.join",
                json!({ "at": at, "clips": self.snap.selection.clips }),
            );
            ui.close();
        }
        if ui
            .button(bindings.named("Add Marker", Action::AddMarker))
            .clicked()
        {
            self.send("markers.add", json!({ "at": at }));
            ui.close();
        }
        ui.separator();
        if ui.button("Clear Transition from All Edits").clicked() {
            self.send("edit.remove_transition", json!({ "all": true }));
            ui.close();
        }
        if ui.button("Add Dissolve to All Edits").clicked() {
            self.send("edit.dissolve", json!({ "all": true }));
            ui.close();
        }
        ui.separator();
        if ui.button("Add Title").clicked() {
            self.add_title(ui.ctx());
            ui.close();
        }
        if ui.button("Add Subtitle").clicked() {
            self.add_subtitle(ui.ctx(), None);
            ui.close();
        }
        let shown = vidcut_core::ops::subtitles::shown(p)
            .ok()
            .map(|i| &p.subtitles[i])
            .filter(|t| !t.cues.is_empty());
        if ui
            .add_enabled(
                shown.is_some(),
                egui::Button::new("Re-time Subtitles to Speech…"),
            )
            .clicked()
            && let Some(t) = shown
        {
            self.open_retime(&t.id);
            ui.close();
        }
        if shown.is_none() {
            super::dialog::why(ui, "the shown subtitle track has no subtitles");
        }
        let sound = vidcut_core::ops::linked::sounds(p, &selected)
            .iter()
            .any(|id| p.clip(id).is_some_and(|c| c.audio.is_some()));
        if ui
            .add_enabled(sound, egui::Button::new("Ripple Delete Silence…"))
            .clicked()
        {
            self.open_silence(selected.clone());
            ui.close();
        }
        if !sound {
            super::dialog::why(ui, "select clips with sound");
        }
    }

    fn edit_actions_menu(&mut self, ui: &mut egui::Ui) {
        let at = self.snap.timeline.position;
        for (label, edge) in [
            ("Trim Start to Playhead", "head"),
            ("Trim End to Playhead", "tail"),
        ] {
            if ui.button(label).clicked() {
                if self.effects_page.page == Page::Edit {
                    self.trim_start_end(edge, None);
                } else {
                    let params =
                        json!({ "edge": edge, "at": at, "clips": self.snap.selection.clips });
                    self.send("edit.trim_to_playhead", params);
                }
                ui.close();
            }
        }
        let target = (self.project())
            .and_then(|p| ops::linked::timecode_target(p, &self.snap.selection.clips, at).ok());
        if ui
            .add_enabled(target.is_some(), egui::Button::new("Resync Clip"))
            .on_disabled_hover_text("Select or put the playhead on a clip off its timecode")
            .clicked()
        {
            if let Some(id) = target {
                let gap = self.effects_page.page == Page::Edit;
                self.send(
                    "edit.resync",
                    json!({ "clip": id, "how": "timecode", "gap": gap }),
                );
            }
            ui.close();
        }
        if ui
            .add_enabled(
                !self.snap.selection.clips.is_empty(),
                egui::Button::new(
                    self.snap
                        .bindings
                        .named("Change Clip Duration…", Action::ChangeDuration),
                ),
            )
            .clicked()
        {
            self.timeline.duration_dialog = Some(String::new());
            ui.close();
        }
        if ui
            .add_enabled(
                !self.snap.selection.clips.is_empty(),
                egui::Button::new(
                    self.snap
                        .bindings
                        .named("Change Clip Speed…", Action::ChangeSpeed),
                ),
            )
            .clicked()
        {
            self.open_speed_dialog();
            ui.close();
        }
        if self.snap.selection.clips.is_empty() {
            super::dialog::why(ui, "select clips first");
        }
    }

    fn scroll_rows(&mut self, ui: &egui::Ui, band: Rect, rows: &Rows) {
        let over = rows.overflow(NEW_TRACK_STRIP);
        if over <= 0.0 || self.timeline.drag.is_some() || !ui.rect_contains_pointer(band) {
            return;
        }
        let dy = ui.input(
            |i| match i.modifiers.command || i.modifiers.alt || i.modifiers.shift {
                true => 0.0,
                false => i.smooth_scroll_delta.y,
            },
        );
        if dy != 0.0 {
            self.timeline.rows_lift = (self.timeline.rows_lift + dy).clamp(0.0, over);
            ui.ctx().request_repaint();
        }
    }

    fn row_scrollbar(&mut self, ui: &egui::Ui, rows: &Rows) {
        let over = rows.overflow(NEW_TRACK_STRIP);
        if over <= 0.0 {
            return;
        }
        let area = rows.area;
        let bar = Rect::from_min_max(
            pos2(area.right() - 8.0, area.top() + NEW_TRACK_STRIP),
            pos2(area.right() - 2.0, area.bottom()),
        );
        let used = rows.used().max(1.0);
        let h = bar.height();
        let thumb_h = (h * (used - over) / used).clamp(16.0_f32.min(h), h);
        let travel = (h - thumb_h).max(1.0);
        let resp = ui.interact(
            bar,
            ui.scope_id().with("row-scrollbar"),
            Sense::click_and_drag(),
        );
        if resp.dragged() {
            let dy = resp.drag_delta().y;
            self.timeline.rows_lift =
                (self.timeline.rows_lift - dy * over / travel).clamp(0.0, over);
        } else if resp.clicked()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let at = ((pos.y - bar.top() - thumb_h / 2.0) / travel).clamp(0.0, 1.0);
            self.timeline.rows_lift = over * (1.0 - at);
        }
        let top = bar.top() + travel * (over - self.timeline.rows_lift) / over;
        let thumb = Rect::from_min_size(pos2(bar.left(), top), vec2(bar.width(), thumb_h));
        let c = theme::colors();
        let painter = ui.painter_at(bar);
        painter.rect_filled(bar, 3.0, c.panel_dark.gamma_multiply(0.8));
        let shade = if resp.hovered() || resp.dragged() {
            c.text_dim
        } else {
            c.line
        };
        painter.rect_filled(thumb, 3.0, shade);
    }

    fn track_label(
        &mut self,
        ui: &mut egui::Ui,
        at: Rect,
        track: &str,
        p: &Project,
        upper: bool,
    ) -> egui::Response {
        let r = ui.interact(
            at,
            egui::Id::unique(("track-label", track, upper)),
            Sense::click(),
        );
        let subtitle = p.subtitle_track(track);
        let auto = p
            .track(track)
            .filter(|_| self.effects_page.page == Page::Edit && !upper);
        let (on, text) = match (subtitle, auto) {
            (Some(s), _) => (false, format!("ST{}", s.id.trim_start_matches('S'))),
            (None, Some(t)) => (t.auto_select, track.to_string()),
            (None, None) => (self.is_target(track), track.to_string()),
        };
        r.widget_info(|| match (subtitle, auto) {
            (Some(s), _) => {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Inspector {}", s.id))
            }
            (None, Some(_)) => egui::WidgetInfo::selected(
                egui::Role::Button,
                true,
                on,
                format!("Auto Select {track}"),
            ),
            (None, None) => {
                egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("Target {track}"))
            }
        });
        let c = theme::colors();
        let color = if on {
            c.accent
        } else if r.hovered() {
            c.text
        } else {
            c.text_dim
        };
        let font = egui::TextStyle::Small.resolve(ui.style());
        let under = p
            .track(track)
            .filter(|_| self.paired_rows())
            .and_then(|t| geometry::over(p, t));
        let lines = |s: String| ui.painter().layout_no_wrap(s, font.clone(), color);
        let mut galley = lines(match &under {
            Some(a) => format!("{text}\n{a}"),
            None => text.clone(),
        });
        if under.is_some() && galley.size().y > at.height() + 2.0 {
            galley = lines(text);
        }
        if galley.size().y <= at.height() + 2.0 {
            let pos = egui::Align2::CENTER_CENTER
                .anchor_size(at.center(), galley.size())
                .min;
            ui.painter()
                .with_clip_rect(at.intersect(ui.clip_rect()))
                .galley(pos, galley, color);
        }
        if r.clicked() {
            match (subtitle, auto) {
                (Some(s), _) => self.open_track_dialog(s),
                (None, Some(t)) => {
                    let keys = ui.input(|i| i.modifiers);
                    self.auto_select_click(p, t, keys);
                }
                (None, None) => self.target = (track != MAIN).then(|| track.to_string()),
            }
        }
        r
    }

    fn auto_select_click(&mut self, p: &Project, t: &Track, keys: egui::Modifiers) {
        let kind = |x: &&Track| x.kind == t.kind;
        let (change, label): (Vec<(&str, bool)>, String) = if keys.alt {
            let all = p.tracks.iter().filter(kind);
            let change = all.map(|x| (x.id.as_str(), x.id == t.id)).collect();
            (change, format!("Auto Select Only {}", t.id))
        } else if keys.shift {
            let on = !t.auto_select;
            let change = p
                .tracks
                .iter()
                .filter(kind)
                .map(|x| (x.id.as_str(), on))
                .collect();
            let what = if on { "On" } else { "Off" };
            (
                change,
                format!("Auto Select {what} for {}", kind_title(t.kind)),
            )
        } else {
            let change = vec![(t.id.as_str(), !t.auto_select)];
            (change, format!("Auto Select {}", t.id))
        };
        let change: Vec<(&str, bool)> = change
            .into_iter()
            .filter(|(id, on)| p.track(id).is_some_and(|x| x.auto_select != *on))
            .collect();
        self.set_tracks(&change, "auto_select", label);
    }

    fn set_tracks(&mut self, change: &[(&str, bool)], field: &str, label: String) {
        let params = |id: &str, on: bool| {
            let mut params = json!({ "track": id });
            params[field] = json!(on);
            params
        };
        match change {
            [] => {}
            [(id, on)] => self.send("track.set", params(id, *on)),
            _ => {
                let commands: Vec<Value> = change
                    .iter()
                    .map(|(id, on)| json!({ "method": "track.set", "params": params(id, *on) }))
                    .collect();
                self.send("apply", json!({ "commands": commands, "label": label }));
            }
        }
    }

    fn track_headers(&mut self, ui: &mut egui::Ui, lower_rect: Rect, rows: &Rows, p: &Project) {
        let source = self.source_rows(p);
        for row in &rows.rows {
            let r = row.rect.rect;
            if !r.intersects(rows.area) {
                continue;
            }
            let rect = Rect::from_min_max(
                pos2(lower_rect.left() + 2.0, r.top()),
                pos2(lower_rect.left() + HEADER - 4.0, r.bottom()),
            );
            if let Some(s) = p.subtitle_track(&row.track) {
                self.subtitle_header(ui, rect, s, p);
                continue;
            }
            let Some(t) = p.track(&row.track) else {
                continue;
            };
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            child.set_clip_rect(rect.intersect(child.clip_rect()));
            child.spacing_mut().button_padding.x = 3.0;
            let edit = self.effects_page.page == Page::Edit;
            if let Some(color) = theme::clip_color(ops::track_color(t)).filter(|_| edit) {
                let bar = Rect::from_min_max(
                    pos2(lower_rect.left(), r.top()),
                    pos2(lower_rect.left() + 2.0, r.bottom()),
                );
                ui.painter().rect_filled(bar, 0.0, color);
            }
            let (source_at, rect) = geometry::source_strip(rect);
            if let Some((id, _)) = source.1.iter().find(|(_, r)| *r == t.id) {
                self.source_control(&mut child, source_at, id, &source.1);
            } else if edit {
                self.empty_source_slot(&mut child, source_at, t, &source.1);
            }
            let parts = geometry::header_parts(rect);
            label_line(&child, parts.label);
            let area = child.interact(
                parts.name,
                egui::Id::unique(("track-header", &t.id)),
                Sense::click(),
            );
            let naming =
                edit && (self.timeline.track_naming.as_ref()).is_some_and(|(id, _)| *id == t.id);
            let shown = match edit {
                true => Some(track_title(t)),
                false => t.name.clone(),
            };
            let mut name = child.new_child(
                egui::UiBuilder::new()
                    .max_rect(parts.name)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            if naming {
                self.track_name_edit(&mut name, t);
            } else if let Some(n) = shown {
                name.add(
                    egui::Label::new(RichText::new(n).small())
                        .truncate()
                        .selectable(false),
                );
            }
            if edit && r.height() >= geometry::TWO_LINES {
                let n = t.clips.len();
                let text = match n {
                    1 => "1 Clip".to_string(),
                    _ => format!("{n} Clips"),
                };
                child.painter().text(
                    pos2(parts.name.left(), parts.name.bottom() + 2.0),
                    Align2::LEFT_TOP,
                    text,
                    egui::TextStyle::Small.resolve(child.style()),
                    theme::colors().text_dim,
                );
            }
            if area.clicked() && !naming {
                match edit {
                    true => {
                        let field = egui::Id::unique(("track-name", &t.id));
                        self.timeline.track_naming = Some((t.id.clone(), track_title(t)));
                        child.memory_mut(|m| m.request_focus(field));
                    }
                    false => self.target = (t.id != MAIN).then(|| t.id.clone()),
                }
            }
            if t.has_sound() {
                format_label(&child, parts.name, t);
            }
            let pick = self.track_label(&mut child, parts.label, &t.id, p, false);
            let cut = self.effects_page.page == Page::Cut;
            let sound_row = cut && t.kind == TrackKind::Audio;
            area.union(pick).context_menu(|ui| {
                if !sound_row && ui.button("Add Video Track").clicked() {
                    self.send("track.add", json!({ "kind": "video" }));
                    ui.close();
                }
                if (!cut || sound_row) && ui.button("Add Audio Track").clicked() {
                    self.send("track.add", json!({ "kind": "audio" }));
                    ui.close();
                }
                if !cut && ui.button("Add Subtitle Track").clicked() {
                    self.send("track.add", json!({ "kind": "subtitle" }));
                    ui.close();
                }
                let pair: Vec<&Track> = std::iter::once(t)
                    .chain(
                        geometry::over(p, t)
                            .filter(|a| rows.rows.iter().all(|r| &r.track != a))
                            .and_then(|a| p.track(&a))
                            .filter(|a| a.number() == t.number()),
                    )
                    .collect();
                let n: usize = pair.iter().map(|x| x.clips.len()).sum();
                let text = if n == 0 {
                    "Delete Track".to_string()
                } else {
                    format!("Delete Track and Its {n} Clip(s)")
                };
                let kept = pair.iter().any(|x| ops::last_of_kind(p, x));
                if ui.add_enabled(!kept, egui::Button::new(text)).clicked() {
                    let commands: Vec<Value> = pair
                        .iter()
                        .map(|x| {
                            let params = json!({ "track": x.id, "force": true });
                            json!({ "method": "track.remove", "params": params })
                        })
                        .collect();
                    let label = format!("Delete Track {}", t.id);
                    self.send("apply", json!({ "commands": commands, "label": label }));
                    if pair.iter().all(|x| !x.locked) {
                        for x in &pair {
                            self.renumber_after(&x.id);
                        }
                    }
                    ui.close();
                }
                if !cut && t.has_sound() {
                    self.track_type_menu(ui, t);
                }
                if edit {
                    ui.menu_button("Change Track Color", |ui| {
                        if let Some(color) = track_color_menu(ui, t.color.as_deref()) {
                            self.send("track.set", json!({ "track": t.id, "color": color }));
                            ui.close();
                        }
                    });
                }
                if t.kind == TrackKind::Video {
                    ui.separator();
                    let mut excluded = !t.render_cache;
                    if ui
                        .checkbox(&mut excluded, "Exclude Track from Caching")
                        .changed()
                    {
                        self.send(
                            "track.set",
                            json!({ "track": t.id, "render_cache": !excluded }),
                        );
                        ui.close();
                    }
                }
            });
            let (lock_at, second) = match edit {
                true => (parts.icons[0], parts.icons[1]),
                false => (parts.icons[1], parts.icons[0]),
            };
            if !edit {
                let enlarged = self.timeline.enlarged.as_deref() == Some(t.id.as_str());
                let glyph = if enlarged {
                    icon::SHRINK
                } else {
                    icon::ENLARGE
                };
                let name = format!("Enlarge {}", t.id);
                if header_button(&mut child, second, glyph, &name, enlarged)
                    .on_hover_text("Enlarge Track")
                    .clicked()
                {
                    self.timeline.enlarged = (!enlarged).then(|| t.id.clone());
                }
            }
            let shift = edit && child.input(|i| i.modifiers.shift);
            let lock = if t.locked {
                icon::LOCKED
            } else {
                icon::UNLOCKED
            };
            let command = edit && child.input(|i| i.modifiers.command);
            let held = edit && (p.settings.position_lock || t.position_lock);
            let locks = match (shift, t.locked) {
                _ if command => json!({ "track": t.id, "position_lock": true }),
                _ if edit && t.position_lock => json!({ "track": t.id, "position_lock": false }),
                (true, false) => every_track(p, None, "locked", true, "Lock All Tracks"),
                (true, true) => every_track(p, None, "locked", false, "Unlock All Tracks"),
                (false, _) => json!({ "track": t.id, "locked": !t.locked }),
            };
            let tip = if held { "Position Lock" } else { "Lock Track" };
            let mut buttons = vec![("Lock", tip, t.locked, lock, locks, lock_at)];
            if edit {
                let syncs = match shift {
                    true => {
                        let label = format!("Sync Lock {}", kind_title(t.kind));
                        every_track(p, Some(t.kind), "sync_lock", !t.sync_lock, &label)
                    }
                    false => json!({ "track": t.id, "sync_lock": !t.sync_lock }),
                };
                let tip = "Sync Lock";
                buttons.push((
                    "Sync Lock",
                    tip,
                    t.sync_lock,
                    icon::SYNC_LOCK,
                    syncs,
                    second,
                ));
            }
            if t.has_sound() || self.paired_rows() {
                let (shown, heard) = if t.has_sound() {
                    (Some(t.id.clone()), vec![t.id.clone()])
                } else {
                    (geometry::over(p, t), geometry::heard_on(p, t))
                };
                let muted = shown.and_then(|id| p.track(&id)).is_some_and(|a| a.muted);
                let sound = if muted {
                    icon::AUDIO_OFF
                } else {
                    icon::AUDIO_ON
                };
                let commands: Vec<Value> = heard
                    .iter()
                    .map(|id| json!({ "track": id, "muted": !muted }))
                    .collect();
                let change = match commands.as_slice() {
                    [] => Value::Null,
                    [one] => one.clone(),
                    _ => json!({
                        "commands": commands
                            .iter()
                            .map(|c| json!({ "method": "track.set", "params": c }))
                            .collect::<Vec<_>>(),
                        "label": format!(
                            "{} {}",
                            if muted { "Unmute" } else { "Mute" },
                            heard.join(", ")
                        ),
                    }),
                };
                let tip = if muted { "Unmute Track" } else { "Mute Track" };
                buttons.push(("Audio", tip, muted, sound, change, parts.icons[3]));
            }
            if t.kind == TrackKind::Video {
                let picture = if t.video_enabled {
                    icon::VIDEO_ON
                } else {
                    icon::VIDEO_OFF
                };
                let change = json!({ "track": t.id, "video_enabled": !t.video_enabled });
                buttons.push((
                    "Video",
                    "Disable Track",
                    !t.video_enabled,
                    picture,
                    change,
                    parts.icons[4],
                ));
            }
            for (what, tip, lit, glyph, change, at) in buttons {
                let name = format!("{what} {}", t.id);
                let red = held && what == "Lock";
                if colored_header_button(&mut child, at, glyph, &name, (lit, red))
                    .on_hover_text(tip)
                    .clicked()
                    && !change.is_null()
                {
                    let method = if change.get("commands").is_some() {
                        "apply"
                    } else {
                        "track.set"
                    };
                    self.send(method, change);
                }
            }
            let paired = geometry::over(p, t)
                .filter(|_| self.paired_rows())
                .and_then(|id| p.track(&id));
            let solo = if t.kind == TrackKind::Audio {
                Some(t)
            } else {
                paired
            };
            if let Some(a) = solo {
                let tip = if a.solo {
                    "Solo Track Off"
                } else {
                    "Solo Track On"
                };
                self.solo_button(&mut child, parts.icons[2], a, p, tip);
            }
        }
        self.source_only_rows(ui, lower_rect, rows, p, &source);
    }

    fn solo_button(&mut self, ui: &mut egui::Ui, at: Rect, t: &Track, p: &Project, tip: &str) {
        let vca = p.vca_level(t.vca.as_deref());
        let solo = ui.put(
            at,
            super::mixer::solo_look(t, vca, RichText::new("S").size(13.0)),
        );
        let name = format!("Solo {}", t.id);
        solo.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, t.solo, &name));
        let solo = solo.on_hover_text(tip);
        self.solo_clicked(&solo, t);
    }

    fn audio_headers(&mut self, ui: &mut egui::Ui, lower_rect: Rect, rows: &Rows, p: &Project) {
        let meters = self.timeline_levels();
        let width = self.viewer_meter_width();
        for row in &rows.rows {
            let r = row.rect.rect;
            if !r.intersects(rows.area) {
                continue;
            }
            let Some(t) = p.track(&row.track) else {
                continue;
            };
            let rect = Rect::from_min_max(
                pos2(lower_rect.left() + 6.0, r.top()),
                pos2(lower_rect.left() + HEADER - 6.0, r.bottom()),
            );
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            child.set_clip_rect(rect.intersect(child.clip_rect()));
            child.spacing_mut().button_padding.x = 3.0;
            let parts = geometry::audio_header_parts(
                rect,
                width,
                p.compound_path.is_empty(),
                p.automation_on(),
            );
            let area = child.interact(
                rect,
                egui::Id::unique(("audio-header", &t.id)),
                Sense::click(),
            );
            if area.clicked() {
                self.target = (t.id != MAIN).then(|| t.id.clone());
            }
            let pick = self.track_label(&mut child, parts.label, &t.id, p, false);
            area.union(pick)
                .context_menu(|ui| self.audio_header_menu(ui, p, t));
            if let Some(at) = parts.name {
                format_label(&child, at, t);
            }
            if let (Some(at), Some(n)) = (parts.name, &t.name) {
                let mut name = child.new_child(
                    egui::UiBuilder::new()
                        .max_rect(at)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                name.add(
                    egui::Label::new(RichText::new(n).small())
                        .truncate()
                        .selectable(false),
                );
            }
            let lock = if t.locked {
                icon::LOCKED
            } else {
                icon::UNLOCKED
            };
            let [lock_at, solo_at, mute_at] = parts.buttons;
            let vca = p.vca_level(t.vca.as_deref());
            let now = self.snap.player(PlayerId::Timeline).position as f64;
            let auto = |param: Param| {
                (!p.followed(t).points(param).is_empty())
                    .then(|| ops::automation::value_at(t, param, now))
            };
            let muted = auto(Param::Mute).map_or(t.muted, |v| v == 1.0);
            let buttons = [
                (
                    "Lock",
                    "Lock Track",
                    lock,
                    t.locked,
                    t.locked,
                    "locked",
                    lock_at,
                ),
                (
                    "Mute",
                    "Mute",
                    "M",
                    muted || vca.muted,
                    t.muted,
                    "muted",
                    mute_at,
                ),
            ];
            for (what, tip, glyph, lit, own, key, at) in buttons {
                let name = format!("{what} {}", t.id);
                if key == "muted" && auto(Param::Mute).is_some() {
                    held_header_button(&mut child, at, glyph, &name, lit);
                    continue;
                }
                if header_button(&mut child, at, glyph, &name, lit)
                    .on_hover_text(tip)
                    .clicked()
                {
                    self.send("track.set", json!({ "track": t.id, key: !own }));
                }
            }
            self.solo_button(&mut child, solo_at, t, p, "Solo");
            match auto(Param::Fader) {
                Some(db) => self.automated_fader(&mut child, parts.fader, db, vca.volume_db),
                None => {
                    self.fader_field(&mut child, parts.fader, t, vca.volume_db);
                }
            }
            if let Some(at) = parts.outputs {
                self.audio_header_outputs(&mut child, at, p, t);
            }
            if let Some(line) = parts.automation {
                self.automation_menu(&mut child, line, t);
            }
            self.track_meter(child.painter(), parts.meter, &t.id, &meters.of(&t.id));
        }
        self.keep_meters_live(ui.ctx(), &meters.mix);
    }

    fn track_type_menu(&mut self, ui: &mut egui::Ui, t: &Track) {
        let mut chosen = None;
        ui.menu_button("Change Track Type to", |ui| {
            let mut pick = |ui: &mut egui::Ui, f: TrackFormat, text: String| {
                if ui.selectable_label(t.format == f, text).clicked() {
                    chosen = Some(f);
                    ui.close();
                }
            };
            for f in [TrackFormat::Mono, TrackFormat::Stereo] {
                pick(ui, f, f.title());
            }
            let groups: [(&str, &[TrackFormat]); 4] = [
                ("3.0", &[TrackFormat::Lrc, TrackFormat::Lcr]),
                (
                    "4.0",
                    &[TrackFormat::Lrcs, TrackFormat::Lcrs, TrackFormat::Quad],
                ),
                (
                    "5.x",
                    &[
                        TrackFormat::Five,
                        TrackFormat::FiveFilm,
                        TrackFormat::FiveOne,
                        TrackFormat::FiveOneFilm,
                    ],
                ),
                (
                    "7.x",
                    &[
                        TrackFormat::Seven,
                        TrackFormat::SevenFilm,
                        TrackFormat::SevenOne,
                        TrackFormat::SevenOneFilm,
                    ],
                ),
            ];
            for (group, formats) in groups {
                ui.menu_button(group, |ui| {
                    for &f in formats {
                        pick(ui, f, f.title());
                    }
                });
            }
            ui.menu_button("Adaptive", |ui| {
                for n in 1..=ADAPTIVE_MOST {
                    pick(ui, TrackFormat::Adaptive(n), n.to_string());
                }
            });
        });
        if let Some(f) = chosen.filter(|&f| f != t.format) {
            self.send("track.set", json!({ "track": t.id, "format": f }));
        }
    }

    fn audio_channel_menu(&mut self, ui: &mut egui::Ui, c: &Clip) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let (Some(a), Some(m)) = (c.audio.as_ref(), p.media(&c.media)) else {
            return;
        };
        let [ch] = m.info.heard(a)[..] else {
            return;
        };
        let current = m.info.embedded(a.stream, ch);
        let mut chosen = None;
        ui.menu_button("Audio Channel", |ui| {
            for n in 1..=m.info.embedded_count() {
                let text = format!("Embedded Channel {n}");
                if ui.selectable_label(n == current, text).clicked() {
                    chosen = Some(n);
                    ui.close();
                }
            }
        });
        if let Some(n) = chosen.filter(|&n| n != current) {
            self.send("clip.set", json!({ "clips": [c.id], "channel": n }));
        }
    }

    fn audio_header_menu(&mut self, ui: &mut egui::Ui, p: &Project, t: &Track) {
        if ui.button("Add Audio Track").clicked() {
            self.send("track.add", json!({ "kind": "audio" }));
            ui.close();
        }
        self.clear_automation_item(ui, t);
        self.audio_header_bus_menu(ui, p, t);
        self.track_type_menu(ui, t);
        let text = match t.clips.len() {
            0 => "Delete Track".to_string(),
            n => format!("Delete Track and Its {n} Clip(s)"),
        };
        if ui.button(text).clicked() {
            match (ops::last_of_kind(p, t), t.clips.is_empty()) {
                (true, _) => {}
                (false, false) => self.timeline.delete_track = Some(t.id.clone()),
                (false, true) => self.remove_track(&t.id),
            }
            ui.close();
        }
    }

    fn remove_track(&mut self, id: &str) {
        self.send("track.remove", json!({ "track": id, "force": true }));
        let locked = self
            .project()
            .and_then(|p| p.track(id))
            .is_some_and(|t| t.locked);
        if !locked {
            self.renumber_after(id);
        }
    }

    fn renumber_after(&mut self, removed: &str) {
        self.target = self.target.as_deref().and_then(|x| renumbered(x, removed));
        self.timeline.enlarged = self
            .timeline
            .enlarged
            .as_deref()
            .and_then(|x| renumbered(x, removed));
    }

    fn delete_track_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.timeline.delete_track.take() else {
            return;
        };
        let (mut open, mut delete, mut cancel) = (true, false, false);
        super::dialog::window(ctx, "Delete Track?", &mut open, |ui| {
            ui.label("The selection has active data.");
            super::dialog::footer(ui, |ui| {
                delete = super::dialog::main_button(ui, "Delete", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if delete {
            self.remove_track(&id);
        } else if open && !cancel {
            self.timeline.delete_track = Some(id);
        }
    }

    fn ctx_for<'a>(
        &'a self,
        p: &'a Project,
        upper: bool,
        layout: &'a Layout,
        snap: Option<&'a Snap>,
        selected: &'a [String],
    ) -> Ctx<'a> {
        Ctx {
            project: p,
            scale: if upper {
                layout.upper_scale
            } else {
                layout.lower_scale
            },
            rows: if upper { &layout.upper } else { &layout.lower },
            snap: snap.filter(|_| self.snapping()),
            safe_edit: self.timeline.options.safe_edit,
            alone: !self.linked_selection(),
            edit_page: self.effects_page.page == Page::Edit,
            ripple: self.trim_ripple(),
            selected,
        }
    }

    fn start_drag(&mut self, ui: &egui::Ui, p: &Project, upper: bool, layout: &Layout) {
        let Some(press) = ui.input(|i| i.pointer.press_origin()) else {
            return;
        };
        if !upper && press.x < layout.lower_ruler.left() {
            return;
        }
        let mods = ui.input(|i| i.modifiers);
        let (ruler, rows, scale) = if upper {
            (layout.upper_ruler, &layout.upper, layout.upper_scale)
        } else {
            (layout.lower_ruler, &layout.lower, layout.lower_scale)
        };
        let fixed = !upper && self.timeline.options.fixed_playhead;
        let playhead = self.drawn_playhead();
        let (track, what) = hit_rows(p, rows, &scale, press);
        let gesture = if ruler.expand2(vec2(0.0, 2.0)).contains(press) || track.is_none() && !upper
        {
            mark_grab(p, ruler, &scale, press, self.preview_mark(p).as_ref()).unwrap_or(
                Gesture::Scrub {
                    drag_content: fixed,
                    from: playhead as f64,
                },
            )
        } else if let Some(g) = self.cue_gesture(p, rows, &scale, press, upper, mods.command) {
            g
        } else if let Some(g) =
            self.elastic_on(p, rows, &scale, press, upper)
                .and_then(|(clip, on)| match on {
                    geometry::OnElastic::Key(at) => Some(Gesture::Elastic {
                        clip,
                        at,
                        slide: mods.command,
                    }),
                    geometry::OnElastic::Edge(at) => Some(Gesture::Elastic {
                        clip,
                        at,
                        slide: false,
                    }),
                    geometry::OnElastic::Close | geometry::OnElastic::Clip(_) => None,
                })
        {
            g
        } else if let Some((track, at, end, x, sound)) = rows.at(press.y).and_then(|r| {
            let t = p.track(&r.track)?;
            let (at, end) = geometry::fade_edge_at(p, t, &scale, &r.rect, press)?;
            let x = geometry::picture_transition(p, t, at)?;
            let sound = ops::sound_paired(p, x.from.as_deref(), x.to.as_deref());
            Some((r.track.clone(), at, end, x.clone(), sound))
        }) {
            if let Some(t) = TrackRef::of(&track) {
                self.select_transition(t, at);
            }
            Gesture::Fade {
                track,
                at,
                end,
                before: x.before,
                after: x.after,
                sound,
            }
        } else if let Some((clip, on)) = self.fade_on(p, rows, &scale, press, upper) {
            match on {
                geometry::OnFade::Length(falling) => Gesture::FadeLength { clip, falling },
                geometry::OnFade::Curve(falling) => Gesture::FadeCurve { clip, falling },
            }
        } else if let Some((clip, band, on)) = rows
            .at(press.y)
            .filter(|_| self.volume_shown())
            .and_then(|r| {
                let t = p.track(&r.track)?;
                geometry::volume_target(t, &scale, &r.rect, press, &self.timeline.keys)
            })
        {
            match on {
                geometry::OnVolume::Line if mods.alt => Gesture::NewKey { clip, across: None },
                geometry::OnVolume::Line => {
                    self.volume_gesture(p, clip, band, press, scale.frame(press.x))
                }
                geometry::OnVolume::Key(frame) => self.key_gesture(p, clip, frame),
                geometry::OnVolume::Handle(frame, out) => Gesture::KeyHandle { clip, frame, out },
            }
        } else if let Some(g) = self.edits_gesture(p, &what, mods.command) {
            g
        } else {
            let track = track.unwrap_or_else(|| MAIN.to_string());
            let tool = self.edit_tool();
            let ripple = match self.trim_ripple() {
                edits::Ripple::Setting if mods.alt && p.settings.ripple_on => edits::Ripple::Off,
                r => r,
            };
            let hit = self.tool_hit(rows, press, what);
            let open = matches!(hit, Hit::Empty | Hit::AudioEdit { .. });
            let gap = (tool == Some(EditTool::Trim) && !upper && open)
                .then(|| gap_grab(p, rows, &scale, press))
                .flatten();
            if let Some(g) = gap {
                self.start_gesture(g, press, upper);
                return;
            }
            match hit {
                Hit::Edge(clip, edge) => Gesture::Trim {
                    from: p
                        .clip(&clip)
                        .map_or(0, |c| if edge == Edge::Head { c.start } else { c.end() }),
                    ripple,
                    clip,
                    edge,
                },
                Hit::Roll { outgoing, .. } => Gesture::Roll {
                    from: p.clip(&outgoing).map_or(0, |c| c.end()),
                    outgoing,
                },
                Hit::Slip(clip) => Gesture::Slip {
                    clips: if self.snap.selection.clips.contains(&clip) {
                        self.snap.selection.clips.clone()
                    } else {
                        vec![clip]
                    },
                },
                Hit::AudioEdit { clip, edge } => Gesture::AudioRoll {
                    from: audio_edge(p, &clip, edge).unwrap_or(0),
                    clip,
                    edge,
                },
                Hit::Clip(_) if tool == Some(EditTool::Blade) => return,
                Hit::Clip(clip) if tool == Some(EditTool::Trim) => Gesture::Slide {
                    clips: if self.snap.selection.clips.contains(&clip) {
                        self.snap.selection.clips.clone()
                    } else {
                        vec![clip.clone()]
                    },
                    clip,
                },
                Hit::Clip(id) => {
                    let mut clips = if self.snap.selection.clips.contains(&id) {
                        self.snap.selection.clips.clone()
                    } else {
                        self.send("selection.set", json!({ "clips": [id], "cues": [] }));
                        vec![id]
                    };
                    clips.sort_by_key(|c| p.any_clip(c).map_or(0, |c| c.start));
                    let start = (clips.first().and_then(|c| p.any_clip(c))).map_or(0, |c| c.start);
                    let len = clips
                        .iter()
                        .filter_map(|c| p.any_clip(c))
                        .map(|c| c.duration)
                        .sum();
                    Gesture::Move {
                        clips,
                        from: track,
                        grab: scale.frame(press.x),
                        start,
                        len,
                    }
                }
                Hit::Empty if upper => Gesture::Scrub {
                    drag_content: false,
                    from: playhead as f64,
                },
                Hit::Empty => Gesture::Marquee {
                    additive: mods.command,
                    edits: tool == Some(EditTool::Trim),
                },
            }
        };
        self.start_gesture(gesture, press, upper);
    }

    fn start_gesture(&mut self, gesture: Gesture, press: Pos2, upper: bool) {
        if vidcut_av::debug() {
            eprintln!("[gesture] {gesture:?}");
        }
        self.show_timeline();
        self.timeline.snap_flipped = false;
        self.timeline.scrub_sent = None;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(gesture, press),
            upper,
            preview: Preview::default(),
        });
    }

    fn key_gesture(&self, p: &Project, clip: String, frame: i64) -> Gesture {
        let pressed = (clip.clone(), frame);
        let keys = if self.timeline.keys.contains(&pressed) {
            self.timeline
                .keys
                .iter()
                .filter(|(id, f)| {
                    p.find_clip(id).is_some_and(|(ti, ci)| {
                        let c = &p.tracks[ti].clips[ci];
                        !p.tracks[ti].locked
                            && c.audio
                                .as_ref()
                                .is_some_and(|a| a.gain_keys.iter().any(|k| k.frame == *f))
                    })
                })
                .cloned()
                .collect()
        } else {
            vec![pressed]
        };
        Gesture::Key {
            clip,
            frame,
            keys,
            across: None,
        }
    }

    fn volume_gesture(
        &self,
        p: &Project,
        clip: String,
        band: Rect,
        press: Pos2,
        at: f64,
    ) -> Gesture {
        let sounding = |id: &String| {
            p.find_clip(id).is_some_and(|(ti, ci)| {
                !p.tracks[ti].locked && p.tracks[ti].clips[ci].audio.is_some()
            })
        };
        let clips = if self.snap.selection.clips.contains(&clip) {
            self.snap
                .selection
                .clips
                .iter()
                .filter(|id| sounding(id))
                .cloned()
                .collect()
        } else {
            vec![clip.clone()]
        };
        let gain = p.clip(&clip).and_then(|c| c.gain_at(at)).unwrap_or(0.0);
        Gesture::Volume {
            clips,
            clip,
            level: geometry::volume_level(gain),
            last: press.y,
            span: geometry::volume_span(band),
            at,
        }
    }

    fn elastic_on(
        &self,
        p: &Project,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
        upper: bool,
    ) -> Option<(String, geometry::OnElastic)> {
        if upper || self.effects_page.page != Page::Audio {
            return None;
        }
        let r = rows.at(pos.y)?;
        let t = p.track(&r.track)?;
        geometry::elastic_target(t, scale, &r.rect, pos, self.elastic_clip(p))
    }

    pub(crate) fn elastic_clip(&self, p: &Project) -> Option<&str> {
        let (timeline, clip) = self.timeline.elastic_view.as_ref()?;
        (p.open_id() == Some(timeline.as_str())).then_some(clip.as_str())
    }

    fn view_elastic(&mut self, p: &Project, clip: Option<&str>) {
        self.timeline.elastic_view = p
            .open_id()
            .zip(clip)
            .map(|(t, c)| (t.to_string(), c.to_string()));
    }

    pub(crate) fn show_elastic(&mut self, clip: Option<String>) -> Result<(), String> {
        let p = self.project().ok_or("Open a project first")?;
        if let Some(id) = &clip {
            let c = p.clip(id).ok_or_else(|| format!("there is no clip {id}"))?;
            if !geometry::elastic(c) {
                return Err(format!("{id} has Elastic Wave off"));
            }
        }
        let open = p.open_id().map(str::to_string);
        self.timeline.elastic_view = open.zip(clip);
        Ok(())
    }

    fn clear_timing_dialog(&mut self, ctx: &egui::Context) {
        let Some(clips) = self.timeline.clear_timing.clone() else {
            return;
        };
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("clear-timing-points")).show(ctx, |ui| {
            ui.set_width(super::dialog::WIDTH);
            ui.heading("Clear Timing Points?");
            super::dialog::footer(ui, |ui| {
                if super::dialog::main_button(ui, "Clear", true) {
                    answer = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
        if super::workspace::escape_cancels(ctx, &modal) {
            answer = Some(false);
        }
        if let Some(clear) = answer {
            self.timeline.clear_timing = None;
            if clear {
                self.send("speed.clear", json!({ "clips": clips }));
            }
        }
    }

    fn fade_on(
        &self,
        p: &Project,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
        upper: bool,
    ) -> Option<(String, geometry::OnFade)> {
        if upper || !self.fades_shown() {
            return None;
        }
        let r = rows.at(pos.y)?;
        let t = p.track(&r.track)?;
        geometry::fade_target(t, scale, &r.rect, pos)
    }

    fn edits_gesture(&mut self, p: &Project, what: &Hit, command: bool) -> Option<Gesture> {
        let hit = hit_edit(p, what)?;
        let edits = self.timeline.selected_edits();
        if edits.len() < 2 {
            return None;
        }
        let Some(lead) = edits.iter().find(|e| e.same(&hit)).copied() else {
            self.timeline.set_edit(None);
            return None;
        };
        let alone = !self.linked_selection();
        let plan = edits::Plan::new(p, &edits, lead, alone);
        let clips = plan.map_or_else(|_| Vec::new(), |x| x.clips(p));
        let each = command && self.edit_tool() == Some(EditTool::Trim);
        Some(Gesture::Edits {
            edits,
            lead,
            clips,
            each,
        })
    }

    pub(super) fn run_empty_pane_drag(&mut self, ui: &egui::Ui) {
        let _ = self.run_non_timeline_drag(ui, true);
    }

    fn run_non_timeline_drag(&mut self, ui: &egui::Ui, clear_on_release: bool) -> bool {
        let Some(d) = self.timeline.drag.take() else {
            return true;
        };
        let bindings = self.snap.bindings.clone();
        let (pos, released, n, escape) = ui.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.any_released(),
                Fired::of(&bindings, i).pressed(Action::Snapping),
                i.key_pressed(Key::Escape),
            )
        });
        if escape {
            self.timeline.snap_flipped = false;
            if let Some(f) = self.timeline.scrub_sent.take() {
                self.seek(PlayerId::Timeline, f, false);
            }
            return true;
        }
        if n {
            self.timeline.snap_flipped = !self.timeline.snap_flipped;
        }
        let Some(pos) = pos else {
            if clear_on_release && released {
                self.timeline.snap_flipped = false;
            } else {
                self.timeline.drag = Some(d);
            }
            return true;
        };
        if let Gesture::Bin { path } = &d.drag.gesture {
            let path = path.clone();
            if released {
                if let Some(to) = self.bin_rename_to(&path, pos) {
                    self.send("bins.rename", json!({ "path": path, "to": to }));
                }
                self.timeline.snap_flipped = false;
            } else {
                self.timeline.drag = Some(d);
                repaint_in(ui.ctx(), HELD_FRAME);
            }
            return true;
        }
        if released
            && let Gesture::Media { media, .. } | Gesture::Subtitles { media, .. } = &d.drag.gesture
            && let Some(bin) = self.bin_target_at(pos)
        {
            let ids = if self.snap.selection.media.contains(media) {
                self.snap.selection.media.clone()
            } else {
                vec![media.clone()]
            };
            self.send("media.move", json!({ "media": ids, "bin": bin }));
            self.timeline.snap_flipped = false;
            return true;
        }
        if released
            && d.drag.from_source_clip
            && self.bins.area.is_some_and(|area| area.contains(pos))
            && let Gesture::Media { media, range, .. } = &d.drag.gesture
        {
            self.new_subclip = Some(NewSubclip::new(media, *range));
            self.timeline.snap_flipped = false;
            return true;
        }
        if clear_on_release {
            if released {
                self.timeline.snap_flipped = false;
            } else {
                self.timeline.drag = Some(d);
                repaint_in(ui.ctx(), HELD_FRAME);
            }
            return true;
        }
        self.timeline.drag = Some(d);
        false
    }

    fn run_drag(&mut self, ui: &egui::Ui, p: &Arc<Project>, layout: &Layout, now: Instant) {
        if self.run_non_timeline_drag(ui, false) {
            return;
        }
        let Some(mut d) = self.timeline.drag.take() else {
            return;
        };
        let (pos, released) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.any_released()));
        let Some(pos) = pos else {
            self.timeline.drag = Some(d);
            return;
        };
        if released
            && let Some(mut src) = crate::gui::edit_page::overlay_source(&d.drag.gesture)
            && let Some(clip) = self.take_drop(pos)
        {
            src["clip"] = json!(clip);
            self.send("take.add", src);
            self.timeline.snap_flipped = false;
            return;
        }
        if let Gesture::Move {
            clips,
            from,
            grab,
            start,
            len,
            ..
        } = &d.drag.gesture
            && self.cross_pane_drop_from_active(
                p,
                clips,
                from,
                ((*grab - *start as f64).max(0.0), *len),
                (pos, released),
            )
        {
            if released {
                self.timeline.snap_flipped = false;
                return;
            }
            d.preview = Preview::default();
            self.timeline.drag = Some(d);
            repaint_in(ui.ctx(), HELD_FRAME);
            return;
        }
        if let Some(item) = self.overlay_item(pos, &d.drag.gesture) {
            if released {
                self.overlay_drop(item, &d.drag.gesture);
                self.timeline.snap_flipped = false;
                return;
            }
            d.preview = Preview::default();
            self.timeline.drag = Some(d);
            repaint_in(ui.ctx(), HELD_FRAME);
            return;
        }
        if matches!(
            d.drag.gesture,
            Gesture::Media { .. }
                | Gesture::Compound { .. }
                | Gesture::Title { .. }
                | Gesture::Generator { .. }
                | Gesture::Adjustment { .. }
                | Gesture::Transition { .. }
                | Gesture::Effect { .. }
                | Gesture::AudioPlugin { .. }
                | Gesture::Look { .. }
                | Gesture::Subtitles { .. }
        ) {
            d.upper = layout.upper.area.expand(8.0).contains(pos);
        }
        let moving: Vec<String> = match &d.drag.gesture {
            Gesture::Move { clips, .. } => clips.clone(),
            Gesture::CueMove { cues, .. } => cues.clone(),
            Gesture::CueTrim { cue, .. } => vec![cue.clone()],
            _ => Vec::new(),
        };
        let scrubbing = matches!(d.drag.gesture, Gesture::Scrub { .. });
        let fixed = !d.upper && self.timeline.options.fixed_playhead;
        let playhead = (!fixed && !scrubbing).then_some(self.snap.timeline.position);
        let snap = Snap::new(p, playhead, &moving);
        let picked: Vec<String> = self
            .snap
            .selection
            .clips
            .iter()
            .chain(&self.snap.selection.cues)
            .cloned()
            .collect();
        d.drag.fine = ui.input(|i| i.modifiers.shift);
        d.drag.keys = ui.input(|i| i.modifiers);
        let (preview, request) = {
            let ctx = self.ctx_for(p, d.upper, layout, Some(&snap), &picked);
            let preview = d.drag.update(pos, now, &ctx);
            let request = if released {
                d.drag.finish(pos, now, &ctx)
            } else {
                None
            };
            (preview, request)
        };
        d.preview = preview;
        if let Some(f) = d.preview.seek
            && self.timeline.scrub_sent != Some(f)
        {
            self.timeline.scrub_sent = Some(f);
            self.seek(PlayerId::Timeline, f, !released);
        }
        if released {
            if let Some(r) = request {
                let method = r["method"].as_str().unwrap_or_default().to_string();
                let params = r["params"].clone();
                match (
                    method.as_str(),
                    params["transition"]["type"] == "smooth_cut",
                ) {
                    ("edit.dissolve", true) => self.send_asking("edit.dissolve", params),
                    ("edit.transition", true) => self.send_asking("edit.transition", params),
                    _ => self.send_drag(&method, params),
                }
                if (d.preview.gains.is_some()
                    || d.preview.fades.is_some()
                    || !d.preview.trims.is_empty())
                    && let Some(q) = drag_moved_with(&mut self.timeline.drag_cache, p, &d.preview)
                {
                    self.trim_sent_shared(q);
                }
                self.timeline.drag_cache = None;
                if let Some(g) = d.preview.gains.as_ref().filter(|g| !g.picked.is_empty()) {
                    self.timeline.keys.clone_from(&g.picked);
                }
            }
            if scrubbing && let Some(f) = self.timeline.scrub_sent.take() {
                self.seek(PlayerId::Timeline, f, false);
            }
            if matches!(d.drag.gesture, Gesture::Edits { .. }) {
                self.timeline.set_edit(None);
            }
            if let (Some(found), Gesture::Marquee { additive, .. }) =
                (d.preview.edits.clone(), &d.drag.gesture)
            {
                self.marquee_edits(found, *additive);
            }
            self.timeline.snap_flipped = false;
            return;
        }
        self.timeline.drag = Some(d);
        repaint_in(ui.ctx(), HELD_FRAME);
    }

    fn wheel(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        upper: bool,
        layout: &Layout,
        now: Instant,
    ) {
        if !resp.hovered() || self.timeline.drag.is_some() {
            return;
        }
        if !upper && self.height_wheel(ui, p, layout) {
            return;
        }
        let speed = ui.ctx().options(|o| o.input_options.scroll_zoom_speed);
        let (zoom, mut scroll, alt, command) = ui.input(|i| {
            let pinch: f32 = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Zoom(z) => Some(*z),
                    _ => None,
                })
                .product();
            (
                (pinch, i.zoom_delta()),
                i.smooth_scroll_delta,
                i.modifiers.alt && !i.modifiers.command,
                i.modifiers.command,
            )
        });
        let (pinch, all) = zoom;
        let zoom = match command {
            true => {
                scroll.x += (all / pinch).ln() / speed;
                pinch
            }
            false => all,
        };
        let zoom = match alt {
            true => zoom * (scroll.y / WHEEL_ZOOM_POINTS).exp(),
            false => zoom,
        };
        if !upper && zoom != 1.0 {
            let o = &mut self.timeline.options;
            o.ppf = (o.ppf * f64::from(zoom)).clamp(*ZOOM.start(), *ZOOM.end());
            o.save();
            return;
        }
        if scroll.x == 0.0 {
            return;
        }
        if !upper && !self.timeline.options.fixed_playhead {
            self.timeline.scroll =
                (self.timeline.scroll - f64::from(scroll.x) / layout.lower_scale.ppf).max(0.0);
            return;
        }
        let ppf = if upper {
            layout.upper_scale.ppf
        } else {
            layout.lower_scale.ppf
        };
        let from = self
            .timeline
            .swipe
            .map_or(self.drawn_playhead() as f64, |(f, _)| f);
        let to = swipe(from, scroll.x, ppf, !upper, p.end());
        if to.round() != from.round() {
            self.seek(PlayerId::Timeline, to.round() as i64, true);
        }
        self.timeline.swipe = Some((to, now));
    }

    fn end_swipe(&mut self, ctx: &egui::Context, now: Instant) {
        const QUIET: Duration = Duration::from_millis(300);
        let Some((frame, last)) = self.timeline.swipe else {
            return;
        };
        if now.duration_since(last) < QUIET {
            ctx.request_repaint_after(QUIET);
            return;
        }
        self.timeline.swipe = None;
        self.seek(PlayerId::Timeline, frame.round() as i64, false);
    }

    fn clicks(
        &mut self,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        p: &Project,
        upper: bool,
        layout: &Layout,
    ) {
        let (ruler, rows, scale) = if upper {
            (layout.upper_ruler, &layout.upper, layout.upper_scale)
        } else {
            (layout.lower_ruler, &layout.lower, layout.lower_scale)
        };
        let keys = self.timeline.keys.clone();
        let volume = self.volume_shown();
        let on_volume = |pos: Pos2| {
            rows.at(pos.y).filter(|_| volume).and_then(|r| {
                let t = p.track(&r.track)?;
                geometry::volume_target(t, &scale, &r.rect, pos, &keys)
                    .map(|(clip, _, on)| (clip, on))
            })
        };
        let key_hit = resp
            .interact_pointer_pos()
            .and_then(|pos| match on_volume(pos) {
                Some((clip, geometry::OnVolume::Key(f))) => Some((clip, f)),
                _ => None,
            });
        if resp.secondary_clicked() {
            self.timeline.ruler_menu = None;
            self.timeline.elastic_key = resp
                .interact_pointer_pos()
                .and_then(|pos| self.elastic_on(p, rows, &scale, pos, upper))
                .and_then(|(clip, on)| match on {
                    geometry::OnElastic::Key(at) => Some((clip, at)),
                    _ => None,
                });
        }
        if resp.secondary_clicked()
            && self.timeline.elastic_key.is_none()
            && let Some((clip, f)) = key_hit.clone()
        {
            if !self.timeline.keys.contains(&(clip.clone(), f)) {
                self.timeline.keys = vec![(clip.clone(), f)];
            }
            self.timeline.key_menu = Some((upper, clip, f));
            self.timeline.clip_menu = None;
            self.timeline.transition_menu = None;
            self.timeline.cue_menu = None;
        } else if resp.secondary_clicked()
            && let Some(pos) = resp.interact_pointer_pos()
            && ruler.expand2(vec2(0.0, 2.0)).contains(pos)
        {
            let marked = p.marks.mark_in.is_some() || p.marks.mark_out.is_some();
            self.timeline.ruler_menu = marked.then_some(upper);
            self.timeline.key_menu = None;
            self.timeline.clip_menu = None;
            self.timeline.transition_menu = None;
            self.timeline.cue_menu = None;
        } else if resp.secondary_clicked()
            && let Some(pos) = resp.interact_pointer_pos()
            && !self.cue_secondary(p, rows, &scale, pos, upper)
        {
            self.timeline.key_menu = None;
            self.timeline.cue_menu = None;
            let faded = rows.at(pos.y).and_then(|r| {
                let at = geometry::transition_at(p, p.track(&r.track)?, &scale, &r.rect, pos)?;
                Some((TrackRef::of(&r.track)?, at))
            });
            if let Some((track, at)) = faded {
                self.select_transition(track, at);
                self.timeline.transition_menu = Some(upper);
                self.timeline.clip_menu = None;
            } else {
                self.timeline.transition_menu = None;
                let id = match hit_rows(p, rows, &scale, pos).1 {
                    Hit::Clip(id) | Hit::Slip(id) | Hit::Edge(id, _) => Some(id),
                    _ => None,
                };
                if let Some(id) = &id
                    && !self.snap.selection.clips.contains(id)
                {
                    self.send("selection.set", json!({ "clips": [id], "cues": [] }));
                }
                self.timeline.clip_menu = id.map(|id| (upper, id));
            }
        }
        if self.timeline.ruler_menu == Some(upper)
            && resp.context_menu(|ui| self.ruler_menu(ui)).is_none()
        {
            self.timeline.ruler_menu = None;
        }
        if self.timeline.transition_menu == Some(upper)
            && resp.context_menu(|ui| self.transition_menu(ui)).is_none()
        {
            self.timeline.transition_menu = None;
        }
        if let Some((on_upper, clip, f)) = self.timeline.key_menu.clone()
            && on_upper == upper
            && resp
                .context_menu(|ui| self.key_menu(ui, p, &clip, f))
                .is_none()
        {
            self.timeline.key_menu = None;
        }
        if let Some((on_upper, id)) = self.timeline.clip_menu.clone()
            && on_upper == upper
        {
            let shown = p
                .clip(&id)
                .cloned()
                .and_then(|c| resp.context_menu(|ui| self.clip_menu(ui, &c)));
            if shown.is_none() {
                self.timeline.clip_menu = None;
            }
        }
        self.cue_menus(resp, p, upper);
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        let mods = ui.input(|i| i.modifiers);
        let on_ruler = ruler.expand2(vec2(0.0, 2.0)).contains(pos);
        if !on_ruler && self.cue_click(resp, p, (rows, &scale), pos, upper, mods) {
            return;
        }
        if !on_ruler
            && resp.clicked()
            && let Some((clip, l)) =
                geometry::speed_label_at(p, rows, &scale, pos).filter(|(_, l)| l.speed > 0.0)
        {
            self.timeline.section_list = Some(SectionSpeed {
                clip,
                at: l.at,
                percent: l.speed * 100.0,
                anchor: l.rect,
            });
            return;
        }
        if !on_ruler
            && resp.clicked()
            && let Some((clip, on)) = self.elastic_on(p, rows, &scale, pos, upper)
        {
            match on {
                geometry::OnElastic::Close => {
                    self.timeline.elastic_view = None;
                    return;
                }
                geometry::OnElastic::Clip(at) if mods.command => {
                    self.send(
                        "keyframes.add",
                        json!({ "clips": [clip], "param": "speed", "at": at }),
                    );
                    return;
                }
                _ => {}
            }
        }
        let what = hit_rows(p, rows, &scale, pos).1;
        let faded = rows
            .at(pos.y)
            .filter(|_| !on_ruler && !matches!(what, Hit::Roll { .. } | Hit::AudioEdit { .. }))
            .and_then(|r| {
                let at = geometry::transition_at(p, p.track(&r.track)?, &scale, &r.rect, pos)?;
                Some((TrackRef::of(&r.track)?, at))
            });
        if resp.double_clicked() || resp.triple_clicked() {
            let fade = self
                .fade_on(p, rows, &scale, pos, upper)
                .filter(|_| !on_ruler);
            if let Some((clip, on)) = fade {
                let (falling, set) = match on {
                    geometry::OnFade::Length(falling) => (falling, Value::Null),
                    geometry::OnFade::Curve(falling) => (
                        falling,
                        json!({ "x_level": USUAL_X_LEVEL, "x_point": USUAL_X_POINT }),
                    ),
                };
                let key = if falling { "fade_out" } else { "fade_in" };
                let faded = p
                    .clip(&clip)
                    .and_then(|c| c.audio.as_ref())
                    .is_some_and(|a| {
                        if falling {
                            a.fade_out.is_some()
                        } else {
                            a.fade_in.is_some()
                        }
                    });
                if faded {
                    self.send("clip.set", json!({ "clips": [clip], key: set }));
                }
            } else if on_ruler {
                if let Some(k) = p
                    .markers
                    .iter()
                    .find(|k| (scale.xf(k.at) - pos.x).abs() <= 5.0)
                {
                    self.open_marker(k.id.clone(), p);
                }
            } else if let Some((track, at)) = faded {
                self.select_transition(track, at);
                self.open_inspector();
            } else if let Hit::Clip(id) | Hit::Slip(id) = &what
                && p.clip(id).is_some_and(|c| c.title.is_some())
            {
                self.open_title(id);
            } else if let Hit::Roll { outgoing, .. } | Hit::Edge(outgoing, Edge::Tail) = &what
                && let Some(c) = p.clip(outgoing)
                && let Some(track) = TrackRef::of_clip(p, outgoing)
            {
                self.open_trim_editor(c.end(), track);
            } else if let Hit::Clip(id) | Hit::Slip(id) = &what
                && self.effects_page.page == Page::Edit
                && let Some(c) = p
                    .clip(id)
                    .filter(|c| c.takes.is_some() && c.speed.is_none())
                && let Some(row) = rows.at(pos.y)
                && on_badge(c, &row.rect, pos, scale.xf(c.start))
            {
                let c = c.clone();
                self.open_takes(&c);
            } else if let Hit::Clip(id) | Hit::Slip(id) = &what
                && self.effects_page.page == Page::Edit
                && ui.input(|i| i.modifiers.alt)
                && p.clip(id)
                    .is_some_and(|c| c.compound.is_some() || !c.is_generator())
            {
                self.send("viewer.match_frame", json!({ "clip": id }));
            } else if let Hit::Clip(id) | Hit::Slip(id) = &what
                && self.effects_page.page == Page::Edit
                && p.clip(id).is_some_and(|c| {
                    c.compound.is_none() && !c.is_generator() && p.pooled(&c.media).is_some()
                })
            {
                self.send("viewer.load", json!({ "clip": id }));
            }
            return;
        }
        if resp.clicked() {
            self.show_timeline();
            if on_ruler {
                let f = scale.under(pos.x).clamp(0, p.end());
                if upper || !self.timeline.options.fixed_playhead {
                    self.seek(PlayerId::Timeline, f, false);
                }
                return;
            }
            self.timeline.transition = None;
            if let Some((track, at)) = faded {
                self.select_transition(track, at);
                return;
            }
            match on_volume(pos) {
                Some((clip, geometry::OnVolume::Line)) if mods.alt => {
                    self.add_key(p, &clip, scale.under(pos.x));
                    return;
                }
                Some((clip, geometry::OnVolume::Key(f))) => {
                    self.click_key(p, clip, f, mods);
                    return;
                }
                Some((_, geometry::OnVolume::Handle(..))) => return,
                _ => self.timeline.keys.clear(),
            }
            if self.edit_tool() == Some(EditTool::Blade)
                && let Hit::Clip(id) | Hit::Slip(id) | Hit::Edge(id, _) = &what
            {
                if let Some(at) = blade_at(p, id, &scale, pos.x, self.blade_snap()) {
                    self.send("edit.split", json!({ "at": at, "clips": [id] }));
                }
                return;
            }
            match &what {
                Hit::Clip(id) | Hit::Slip(id) => self.click_clip(id, mods, p),
                Hit::Edge(..) | Hit::Roll { .. } | Hit::AudioEdit { .. } => {
                    if let Some(e) = hit_edit(p, &what) {
                        if !self.snap.selection.clips.is_empty() {
                            self.send("selection.set", json!({ "clips": [] }));
                        }
                        let held = self.timeline.selected_edits();
                        let kept =
                            !mods.shift && held.iter().any(|x| x.same(&e) && x.side == e.side);
                        if mods.command {
                            self.timeline.toggle_edit(e);
                        } else if !kept {
                            self.timeline.set_edit(Some(e));
                        }
                    }
                }
                Hit::Empty => {
                    if !mods.command {
                        self.timeline.set_edit(None);
                        self.send("selection.set", json!({ "clips": [], "cues": [] }));
                        if !upper {
                            self.timeline.gap = self.gap_under(p, rows, &scale, pos);
                        }
                    }
                    if upper {
                        self.seek(
                            PlayerId::Timeline,
                            scale.under(pos.x).clamp(0, p.end()),
                            false,
                        );
                    }
                }
            }
        }
    }

    fn add_key(&mut self, p: &Project, clip: &str, at: i64) {
        let Some(c) = p.clip(clip).filter(|c| c.sounds_at(at)) else {
            return;
        };
        self.send("keyframes.add", json!({ "clips": [clip], "at": at }));
        self.timeline.keys = vec![(clip.to_string(), c.content_at(at))];
    }

    fn click_key(&mut self, p: &Project, clip: String, frame: i64, mods: egui::Modifiers) {
        let key = (clip, frame);
        if mods.shift
            && !mods.command
            && let Some(from) = self.timeline.keys.last().filter(|a| a.0 == key.0).cloned()
        {
            let (lo, hi) = (from.1.min(frame), from.1.max(frame));
            let frames: Vec<i64> = p
                .clip(&key.0)
                .and_then(|c| c.audio.as_ref())
                .map(|a| a.gain_keys.iter().map(|k| k.frame).collect())
                .unwrap_or_default();
            for f in frames.into_iter().filter(|f| (lo..=hi).contains(f)) {
                let k = (key.0.clone(), f);
                if !self.timeline.keys.contains(&k) {
                    self.timeline.keys.push(k);
                }
            }
            self.timeline.keys.retain(|k| *k != from);
            self.timeline.keys.push(from);
            return;
        }
        let at = self.timeline.keys.iter().position(|k| *k == key);
        match at {
            Some(i) if mods.command => {
                self.timeline.keys.remove(i);
            }
            Some(_) if mods.shift => {}
            None if mods.command || mods.shift => self.timeline.keys.push(key),
            _ => self.timeline.keys = vec![key],
        }
    }

    fn line_keys(&self, p: &Project) -> Option<(String, Vec<i64>)> {
        let (last, _) = self.timeline.keys.last()?;
        self.chosen_keys(p).into_iter().find(|(id, _)| id == last)
    }

    pub(crate) fn copy_line_keys(&mut self, cut: bool) -> bool {
        let Some(p) = self.project_shared() else {
            return false;
        };
        let Some((clip, frames)) = self.line_keys(&p) else {
            return false;
        };
        let method = if cut {
            "keyframes.cut"
        } else {
            "keyframes.copy"
        };
        let keys = json!([{ "param": "volume", "frames": frames }]);
        self.send(method, json!({ "clip": clip, "keys": keys }));
        if cut {
            self.timeline.keys.retain(|(id, _)| *id != clip);
        }
        self.timeline.keys_copied = Some(clip);
        true
    }

    pub(crate) fn paste_line_keys(&mut self) -> bool {
        let Some(from) = self.timeline.keys_copied.clone() else {
            return false;
        };
        if self.snap.key_clipboard == 0 || !self.volume_shown() {
            return false;
        }
        let Some(p) = self.project_shared() else {
            return false;
        };
        let clip = match self.line_keys(&p) {
            Some((clip, _)) => clip,
            None if p.clip(&from).is_some() => from,
            None => return false,
        };
        self.send("keyframes.paste", json!({ "clips": [clip] }));
        true
    }

    fn chosen_keys(&self, p: &Project) -> Vec<(String, Vec<i64>)> {
        let mut out: Vec<(String, Vec<i64>)> = Vec::new();
        for (id, f) in self.timeline.keys.iter().filter(|_| self.volume_shown()) {
            let there = p
                .clip(id)
                .and_then(|c| c.audio.as_ref())
                .is_some_and(|a| a.gain_keys.iter().any(|k| k.frame == *f));
            if !there {
                continue;
            }
            match out.iter_mut().find(|(c, _)| c == id) {
                Some((_, v)) => v.push(*f),
                None => out.push((id.clone(), vec![*f])),
            }
        }
        out
    }

    pub(crate) fn send_each(&self, method: &str, commands: Vec<Value>) {
        match commands.as_slice() {
            [] => {}
            [only] => self.send(method, only.clone()),
            _ => {
                let commands: Vec<Value> = commands
                    .into_iter()
                    .map(|params| json!({ "method": method, "params": params }))
                    .collect();
                self.send("apply", json!({ "commands": commands }));
            }
        }
    }

    pub(crate) fn delete_keys(&mut self) -> bool {
        let Some(p) = self.project_shared() else {
            return false;
        };
        let chosen = self.chosen_keys(&p);
        self.timeline.keys.clear();
        if chosen.is_empty() {
            return false;
        }
        let commands = chosen
            .into_iter()
            .map(|(id, frames)| json!({ "clips": [id], "frames": frames }))
            .collect();
        self.send_each("keyframes.remove", commands);
        true
    }

    fn ruler_menu(&mut self, ui: &mut egui::Ui) {
        self.mark_split_menu(ui, None, self.snap.timeline.position);
        if ui.button("Convert In and Out to Compound Clip…").clicked() {
            let (fps, drop) = self.new_compound_rate();
            self.new_compound = Some(NewCompound::of_marks(fps, drop));
            ui.close();
        }
        if ui.button("Create Compound Clip…").clicked() {
            let (fps, drop) = self.new_compound_rate();
            self.new_compound = Some(NewCompound::in_pool(fps, drop));
            ui.close();
        }
    }

    fn key_menu(&mut self, ui: &mut egui::Ui, p: &Project, clip: &str, frame: i64) {
        let Some(keys) = p
            .clip(clip)
            .and_then(|c| c.audio.as_ref())
            .map(|a| a.gain_keys.clone())
        else {
            return;
        };
        let Some(i) = keys.iter().position(|k| k.frame == frame) else {
            return;
        };
        let current = vidcut_core::keyframes::ease_of(&keys, i);
        for e in vidcut_core::keyframes::eases(&keys, i) {
            let label = match e {
                Ease::Linear => "Linear",
                Ease::EaseIn => "Ease In",
                Ease::EaseOut => "Ease Out",
                Ease::EaseInOut => "Ease In and Out",
            };
            if ui.selectable_label(current == Some(e), label).clicked() {
                let commands = self
                    .chosen_keys(p)
                    .into_iter()
                    .map(|(id, frames)| json!({ "clips": [id], "frames": frames, "ease": e }))
                    .collect();
                self.send_each("keyframes.set", commands);
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Delete Keyframes").clicked() {
            self.delete_keys();
            ui.close();
        }
    }

    pub(super) fn step_keys(&mut self, dir: i64) {
        let Some(p) = self.shown_project() else {
            return;
        };
        let at = self.drawn_playhead();
        let times = self.grade_key_times().unwrap_or_else(|| {
            let mut times: Vec<i64> = (self.snap.selection.clips.iter())
                .filter(|_| self.volume_shown())
                .filter_map(|id| p.clip(id))
                .flat_map(|c| {
                    let keys = c.audio.as_ref().map_or(&[][..], |a| &a.gain_keys[..]);
                    keys.iter()
                        .map(|k| c.key_time(k.frame).round() as i64)
                        .filter(|t| (c.start..c.end()).contains(t))
                        .collect::<Vec<_>>()
                })
                .collect();
            times.sort_unstable();
            times.dedup();
            times
        });
        let to = if dir < 0 {
            times.iter().rev().find(|&&t| t < at)
        } else {
            times.iter().find(|&&t| t > at)
        };
        if let Some(&to) = to {
            self.show_timeline();
            self.seek(PlayerId::Timeline, to, false);
        }
    }

    fn gap_under(
        &self,
        p: &Project,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
    ) -> Option<(TrackRef, i64, i64)> {
        let r = rows.at(pos.y)?;
        let track = TrackRef::of(&r.track)?;
        if self.effects_page.page != Page::Edit && track != TrackRef::MAIN {
            return None;
        }
        let (a, b) = gap_at(p.track(&r.track)?, scale.under(pos.x))?;
        Some((track, a, b))
    }

    pub(crate) fn selected_gap(&self, p: &Project) -> Option<(TrackRef, i64, i64)> {
        let (track, a, b) = self.timeline.gap?;
        let sel = &self.snap.selection;
        let alone =
            sel.clips.is_empty() && sel.cues.is_empty() && self.timeline.lead_edit().is_none();
        let t = p.track(&track.id())?;
        (alone && gap_at(t, a) == Some((a, b))).then_some((track, a, b))
    }

    fn paint_gap(&self, painter: &egui::Painter, rows: &Rows, scale: &Scale, p: &Project) {
        let Some((track, a, b)) = self.selected_gap(p) else {
            return;
        };
        let Some(row) = rows.get(&track.id()) else {
            return;
        };
        let rect = Rect::from_x_y_ranges(scale.xf(a)..=scale.xf(b), row.rect.rect.y_range());
        match self.effects_page.page {
            Page::Edit => painter.rect_filled(rect, 0.0, Color32::from_white_alpha(40)),
            _ => painter.rect_stroke(
                rect.shrink(1.0),
                0.0,
                egui::Stroke::new(2.0, Color32::from_rgb(240, 70, 70)),
                egui::StrokeKind::Inside,
            ),
        };
    }

    pub(crate) fn delete_edit(&mut self, lift: bool, clears: bool) -> bool {
        let edits = self.timeline.selected_edits();
        if edits.is_empty() {
            return false;
        }
        let both: Vec<EditSel> = edits.into_iter().filter(|e| e.side == Side::Both).collect();
        if both.is_empty() && clears && !lift {
            self.timeline.edit = None;
            self.timeline.edits.clear();
        }
        let Some(p) = self.project_shared().filter(|_| !lift) else {
            return true;
        };
        let join = |q: &Project, e: &EditSel| {
            let t = q.track(&e.track.id())?;
            let clips = t
                .clips
                .iter()
                .filter(|c| c.end() == e.at || c.start == e.at);
            let clips: Vec<String> = clips.map(|c| c.id.clone()).collect();
            Some(json!({ "at": e.at, "clips": clips }))
        };
        let mut q = (*p).clone();
        let mut joins = Vec::new();
        for e in &both {
            let Some(params) = join(&q, e) else { continue };
            let clips: Vec<String> =
                serde_json::from_value(params["clips"].clone()).unwrap_or_default();
            if vidcut_core::ops::join(&mut q, Some(e.at), &clips).is_ok() {
                joins.push(params);
            }
        }
        if joins.is_empty() {
            joins.extend(both.last().and_then(|e| join(&p, e)));
        }
        self.send_each("edit.join", joins);
        true
    }

    pub(crate) fn delete_gap(&self, lift: bool) -> bool {
        let Some(p) = self.project() else {
            return false;
        };
        let Some((_, a, b)) = self.selected_gap(p) else {
            return false;
        };
        let edit = self.effects_page.page == Page::Edit;
        if lift || !(edit || p.settings.ripple_on) {
            return true;
        }
        match self.effects_page.page {
            Page::Edit => self.send(
                "edit.delete_range",
                json!({ "range": format!("{a}f..{b}f"), "across": true }),
            ),
            _ => self.send("edit.close_gap", json!({ "at": format!("{a}f") })),
        }
        true
    }

    fn click_clip(&mut self, id: &str, mods: egui::Modifiers, p: &Project) {
        self.timeline.gap = None;
        let mut sel = self.snap.selection.clips.clone();
        if mods.command {
            match sel.iter().position(|c| c == id) {
                Some(i) => {
                    sel.remove(i);
                }
                None => sel.push(id.to_string()),
            }
        } else if mods.shift
            && let Some(last) = sel.last().cloned()
            && let Some((ti, _)) = p.find_clip(id)
            && let Some(t) = p.tracks.get(ti)
        {
            let ids: Vec<&str> = t.clips.iter().map(|c| c.id.as_str()).collect();
            if let (Some(a), Some(b)) = (
                ids.iter().position(|c| *c == last),
                ids.iter().position(|c| *c == id),
            ) {
                sel = ids[a.min(b)..=a.max(b)]
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
            }
        } else if !sel.iter().any(|c| c == id) {
            sel = vec![id.to_string()];
        }
        self.timeline.set_edit(None);
        let params = if mods.command {
            json!({ "clips": sel })
        } else {
            json!({ "clips": sel, "cues": [] })
        };
        self.send("selection.set", params);
    }

    fn link_action(
        &self,
        p: &Project,
        clips: &[String],
    ) -> Option<(bool, &'static str, Vec<String>)> {
        let ids = if self.linked_selection() {
            ops::linked::with_ties(p, clips)
        } else {
            clips.to_vec()
        };
        let chosen: HashSet<&str> = ids.iter().map(String::as_str).collect();
        if chosen.len() < 2 {
            return None;
        }
        let first = ids.first()?;
        let tied = p.tied(first);
        let whole =
            tied.len() + 1 == chosen.len() && tied.iter().all(|o| chosen.contains(o.as_str()));
        Some(if whole {
            (true, "clip.unlink", ids)
        } else {
            (false, "clip.link", ids)
        })
    }

    fn clip_menu(&mut self, ui: &mut egui::Ui, c: &vidcut_core::model::Clip) {
        let clips = if self.snap.selection.clips.contains(&c.id) {
            self.snap.selection.clips.clone()
        } else {
            vec![c.id.clone()]
        };
        let sounding: Vec<String> = self
            .project()
            .map(|p| {
                vidcut_core::ops::linked::sounds(p, &clips)
                    .into_iter()
                    .filter(|id| p.clip(id).is_some_and(|x| x.audio.is_some()))
                    .collect()
            })
            .unwrap_or_default();
        let muted = self.project().and_then(|p| {
            let first = p.clip(sounding.first()?)?;
            first.audio.as_ref().map(|a| a.muted)
        });
        if c.title.is_some() && ui.button("Edit Title…").clicked() {
            self.open_title(&c.id);
            ui.close();
        }
        let subclip = self
            .project()
            .and_then(|p| p.media(&c.media))
            .is_some_and(|m| m.subclip.is_some());
        if subclip && ui.button("Edit Subclip…").clicked() {
            self.open_edit_subclip(&c.media);
            ui.close();
        }
        let bindings = self.snap.bindings.clone();
        let item = |ui: &mut egui::Ui, label: &str, method: &str, params: Value| {
            if ui.button(label).clicked() {
                self.send(method, params);
                ui.close();
            }
        };
        item(
            ui,
            &bindings.named(
                if c.enabled { "Disable" } else { "Enable" },
                Action::PictureOff,
            ),
            "clip.set",
            json!({ "clips": clips, "enabled": !c.enabled }),
        );
        if let Some(muted) = muted {
            item(
                ui,
                if muted { "Unmute" } else { "Mute" },
                "clip.set",
                json!({ "clips": sounding, "muted": !muted }),
            );
        }
        let current = self.project().and_then(|p| {
            let shown = clips
                .iter()
                .map(|id| p.clip(id).and_then(|c| p.clip_color(c)));
            theme::same_color(shown).map(str::to_string)
        });
        ui.menu_button("Clip Color", |ui| {
            if let Some(color) = theme::clip_color_menu(ui, current.as_deref()) {
                self.send("clip.set", json!({ "clips": clips, "color": color }));
                ui.close();
            }
        });
        ui.separator();
        item(
            ui,
            &bindings.named("Copy", Action::Copy),
            "edit.copy",
            json!({ "clips": clips }),
        );
        item(
            ui,
            &bindings.named("Cut", Action::Cut),
            "edit.cut",
            json!({ "clips": clips, "lift": self.effects_page.page == Page::Edit }),
        );
        let pasted = self.snap.copied_clip.is_some();
        let paste = bindings.named("Paste Attributes…", Action::PasteAttributes);
        let mut attributes = None;
        if ui.add_enabled(pasted, egui::Button::new(paste)).clicked() {
            attributes = Some(true);
            ui.close();
        }
        if ui.button("Remove Attributes…").clicked() {
            attributes = Some(false);
            ui.close();
        }
        item(
            ui,
            &bindings.named("Delete", Action::Delete),
            "edit.delete",
            json!({ "clips": clips, "lift": self.effects_page.page == Page::Edit }),
        );
        item(
            ui,
            &bindings.named("Lift", Action::Lift),
            "edit.delete",
            json!({ "clips": clips, "lift": true }),
        );
        let linkable = self
            .project()
            .filter(|_| self.effects_page.page != Page::Cut);
        let linking = linkable.and_then(|p| self.link_action(p, &clips));
        let fixes = linkable.and_then(|p| ops::linked::fixes(p, &c.id));
        if linking.is_some() || fixes.is_some() {
            ui.separator();
        }
        if let Some((mut linked, method, ids)) = linking {
            let label = bindings.named("Link Clips", Action::LinkClips);
            if ui.checkbox(&mut linked, label).clicked() {
                self.send(method, json!({ "clips": ids }));
                ui.close();
            }
        }
        if let Some(on) = fixes {
            let names = [
                ("Slip Into Place", "slip"),
                ("Move Into Place", "move"),
                ("Slip Others Into Place", "slip_others"),
                ("Move Others Into Place", "move_others"),
            ];
            for ((label, how), on) in names.into_iter().zip(on) {
                if ui.add_enabled(on, egui::Button::new(label)).clicked() {
                    let gap = self.effects_page.page == Page::Edit;
                    self.send(
                        "edit.resync",
                        json!({ "clip": c.id, "how": how, "gap": gap }),
                    );
                    ui.close();
                }
            }
        }
        if c.compound.is_some() {
            ui.separator();
            let cut_page = self.effects_page.page == Page::Cut;
            if !cut_page {
                item(
                    ui,
                    "Open in Timeline",
                    "compound.open",
                    json!({ "clip": c.id }),
                );
            }
            let decompose = egui::Button::new("Decompose in Place");
            if ui.add_enabled(!cut_page, decompose).clicked() {
                self.send("edit.decompose", json!({ "clips": [c.id] }));
                ui.close();
            }
            self.clip_angle_menu(ui, c);
        }
        let able = (self.project()).is_some_and(|p| vidcut_core::ops::takes::able(p, c).is_ok());
        if self.effects_page.page == Page::Edit && able {
            ui.separator();
            if ui.button("Take Selector").clicked() {
                self.open_takes(c);
                ui.close();
            }
            let more = c.takes.as_ref().is_some_and(|t| t.list.len() > 1);
            if more && ui.button("Finalize Take").clicked() {
                self.send("take.finalize", json!({ "clip": c.id }));
                ui.close();
            }
        }
        match attributes {
            Some(true) => self.open_paste_attributes(clips.clone()),
            Some(false) => self.open_remove_attributes(clips.clone()),
            None => {}
        }
        ui.separator();
        let nestable = self
            .project()
            .is_some_and(|p| !vidcut_core::ops::compound::nestable(p, &clips).is_empty());
        if ui
            .add_enabled(nestable, egui::Button::new("New Compound Clip…"))
            .clicked()
        {
            let (fps, drop) = self.new_compound_rate();
            self.new_compound = Some(NewCompound::new(clips.clone(), fps, drop));
            ui.close();
        }
        if vidcut_core::ops::picture::has_picture(c) {
            ui.separator();
            let at = self.snap.player(crate::live::PlayerId::Timeline).position;
            for (label, action, tool) in [
                ("Transform", Action::Transform, PictureTool::Transform),
                ("Crop", Action::Crop, PictureTool::Crop),
                (
                    "Dynamic Zoom",
                    Action::DynamicZoom,
                    PictureTool::DynamicZoom,
                ),
            ] {
                let label = match (action, self.effects_page.page) {
                    (Action::Transform, Page::Cut) => label.to_string(),
                    _ => bindings.named(label, action),
                };
                if ui.button(label).clicked() {
                    self.send("selection.set", json!({ "clips": [c.id] }));
                    if !(c.start..c.end()).contains(&at) {
                        self.send("player.seek", json!({ "at": c.start }));
                    }
                    let shown = crate::gui::placing::Overlay::Tool(tool);
                    self.timeline.picture_grab.show(shown);
                    ui.close();
                }
            }
            for (label, tool) in [
                ("Reset Transform", "transform"),
                ("Reset Crop", "crop"),
                ("Reset Dynamic Zoom", "dynamic_zoom"),
            ] {
                if ui.button(label).clicked() {
                    self.send("picture.clear", json!({ "clips": clips, "tool": tool }));
                    ui.close();
                }
            }
        }
        ui.separator();
        if ui
            .button(bindings.named("Change Clip Duration…", Action::ChangeDuration))
            .clicked()
        {
            self.timeline.duration_dialog = Some(String::new());
            ui.close();
        }
        let change_speed = bindings.named("Change Speed…", Action::ChangeSpeed);
        if c.generator.is_some() && !c.takes_speed() {
            ui.add_enabled(false, egui::Button::new(change_speed));
            ui.add_enabled(false, egui::Button::new("Add Speed Point"));
        } else if c.takes_speed() && ui.button(change_speed).clicked() {
            self.open_speed_dialog();
            ui.close();
        }
        if super::keyframe_editor::takes_speed(c) {
            let play = self.snap.timeline.position;
            let why = super::keyframe_editor::add_speed_key_why(&[c], play);
            let r = ui.add_enabled(why.is_none(), egui::Button::new("Add Speed Point"));
            let r = match why {
                Some(why) => r.on_disabled_hover_text(why),
                None => r,
            };
            if r.clicked() {
                self.send(
                    "keyframes.add",
                    json!({ "clips": [c.id], "param": "speed", "at": play }),
                );
                ui.close();
            }
        }
        if self.effects_page.page == Page::Audio && c.takes_speed() && !sounding.is_empty() {
            self.elastic_menu(ui, &sounding);
        }
        if let Some(first) = sounding.first() {
            let heard = self
                .project()
                .and_then(|p| super::isolation::heard(p, first))
                .flatten();
            let on = super::isolation::Isolate::Clips(sounding.clone());
            let label = bindings.named("Voice Isolation", Action::VoiceIsolation);
            if self.isolation_controls(ui, on, heard, &label) {
                ui.close();
            }
            ui.menu_button("Audio Operations", |ui| {
                if ui.button("Ripple Delete Silence…").clicked() {
                    self.open_silence(clips.clone());
                    ui.close();
                }
                if ui.button("Normalize Audio Levels…").clicked() {
                    self.open_normalize(sounding.clone());
                    ui.close();
                }
                ui.separator();
                for (label, action, fade) in [
                    ("Fade In to Playhead", Action::FadeInToPlayhead, "in"),
                    ("Fade Out to Playhead", Action::FadeOutToPlayhead, "out"),
                ] {
                    if ui.button(bindings.named(label, action)).clicked() {
                        self.send(
                            "clip.fade_to_playhead",
                            json!({ "clips": sounding, "fade": fade }),
                        );
                        ui.close();
                    }
                }
                if ui.button("Batch Fades…").clicked() {
                    self.open_batch_fades(sounding.clone());
                    ui.close();
                }
            });
        }
        if c.video && ui.button("Detect Scene Cuts").clicked() {
            self.send("edit.detect_scene_cuts", json!({ "clips": clips }));
            ui.close();
        }
        let media: Vec<String> = self.project().map_or(Vec::new(), |p| {
            clips
                .iter()
                .filter_map(|id| p.clip(id))
                .map(|c| c.media.clone())
                .collect()
        });
        self.alpha_mode_menu(ui, &media);
        self.render_cache_menu(ui, &clips);
        self.cached_effects_menu(ui, c);
        self.audio_channel_menu(ui, c);
    }

    fn elastic_menu(&mut self, ui: &mut egui::Ui, sounding: &[String]) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(first) = sounding.first() else {
            return;
        };
        let waves: Vec<ElasticWave> = sounding
            .iter()
            .filter_map(|id| p.clip(id)?.audio.as_ref().map(|a| a.elastic_wave))
            .collect();
        let current = waves
            .first()
            .copied()
            .filter(|w| waves.iter().all(|x| x == w));
        let shown = self
            .elastic_clip(&p)
            .is_some_and(|v| sounding.iter().any(|id| id == v));
        let keyed = sounding
            .iter()
            .filter_map(|id| p.clip(id))
            .any(|c| !geometry::elastic_keys(c).is_empty());
        let key = self
            .timeline
            .elastic_key
            .clone()
            .filter(|(clip, _)| sounding.contains(clip));
        ui.separator();
        ui.menu_button("Elastic Wave", |ui| {
            for w in ElasticWave::ALL {
                if ui.selectable_label(current == Some(w), w.title()).clicked() {
                    if current != Some(w) {
                        self.send("clip.set", json!({ "clips": sounding, "elastic_wave": w }));
                    }
                    if !w.is_off() {
                        self.view_elastic(&p, Some(first));
                    } else if shown {
                        self.timeline.elastic_view = None;
                    }
                    ui.close();
                }
            }
            if current.is_none_or(|w| w.is_off()) {
                return;
            }
            ui.separator();
            if ui.selectable_label(shown, "Elastic View").clicked() {
                self.view_elastic(&p, (!shown).then_some(first.as_str()));
                ui.close();
            }
            if ui
                .add_enabled(keyed, egui::Button::new("Clear Timing Points"))
                .clicked()
            {
                self.timeline.clear_timing = Some(sounding.to_vec());
                ui.close();
            }
            if ui
                .add_enabled(key.is_some(), egui::Button::new("Remove Speed Keyframe"))
                .clicked()
                && let Some((clip, at)) = &key
            {
                self.send(
                    "keyframes.remove",
                    json!({ "clips": [clip], "param": "speed", "at": [at] }),
                );
                ui.close();
            }
        });
    }

    fn render_cache_menu(&mut self, ui: &mut egui::Ui, clips: &[String]) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let pictured: Vec<&vidcut_core::model::Clip> = clips
            .iter()
            .filter_map(|id| p.clip(id))
            .filter(|c| c.video && !c.media.is_empty())
            .collect();
        let Some(first) = pictured.first() else {
            return;
        };
        let current = pictured
            .iter()
            .all(|c| c.render_cache == first.render_cache)
            .then_some(first.render_cache);
        let ids: Vec<&str> = pictured.iter().map(|c| c.id.as_str()).collect();
        ui.separator();
        ui.menu_button("Render Cache", |ui| {
            for v in [ClipCache::Auto, ClipCache::On, ClipCache::Off] {
                if ui.selectable_label(current == Some(v), v.title()).clicked() {
                    if current != Some(v) {
                        self.send("clip.set", json!({ "clips": ids, "render_cache": v }));
                    }
                    ui.close();
                }
            }
        });
    }

    fn cached_effects_menu(&mut self, ui: &mut egui::Ui, c: &vidcut_core::model::Clip) {
        let effects = c.picture.as_ref().map_or(&[][..], |x| &x.effects);
        if effects.is_empty() {
            return;
        }
        ui.menu_button("Render Cache Effects", |ui| {
            for (i, e) in effects.iter().enumerate() {
                let mut on = e.render_cache;
                if ui.checkbox(&mut on, e.kind().name()).changed() {
                    self.send(
                        "effects.set",
                        json!({ "clip": c.id, "effect": i, "render_cache": on }),
                    );
                    ui.close();
                }
            }
        });
    }

    fn drag_tooltip(&self, ui: &egui::Ui, pv: &Preview) {
        let Some(pos) = ui.input(|i| i.pointer.latest_pos()) else {
            return;
        };
        let (text, pos) = if let Some(g) = &pv.gains {
            (
                format!("{:+.1} dB", g.shown),
                pos2(pos.x, g.y.unwrap_or(pos.y)),
            )
        } else if let Some((delta, duration)) = pv.delta {
            let text = match duration {
                Some(d) => format!("{delta:+}  ({})", self.src_tc(d)),
                None => format!("{delta:+}"),
            };
            (text, pos)
        } else {
            return;
        };
        let text = if pv.blocked {
            format!("{text}  ⏱ keep dragging to overwrite")
        } else {
            text
        };
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("timeline-drag-tip"),
        ));
        let galley = painter.layout_no_wrap(text, FontId::monospace(11.0), Color32::WHITE);
        let at = pos + vec2(14.0, -24.0);
        painter.rect_filled(
            Rect::from_min_size(at - vec2(4.0, 2.0), galley.size() + vec2(8.0, 4.0)),
            3.0,
            Color32::from_black_alpha(200),
        );
        painter.galley(at, galley, Color32::WHITE);
    }

    pub(crate) fn start_bin_drag(&mut self, path: &str, press: Pos2) {
        if path.is_empty() {
            return;
        }
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(
                Gesture::Bin {
                    path: path.to_string(),
                },
                press,
            ),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_media_drag(
        &mut self,
        (media, range): (&str, (i64, i64)),
        rest: Vec<(String, (i64, i64))>,
        grab: usize,
        press: Pos2,
    ) {
        if range.1 <= range.0 {
            return;
        }
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(
                Gesture::Media {
                    media: media.to_string(),
                    range,
                    video_only: self.video_only,
                    audio_only: self.audio_only,
                    rest,
                    grab,
                },
                press,
            ),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_compound_drag(
        &mut self,
        (compound, nested): (&str, bool),
        name: &str,
        len: i64,
        press: Pos2,
    ) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(
                Gesture::Compound {
                    compound: compound.to_string(),
                    name: name.to_string(),
                    len,
                    nested,
                },
                press,
            ),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_subtitle_drag(&mut self, media: &str, press: Pos2) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(m) = p.media(media) else { return };
        let read = std::fs::read(&m.path)
            .map_err(|e| e.to_string())
            .and_then(|b| vidcut_core::subtitles::parse(&b, &m.path).map_err(|e| e.message));
        let read = match read {
            Ok((read, ..)) => read,
            Err(e) => {
                self.say(format!("{}: {e}", m.name));
                return;
            }
        };
        let first = read
            .cues
            .iter()
            .map(|c| c.start)
            .fold(f64::INFINITY, f64::min);
        let fps = p.fps().as_f64();
        let frame = |t: f64| ((t - first) * fps).round() as i64;
        let cues: Vec<(i64, i64)> = read
            .cues
            .iter()
            .map(|c| (frame(c.start), frame(c.end).max(frame(c.start) + 1)))
            .collect();
        if cues.is_empty() {
            return;
        }
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(
                Gesture::Subtitles {
                    media: media.to_string(),
                    cues,
                },
                press,
            ),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_title_drag(
        &mut self,
        p: &Project,
        template: crate::gui::title_browser::Template,
        press: Pos2,
    ) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(
                Gesture::Title {
                    template: Box::new(template),
                    len: vidcut_core::ops::titles::default_length(p),
                },
                press,
            ),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_generator_drag(
        &mut self,
        (kind, settings, label): (
            vidcut_core::model::GeneratorKind,
            vidcut_core::request::GeneratorSettings,
            String,
        ),
        len: i64,
        press: Pos2,
    ) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(
                Gesture::Generator {
                    kind,
                    settings,
                    label,
                    len,
                },
                press,
            ),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_adjustment_drag(&mut self, len: i64, press: Pos2) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(Gesture::Adjustment { len }, press),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_transition_drag(
        &mut self,
        (kind, label): (vidcut_core::model::PictureTransition, &'static str),
        press: Pos2,
    ) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(Gesture::Transition { kind, label }, press),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_effect_drag(
        &mut self,
        (kind, label): (vidcut_core::model::EffectType, &'static str),
        press: Pos2,
    ) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(Gesture::Effect { kind, label }, press),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_audio_plugin_drag(
        &mut self,
        format: vidcut_core::model::PluginFormat,
        id: String,
        label: String,
        press: Pos2,
    ) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(Gesture::AudioPlugin { format, id, label }, press),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_look_drag(&mut self, name: String, press: Pos2) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(Gesture::Look { name }, press),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn media_drag_overlay(&self, ctx: &egui::Context) {
        if let Some(text) = self.bin_drag_label()
            && let Some(pos) = ctx.input(|i| i.pointer.latest_pos())
        {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::unique("bin-drag"),
            ));
            let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), Color32::WHITE);
            let at = pos + vec2(12.0, 10.0);
            painter.rect_filled(
                Rect::from_min_size(at - vec2(4.0, 2.0), galley.size() + vec2(8.0, 4.0)),
                3.0,
                theme::colors().clip,
            );
            painter.galley(at, galley, Color32::WHITE);
            return;
        }
        let Some(d) = &self.timeline.drag else { return };
        let (name, range) = match &d.drag.gesture {
            Gesture::Media { media, range, .. } => (
                self.project()
                    .and_then(|p| p.media(media))
                    .map_or(media.clone(), |m| m.name.clone()),
                Some(*range),
            ),
            Gesture::Subtitles { media, cues } => (
                self.project()
                    .and_then(|p| p.media(media))
                    .map_or(media.clone(), |m| m.name.clone()),
                Some((0, cues.iter().map(|c| c.1).max().unwrap_or(0))),
            ),
            Gesture::Compound { name, len, .. } => (name.clone(), Some((0, *len))),
            Gesture::Title { template, len } => (template.label.clone(), Some((0, *len))),
            Gesture::Generator { label, len, .. } => (label.clone(), Some((0, *len))),
            Gesture::Adjustment { len } => (
                vidcut_core::model::Clip::ADJUSTMENT_CLIP.to_string(),
                Some((0, *len)),
            ),
            Gesture::Transition { label, kind } => (
                (*label).to_string(),
                Some((
                    0,
                    self.project()
                        .map_or(0, |p| vidcut_core::ops::default_transition_length(p, kind)),
                )),
            ),
            Gesture::Effect { label, .. } => ((*label).to_string(), None),
            Gesture::AudioPlugin { label, .. } => (label.clone(), None),
            Gesture::Look { name } => (name.clone(), None),
            _ => return,
        };
        let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) else {
            return;
        };
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("media-drag"),
        ));
        let name = crate::gui::pool::elide(&name, 30);
        let length = |n: i64| match &d.drag.gesture {
            Gesture::Media { media, .. } => self
                .project()
                .and_then(|p| Some(p.clip_timecode(p.media(media)?, n)))
                .unwrap_or_else(|| self.src_tc(n)),
            _ => self.src_tc(n),
        };
        let text = match range {
            Some((a, b)) => format!("{name}  {}", length(b - a)),
            None => name,
        };
        let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), Color32::WHITE);
        let at = pos + vec2(12.0, 10.0);
        painter.rect_filled(
            Rect::from_min_size(at - vec2(4.0, 2.0), galley.size() + vec2(8.0, 4.0)),
            3.0,
            theme::colors().clip,
        );
        painter.galley(at, galley, Color32::WHITE);
        if d.preview.request.is_none() && self.overlay_item(pos, &d.drag.gesture).is_none() {
            painter.text(
                at + vec2(0.0, 20.0),
                Align2::LEFT_TOP,
                match (&d.drag.gesture, range) {
                    (Gesture::Look { .. }, _) => "drop on a subtitle track header",
                    (_, Some(_)) => "drop on the timeline",
                    (_, None) => "drop on a clip",
                },
                FontId::proportional(10.0),
                theme::colors().text_dim,
            );
        }
    }

    pub(crate) fn timeline_keys(&mut self, fired: &Fired) {
        let Some(p) = self.project_shared() else {
            return;
        };
        if fired.pressed(Action::Snapping) && self.timeline.drag.is_none() {
            self.timeline.options.snapping = !self.timeline.options.snapping;
            self.timeline.options.save();
        }
        let cut = self.effects_page.page == Page::Cut;
        if fired.pressed(Action::LinkedSelection) && self.timeline.drag.is_none() && !cut {
            self.timeline.options.linked_selection = !self.timeline.options.linked_selection;
            self.timeline.options.save();
        }
        if fired.pressed(Action::LinkClips)
            && !cut
            && let Some((_, method, ids)) = self.link_action(&p, &self.snap.selection.clips)
        {
            self.send(method, json!({ "clips": ids }));
        }
        if fired.pressed(Action::NearestCut) {
            let now = self.snap.timeline.position;
            let at = all_edit_points(&p)
                .into_iter()
                .min_by_key(|&e| ((e - now).abs(), e))
                .unwrap_or(0);
            self.timeline
                .set_edit(Some(edit_at(&p, at).unwrap_or(EditSel {
                    at,
                    side: Side::Both,
                    track: TrackRef::MAIN,
                })));
            self.timeline.transition = None;
            self.send("player.seek", json!({ "at": at }));
        }
        if fired.pressed(Action::CutSide) {
            for e in self
                .timeline
                .edits
                .iter_mut()
                .chain(&mut self.timeline.edit)
            {
                e.side = match e.side {
                    Side::Both => Side::In,
                    Side::In => Side::Out,
                    Side::Out => Side::Both,
                    Side::Audio => Side::Audio,
                };
            }
        }
        if fired.pressed(Action::SelectNothing) {
            self.timeline.set_edit(None);
        }
        let fast = self.fast_nudge();
        let nudge = [
            (Action::TrimLeft, -1),
            (Action::TrimRight, 1),
            (Action::TrimMultiLeft, -fast),
            (Action::TrimMultiRight, fast),
        ]
        .into_iter()
        .find_map(|(action, by)| fired.pressed(action).then_some(by))
        .unwrap_or(0);
        if nudge != 0 && self.timeline.lead_edit().is_some() {
            if self
                .timeline
                .dynamic
                .as_ref()
                .is_some_and(tools::Dynamic::running)
            {
                self.dynamic_stop();
            }
            let all = self.timeline.selected_edits();
            self.trim_edits(&all, nudge);
        } else if nudge != 0 && self.nudge_automation(nudge) {
        } else if nudge != 0 && matches!(self.effects_page.page, Page::Cut | Page::Edit) {
            self.nudge_clips(nudge);
        }
        if self.effects_page.page == Page::Edit {
            if fired.pressed(Action::ExtendEdit) {
                self.extend_edit();
            }
            for (action, edge, ripple) in [
                (Action::TrimStart, "head", None),
                (Action::TrimEnd, "tail", None),
                (Action::RippleStart, "head", Some(true)),
                (Action::RippleEnd, "tail", Some(true)),
            ] {
                if fired.pressed(action) {
                    self.trim_start_end(edge, ripple);
                }
            }
        }
        if fired.pressed(Action::ChangeDuration) {
            if !self.snap.selection.clips.is_empty() {
                self.timeline.duration_dialog = Some(String::new());
            } else if self.selected_transition().is_some() {
                self.open_fade_dialog();
            }
        }
        if fired.pressed(Action::ChangeSpeed) && !self.snap.selection.clips.is_empty() {
            match self.effects_page.page {
                Page::Cut => {
                    self.timeline.picture_grab.row = true;
                    self.show_speed_tool();
                }
                _ => self.open_speed_dialog(),
            }
        }
        if fired.pressed(Action::DynamicTrim) {
            self.toggle_dynamic();
        }
        if self.timeline.silence.is_none() {
            if fired.pressed(Action::PreviousKeyframe) {
                self.step_keys(-1);
            }
            if fired.pressed(Action::NextKeyframe) {
                self.step_keys(1);
            }
        }
        self.silence_keys(fired);
    }

    fn trim_start_end(&self, edge: &str, ripple: Option<bool>) {
        let ripple = ripple.unwrap_or(self.edit_tool() == Some(EditTool::Trim));
        let at = self.snap.timeline.position;
        let params = json!({ "edge": edge, "at": at, "ripple": ripple, "across": true });
        self.send("edit.trim_to_playhead", params);
    }

    fn marquee_edits(&mut self, found: Vec<EditSel>, additive: bool) {
        if !additive {
            self.timeline.set_edit(None);
        }
        self.send("selection.set", json!({ "clips": [], "cues": [] }));
        let found = match self.shown_project() {
            Some(p) if self.linked_selection() => linked_edits(&p, found),
            _ => found,
        };
        for e in found {
            if !self.timeline.selected_edits().iter().any(|x| x.same(&e)) {
                self.timeline.toggle_edit(e);
            }
        }
        self.timeline.transition = None;
    }

    fn extend_edit(&mut self) {
        let Some(p) = self.shown_project() else {
            return;
        };
        let at = self.snap.timeline.position;
        let all = self.timeline.selected_edits();
        let Some(&lead) = all.last() else {
            if let [id] = self.snap.selection.clips.as_slice()
                && let Some(c) = p.clip(id)
                && c.start < at
                && at < c.end()
            {
                self.send("edit.slip", json!({ "clip": id, "by": at - c.start }));
            }
            return;
        };
        let ripple = self.trim_ripple();
        let alone = !self.linked_selection();
        let Ok(plan) = edits::Plan::new(&p, &all, lead, alone) else {
            return;
        };
        let trims: Vec<edits::Trim> = (plan.each(1).into_iter())
            .map(|(e, c, _)| (e, c, at - e.at))
            .collect();
        let Some(r) = self.extend_request(&p, &trims, ripple) else {
            return;
        };
        let method = r["method"].as_str().unwrap_or_default().to_string();
        let params = self.linked(&method, r["params"].clone());
        let tried = vidcut_core::request::Request::from_parts(&method, Some(params.clone()))
            .ok()
            .and_then(|q| vidcut_core::editor::trimmed(&p, &q, &crate::env::AvEnv::new()).ok());
        self.send(&method, params);
        let Some(q) = tried else {
            return;
        };
        let moved = edits::moved(&trims, &q);
        self.trim_sent(q);
        let place = |x: &EditSel| {
            moved
                .iter()
                .find(|(old, _)| old.same(x))
                .map_or(*x, |(_, new)| *new)
        };
        let tv = &mut self.timeline;
        tv.edit = tv.edit.map(|x| place(&x));
        tv.edits = tv.edits.iter().map(place).collect();
    }

    fn extend_request(
        &self,
        p: &Project,
        trims: &[edits::Trim],
        ripple: edits::Ripple,
    ) -> Option<Value> {
        let mut frames: Vec<i64> = trims.iter().map(|(e, ..)| e.at).collect();
        frames.sort_unstable();
        frames.dedup();
        if ripple != edits::Ripple::Across || frames.len() < 2 || trims.iter().any(|t| t.1.rolls())
        {
            return edits::request(trims, ripple);
        }
        let picks = |e: &EditSel| p.track(&e.track.id()).is_some_and(|t| t.auto_select);
        let lead = trims
            .iter()
            .min_by_key(|(e, ..)| (e.track.audio, !picks(e), e.track.n))?
            .0
            .at;
        let moving = trims.iter().filter(|(.., by)| *by != 0).cloned();
        let (group, rest): (Vec<edits::Trim>, Vec<edits::Trim>) =
            moving.partition(|(e, ..)| e.at == lead);
        let to = self.snap.timeline.position;
        let commands: Vec<Value> = edits::request(&group, ripple)
            .into_iter()
            .chain(rest.iter().map(|(_, c, _)| {
                let edge = if matches!(c, edits::Cut::Head(_)) {
                    "head"
                } else {
                    "tail"
                };
                let params = json!({ "clip": c.clip(), "edge": edge, "to": to, "ripple": false });
                json!({ "method": "edit.trim", "params": params })
            }))
            .collect();
        Some(json!({
            "method": "apply",
            "params": { "commands": commands, "label": "Extend Edit" },
        }))
    }

    fn nudge_clips(&self, by: i64) {
        let clips = &self.snap.selection.clips;
        if clips.is_empty() {
            return;
        }
        let attached = self.effects_page.page == Page::Cut;
        self.send(
            "edit.nudge",
            json!({ "clips": clips, "by": by, "attached": attached }),
        );
    }

    pub(crate) fn nudge_edit(&mut self, side: Side, by: i64) {
        if let Some(e) = self.timeline.edit {
            self.trim_edits(&[EditSel { side, ..e }], by);
        }
    }

    pub(crate) fn nudge_edits(&mut self, by: i64) {
        let all = self.timeline.selected_edits();
        self.trim_edits(&all, by);
    }

    fn trim_edits(&mut self, all: &[EditSel], by: i64) {
        let (Some(&lead), Some(p)) = (all.last(), self.shown_project()) else {
            return;
        };
        let ripple = self.trim_ripple();
        let alone = !self.linked_selection();
        let Ok(plan) = edits::Plan::new(&p, all, lead, alone) else {
            return;
        };
        let trims = plan.each(by);
        let Some(r) = edits::request(&trims, ripple) else {
            return;
        };
        let tried = edits::applied(&p, &trims, alone, ripple);
        self.send(
            r["method"].as_str().unwrap_or_default(),
            r["params"].clone(),
        );
        let Ok(q) = tried else {
            return;
        };
        let moved = edits::moved(&trims, &q);
        self.trim_sent(q);
        let place = |x: &EditSel| {
            moved
                .iter()
                .find(|(old, _)| old.same(x))
                .map_or(*x, |(_, new)| *new)
        };
        let tv = &mut self.timeline;
        let carried = tv.edit.filter(|m| tv.transition == Some((m.track, m.at)));
        tv.edit = tv.edit.map(|x| place(&x));
        tv.edits = tv.edits.iter().map(place).collect();
        if let (Some(_), Some(m)) = (carried, tv.edit) {
            tv.transition = Some((m.track, m.at));
        }
    }

    pub(crate) fn open_marker(&mut self, id: String, p: &Project) {
        if let Some(k) = p.marker(&id) {
            self.timeline.marker_dialog = Some(MarkerDialog {
                id,
                name: k.name.clone(),
                note: k.note.clone(),
                keywords: k.keywords.join(", "),
                color: k.color.clone(),
            });
        }
    }

    fn marker_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.timeline.marker_dialog.take() else {
            return;
        };
        let mut open = true;
        let mut done = false;
        let field = marker_field();
        let width = super::dialog::form_width(field + RING);
        super::dialog::window_of(ctx, "Marker", &mut open, width, |ui| {
            super::dialog::form(ui, "marker-form", |ui| {
                super::dialog::row(ui, "Name", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(field));
                });
                super::dialog::tall_row(ui, "Notes", |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut d.note)
                            .desired_rows(3)
                            .desired_width(field),
                    );
                });
                super::dialog::row(ui, "Keywords", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.keywords).desired_width(field));
                });
                super::dialog::tall_row(ui, "Color", |ui| marker_colors(ui, &mut d.color));
            });
            super::dialog::footer(ui, |ui| {
                if super::dialog::main_button(ui, "Done", true) {
                    let keywords: Vec<String> = d
                        .keywords
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    self.send(
                        "markers.set",
                        json!({
                            "marker": d.id,
                            "name": d.name,
                            "note": d.note,
                            "keywords": keywords,
                            "color": d.color,
                        }),
                    );
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
                if ui.button("Remove Marker").clicked() {
                    self.send("markers.remove", json!({ "marker": d.id }));
                    done = true;
                }
            });
        });
        if open && !done {
            self.timeline.marker_dialog = Some(d);
        }
    }

    fn duration_window(&mut self, ctx: &egui::Context) {
        let Some(mut text) = self.timeline.duration_dialog.take() else {
            return;
        };
        let clips = self.snap.selection.clips.clone();
        let mut open = !clips.is_empty();
        let mut done = false;
        let mut extend = self.timeline.options.extend_beyond;
        let tool = self.edit_tool();
        super::dialog::window(ctx, "Change Clip Duration", &mut open, |ui| {
            let set = |d: Value, extend: bool| {
                let mut params = json!({ "clips": clips, "duration": d, "extend": extend });
                if let Some(tool) = tool {
                    params["ripple"] = json!(tool == EditTool::Trim);
                }
                self.send("edit.change_duration", params);
            };
            let typed =
                crate::gui::viewer::timecode_input(&text, "", self.dropped(), self.frame_digits());
            let mut enter = false;
            super::dialog::form(ui, "duration-form", |ui| {
                super::dialog::row(ui, "Clips", |ui| ui.label(clips.len().to_string()));
                super::dialog::row(ui, "Duration", |ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut text)
                            .hint_text("90f, 3s or a timecode")
                            .desired_width(200.0),
                    );
                    r.request_focus();
                    enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                });
                super::dialog::row(ui, "Or", |ui| {
                    for s in [1, 5, 15] {
                        if ui.button(format!("{s} s")).clicked() {
                            set(json!(format!("{s}s")), extend);
                            done = true;
                        }
                    }
                    if ui.button("To the End").clicked() {
                        set(json!("end"), extend);
                        done = true;
                    }
                });
                super::dialog::row(ui, "", |ui| {
                    ui.checkbox(&mut extend, "Extend Beyond Clip Length");
                });
            });
            super::dialog::footer(ui, |ui| {
                let change = super::dialog::main_button(ui, "Change", typed.is_some());
                if (change || enter)
                    && let Some(spec) = &typed
                {
                    set(json!(spec), extend);
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
                if typed.is_none() && !text.trim().is_empty() {
                    super::dialog::why(ui, "not a duration");
                }
            });
        });
        if extend != self.timeline.options.extend_beyond {
            self.timeline.options.extend_beyond = extend;
            self.timeline.options.save();
        }
        if open && !done {
            self.timeline.duration_dialog = Some(text);
        }
    }

    fn open_speed_dialog(&mut self) {
        let Some(p) = self.project() else {
            return;
        };
        let speed: f64 = self
            .snap
            .selection
            .clips
            .first()
            .and_then(|id| p.clip(id))
            .map_or(1.0, |c| c.speed_at(c.start));
        let retime = self
            .pictured(&self.snap.selection.clips)
            .first()
            .and_then(|id| p.clip(id))
            .map_or(ClipRetime::Project, |c| c.retime);
        let ripple = match self.effects_page.page {
            Page::Edit => self.timeline.speed_ripple,
            _ => p.settings.ripple_on,
        };
        self.timeline.speed_dialog = Some(SpeedDialog {
            retime,
            ..SpeedDialog::of(speed, ripple)
        });
    }

    fn section_list(&mut self, ui: &egui::Ui) {
        let Some(s) = self.timeline.section_list.clone() else {
            return;
        };
        let mut open = true;
        let mut chosen = None;
        egui::Popup::new(
            egui::Id::unique("section-speeds"),
            ui.ctx().clone(),
            s.anchor,
            ui.layer_id(),
        )
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .open_bool(&mut open)
        .show(|ui| {
            for percent in [20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 100.0] {
                if ui.button(format!("{percent}%")).clicked() {
                    chosen = Some(Some(percent));
                }
            }
            ui.separator();
            if ui.button("Set…").clicked() {
                chosen = Some(None);
            }
        });
        match chosen {
            Some(Some(percent)) => self.set_section(&s, percent),
            Some(None) => self.timeline.section_dialog = Some(s),
            None => {}
        }
        if !open || chosen.is_some() {
            self.timeline.section_list = None;
        }
    }

    fn set_section(&mut self, s: &SectionSpeed, percent: f64) {
        let mut params = json!({ "clips": [s.clip], "at": s.at, "speed": percent / 100.0 });
        self.retime_fit(&mut params);
        self.send_asking("speed.set", params);
    }

    pub(crate) fn retime_fit(&self, params: &mut Value) {
        match self.edit_tool() {
            Some(EditTool::Trim) => params["ripple"] = json!(true),
            Some(_) => params["overwrite"] = json!(true),
            None => {}
        }
    }

    fn section_window(&mut self, ctx: &egui::Context) {
        let Some(mut s) = self.timeline.section_dialog.take() else {
            return;
        };
        let asking = self.asked;
        let mut open = true;
        let mut done = false;
        super::dialog::window(ctx, "Set Speed Change", &mut open, |ui| {
            super::dialog::form(ui, "section-speed-form", |ui| {
                super::dialog::row(ui, "Speed", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut s.percent)
                            .range(SpeedDialog::PERCENT)
                            .speed(1.0)
                            .suffix(" %"),
                    )
                });
            });
            super::dialog::footer(ui, |ui| {
                let set = super::dialog::main_button(ui, "Set", true)
                    || (!asking && ui.input(|i| i.key_pressed(Key::Enter)));
                if set {
                    self.set_section(&s, s.percent);
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
            });
        });
        if open && !done {
            self.timeline.section_dialog = Some(s);
        }
    }

    fn pictured(&self, clips: &[String]) -> Vec<String> {
        let Some(p) = self.project() else {
            return Vec::new();
        };
        clips
            .iter()
            .filter(|id| p.clip(id).is_some_and(|c| c.video && !c.media.is_empty()))
            .cloned()
            .collect()
    }

    fn speed_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.timeline.speed_dialog.take() else {
            return;
        };
        let asking = self.asked;
        let clips = self.snap.selection.clips.clone();
        let pictured = self.pictured(&clips);
        let mut open = !clips.is_empty();
        let mut done = false;
        super::dialog::window(ctx, "Change Clip Speed", &mut open, |ui| {
            super::dialog::form(ui, "speed-form", |ui| {
                super::dialog::row(ui, "Clips", |ui| ui.label(clips.len().to_string()));
                super::dialog::row(ui, "Speed", |ui| {
                    ui.add_enabled(
                        !d.freeze,
                        egui::DragValue::new(&mut d.percent)
                            .range(SpeedDialog::PERCENT)
                            .speed(1.0)
                            .suffix(" %"),
                    );
                    ui.add_enabled(!d.freeze, egui::Checkbox::new(&mut d.reverse, "Reverse"));
                    if d.freeze {
                        super::dialog::why(ui, "a freeze frame holds one picture");
                    }
                });
                super::dialog::row(ui, "Freeze Frame", |ui| ui.checkbox(&mut d.freeze, ""));
                if !pictured.is_empty() {
                    let project = self.project().and_then(|p| {
                        let c = p.clip(&pictured[0])?;
                        let m = p.media(&c.media)?;
                        let chosen = ClipRetime::Project;
                        Some(vidcut_core::render::retime_at(
                            chosen,
                            d.speed(),
                            m,
                            &p.settings,
                        ))
                    });
                    let project = project.unwrap_or(vidcut_core::model::Retime::Nearest);
                    let text = |r| super::retime_process::clip_text(r, project);
                    super::dialog::row(ui, "Retime Process", |ui| {
                        ui.add_enabled_ui(!d.freeze, |ui| {
                            egui::ComboBox::from_id_salt("speed-retime")
                                .selected_text(text(d.retime))
                                .show_ui(ui, |ui| {
                                    for r in super::retime_process::PROCESSES {
                                        ui.selectable_value(&mut d.retime, r, text(r));
                                    }
                                });
                        });
                    });
                }
                super::dialog::row(ui, "Keyframes", |ui| {
                    ui.add_enabled_ui(!d.freeze, |ui| {
                        super::dialog::switch(ui, |ui| {
                            ui.selectable_value(&mut d.stretch, false, "Maintain Timing");
                            ui.selectable_value(&mut d.stretch, true, "Stretch to Fit");
                        });
                    });
                });
                super::dialog::row(ui, "Ripple Timeline", |ui| ui.checkbox(&mut d.ripple, ""));
            });
            super::dialog::footer(ui, |ui| {
                let change = super::dialog::main_button(ui, "Change", true)
                    || (!asking && ui.input(|i| i.key_pressed(Key::Enter)));
                if change {
                    if self.effects_page.page == Page::Edit {
                        self.timeline.speed_ripple = d.ripple;
                    }
                    let retimed: Vec<String> = self.project().map_or(Vec::new(), |p| {
                        pictured
                            .iter()
                            .filter(|id| p.clip(id).is_some_and(|c| c.retime != d.retime))
                            .cloned()
                            .collect()
                    });
                    if d.freeze || retimed.is_empty() {
                        self.send_asking("edit.change_speed", d.params(&clips));
                    } else {
                        let set = json!({ "clips": retimed, "retime": d.retime });
                        let commands = json!([
                            { "method": "edit.change_speed", "params": d.params(&clips) },
                            { "method": "clip.set", "params": set },
                        ]);
                        self.send_asking("apply", json!({ "commands": commands }));
                    }
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
            });
        });
        if open && !done {
            self.timeline.speed_dialog = Some(d);
        }
    }

    pub(crate) fn open_trim_editor(&mut self, at: i64, track: TrackRef) {
        self.timeline.set_edit(Some(EditSel {
            at,
            side: Side::Both,
            track,
        }));
        self.timeline.trim_open = true;
        self.timeline.transition = None;
        self.show_timeline();
    }

    fn paint_edit_selection(
        &self,
        ctx: &egui::Context,
        painter: &egui::Painter,
        rows: &Rows,
        scale: &Scale,
        (p, drawn): (&Project, &Project),
        reach: f32,
    ) {
        let edits = self.timeline.selected_edits();
        if edits.is_empty() {
            return;
        }
        let stopped = self.dynamic_stopped().is_some();
        let glow = paint::pulse(ctx.input(|i| i.time));
        for e in edits {
            let at = edits::Cut::of(p, &e)
                .and_then(|c| c.at(drawn))
                .unwrap_or(e.at);
            self.paint_edit(painter, rows, scale, drawn, (e, at), (stopped, glow, reach));
        }
        repaint_in(ctx, paint::PULSE_STEP);
    }

    fn paint_edit(
        &self,
        painter: &egui::Painter,
        rows: &Rows,
        scale: &Scale,
        p: &Project,
        (e, at): (EditSel, i64),
        (stopped, glow, reach): (bool, f32, f32),
    ) {
        let Some(row) = rows.get(&e.track.id()) else {
            return;
        };
        let x = scale.xf(at);
        let y = if e.side == Side::Audio {
            egui::Rangef::new(row.rect.audio_top, row.rect.rect.bottom())
        } else {
            row.rect.rect.y_range()
        };
        let (out_ok, in_ok) = match (e.side, p.track(&e.track.id())) {
            (Side::Audio, _) | (_, None) => (true, true),
            (_, Some(t)) => ops::filmstrip::extends(p, t, at),
        };
        let tint = |ok: bool| match stopped || !ok {
            true => Color32::from_rgb(240, 70, 70),
            false => Color32::from_rgb(60, 230, 60),
        };
        let span = |a: f32, b: f32| a.min(b)..=a.max(b);
        let shade = |side: f32, color: Color32| {
            let steps = reach.round().max(1.0) as usize;
            for i in 0..steps {
                let fade = 1.0 - i as f32 / steps as f32;
                let a = x + side * (2.0 + i as f32);
                painter.rect_filled(
                    Rect::from_x_y_ranges(span(a, a + side), y),
                    0.0,
                    color.gamma_multiply(EDGE_GLOW * glow * fade),
                );
            }
        };
        let k = (reach / 12.0).clamp(0.5, 1.0);
        let (bar, serif, thick) = (3.0 * k, 9.5 * k, 3.0 * k);
        let bracket = |side: f32| {
            let near = x + side * 0.5;
            let inner = |len: f32| span(near, near + side * len);
            let outer = |len: f32| span(near - side, near + side * (len + 1.0));
            let top = |grow: f32| y.min..=y.min + thick + grow;
            let bottom = |grow: f32| y.max - thick - grow..=y.max;
            [
                (
                    Rect::from_x_y_ranges(inner(bar), y),
                    Rect::from_x_y_ranges(outer(bar), y),
                ),
                (
                    Rect::from_x_y_ranges(inner(serif), top(0.0)),
                    Rect::from_x_y_ranges(outer(serif), top(1.0)),
                ),
                (
                    Rect::from_x_y_ranges(inner(serif), bottom(0.0)),
                    Rect::from_x_y_ranges(outer(serif), bottom(1.0)),
                ),
            ]
        };
        let (out_side, in_side) = match e.side {
            Side::Out => (true, false),
            Side::In => (false, true),
            Side::Both | Side::Audio => (true, true),
        };
        let sides: Vec<(f32, Color32)> = [(out_side, -1.0, out_ok), (in_side, 1.0, in_ok)]
            .into_iter()
            .filter(|(on, ..)| *on)
            .map(|(_, side, ok)| (side, tint(ok)))
            .collect();
        for &(side, color) in &sides {
            shade(side, color);
        }
        for &(side, _) in &sides {
            for (_, outline) in bracket(side) {
                painter.rect_filled(outline, 0.0, Color32::from_black_alpha(150));
            }
        }
        for &(side, color) in &sides {
            for (fill, _) in bracket(side) {
                painter.rect_filled(fill, 0.0, color);
            }
        }
    }

    pub(crate) fn select_transition(&mut self, track: TrackRef, at: i64) {
        self.open_trim_editor(at, track);
        self.timeline.transition = Some((track, at));
        if !self.snap.selection.clips.is_empty() {
            self.send("selection.set", json!({ "clips": [] }));
        }
    }

    pub(crate) fn trim_transition(
        &self,
        p: &Project,
        e: EditSel,
    ) -> Option<vidcut_core::model::Transition> {
        geometry::picture_transition(p, p.track(&e.track.id())?, e.at).cloned()
    }

    fn cut_media(&self, p: &Project, moved: Option<i64>) -> (bool, bool) {
        let Some(e) = self.timeline.edit else {
            return (true, true);
        };
        match (e.side, p.track(&e.track.id())) {
            (Side::Audio, _) | (_, None) => (true, true),
            (_, Some(t)) => ops::filmstrip::extends(p, t, moved.unwrap_or(e.at)),
        }
    }

    pub fn drawn_cut_media(&mut self) -> Option<(bool, bool)> {
        self.timeline.edit?;
        let p = self.shown_project()?;
        Some(match self.trim_drawn(&p) {
            Some((q, at)) => self.cut_media(&q, Some(at)),
            None => self.cut_media(&p, None),
        })
    }

    pub(crate) fn drawn_playhead(&self) -> i64 {
        let position = self.snap.timeline.position;
        self.timeline
            .landing
            .and_then(|(at, since, from)| tools::landing(at, since.elapsed(), from, position))
            .unwrap_or(position)
    }

    pub(crate) fn glided_playhead(&self, at: i64) -> f64 {
        let s = &self.snap.timeline;
        match s.glide {
            Some(g) if s.playing && at == s.position => {
                let ahead = g.fraction + g.at.elapsed().as_secs_f64() * g.rate;
                at as f64 + ahead.clamp(0.0, 1.0)
            }
            _ => at as f64,
        }
    }

    fn glide_repaint(&self, ctx: &egui::Context, ppf: f64) {
        let s = &self.snap.timeline;
        let Some(g) = s.glide.filter(|_| s.playing) else {
            return;
        };
        let shown = ctx.input(|i| {
            let v = i.viewport();
            v.minimized != Some(true) && v.occluded != Some(true)
        });
        let pixels_per_second = ppf * g.rate.abs() * f64::from(ctx.pixels_per_point());
        if shown && pixels_per_second > 0.0 {
            ctx.request_repaint_after(Duration::from_secs_f64(1.0 / pixels_per_second));
        }
    }

    fn landed_playhead(&mut self) -> i64 {
        let drawn = self.drawn_playhead();
        if drawn == self.snap.timeline.position {
            self.timeline.landing = None;
        }
        drawn
    }

    pub(crate) fn trim_editor_edit(&self) -> Option<EditSel> {
        let e = self
            .timeline
            .edit
            .filter(|e| e.side != Side::Audio && !e.track.audio)?;
        let running = self
            .timeline
            .dynamic
            .as_ref()
            .is_some_and(tools::Dynamic::running);
        let stopped = !self.snap.timeline.playing && !running;
        let shown = self.effects_page.page != Page::Edit || self.timeline.trim_open;
        (stopped && shown && self.snap.viewer == ViewerMode::Timeline).then_some(e)
    }

    pub fn trim_editor_request(&mut self, r: crate::live::TrimEditor) {
        let crate::live::TrimEditor::Open {
            at,
            track,
            by,
            side,
            transition,
        } = r
        else {
            self.timeline.set_edit(None);
            return;
        };
        let (Some(t), Some(p)) = (TrackRef::of(&track), self.shown_project()) else {
            return;
        };
        let nearest = |at: i64| {
            p.track(&track).and_then(|tr| {
                tr.clips
                    .iter()
                    .map(|c| c.end())
                    .min_by_key(|&e| ((e - at).abs(), e))
            })
        };
        let shown = self
            .timeline
            .edit
            .filter(|e| e.side != Side::Audio && e.track == t);
        let edit = match (at, shown) {
            (Some(at), _) => nearest(at),
            (None, Some(e)) => Some(e.at),
            (None, None) => nearest(self.snap.timeline.position),
        };
        let Some(edit) = edit else { return };
        if shown.map(|e| e.at) == Some(edit) {
            self.timeline.trim_open = true;
            self.show_timeline();
        } else {
            self.open_trim_editor(edit, t);
        }
        self.timeline.transition = transition.then_some((t, edit));
        if let Some(by) = by {
            self.timeline.set_edit(Some(EditSel {
                at: edit,
                side: Side::Both,
                track: t,
            }));
            if self.set_edit_side(side.into()).is_ok() {
                self.nudge_edit(side.into(), by);
            }
        }
    }

    pub fn select_edit(
        &mut self,
        near: i64,
        track: &str,
        side: Side,
        add: bool,
    ) -> Result<(), String> {
        let t = TrackRef::of(track).ok_or_else(|| format!("There is no {track}"))?;
        let p = self.shown_project().ok_or("No project is open")?;
        let tr = p
            .track(track)
            .ok_or_else(|| format!("There is no {track}"))?;
        let at = match side {
            Side::Audio => closest_cut(audio_points(&p, tr), near),
            _ => nearest_edit(tr, near, side),
        };
        let at = at.ok_or_else(|| match side {
            Side::Audio => format!("{track} has no clip with sound"),
            _ => format!("{track} has no clips"),
        })?;
        let e = EditSel { at, side, track: t };
        if add {
            self.timeline.toggle_edit(e);
        } else {
            self.timeline.set_edit(Some(e));
        }
        self.timeline.transition = None;
        Ok(())
    }

    pub fn set_edit_side(&mut self, side: Side) -> Result<(), String> {
        if self.timeline.lead_edit().is_none() {
            return Err("No edit is selected".into());
        }
        let p = self.shown_project().ok_or("No project is open")?;
        let sided = |e: &EditSel| -> Result<EditSel, String> {
            let t = p
                .track(&e.track.id())
                .ok_or_else(|| format!("There is no {}", e.track.id()))?;
            let at = match (e.side, side) {
                (Side::Audio, Side::Audio) => e.at,
                (Side::Audio, _) => audio_points(&p, t)
                    .into_iter()
                    .find(|&(_, at)| at == e.at)
                    .map_or(e.at, |(cut, _)| cut),
                (_, Side::Audio) => audio_points(&p, t)
                    .into_iter()
                    .find(|&(cut, _)| cut == e.at)
                    .map(|(_, at)| at)
                    .ok_or("No audio edit here: no clip has sound")?,
                _ => e.at,
            };
            Ok(EditSel { at, side, ..*e })
        };
        let edit = self.timeline.edit.as_ref().map(sided).transpose()?;
        let edits = self
            .timeline
            .edits
            .iter()
            .map(sided)
            .collect::<Result<_, _>>()?;
        self.timeline.edit = edit;
        self.timeline.edits = edits;
        Ok(())
    }

    pub fn set_timeline_options(
        &mut self,
        set: &vidcut_core::request::TimelineOptions,
    ) -> Result<(), String> {
        if set.zoom.is_some_and(|z| !ZOOM.contains(&z)) {
            return Err("The zoom goes from 0.01 to 40 pixels a frame".into());
        }
        if set.boring_secs.is_some_and(|s| !BORING_SECS.contains(&s)) {
            return Err("Boring Clips goes from 1 to 300 seconds".into());
        }
        if set.jump_frames.is_some_and(|f| !JUMP_FRAMES.contains(&f)) {
            return Err("Jump Cuts goes from 1 to 120 frames".into());
        }
        self.check_view(set)?;
        let mut colors = (set.flag_color.iter()).chain(set.hidden_flags.iter().flatten());
        if let Some(c) = colors.find(|c| !ops::MARKER_COLORS.contains(&c.as_str())) {
            return Err(format!(
                "unknown flag color {c:?}; use one of {}",
                ops::MARKER_COLORS.join(", ")
            ));
        }
        let o = &mut self.timeline.options;
        let before = o.clone();
        o.ppf = set.zoom.unwrap_or(o.ppf);
        o.fixed_playhead = set.fixed_playhead.unwrap_or(o.fixed_playhead);
        o.snapping = set.snap.unwrap_or(o.snapping);
        o.trim_to_audio = set.trim_to_audio.unwrap_or(o.trim_to_audio);
        o.linked_selection = set.linked_selection.unwrap_or(o.linked_selection);
        o.safe_edit = set.safe_edit.unwrap_or(o.safe_edit);
        o.names = set.names.unwrap_or(o.names);
        o.durations = set.durations.unwrap_or(o.durations);
        o.status = set.status.unwrap_or(o.status);
        o.clip_view = set.clip_view.unwrap_or(o.clip_view);
        o.waveforms = set.waveforms.unwrap_or(o.waveforms);
        o.boring = set.boring.unwrap_or(o.boring);
        o.boring_secs = set.boring_secs.unwrap_or(o.boring_secs);
        o.jump_frames = set.jump_frames.unwrap_or(o.jump_frames);
        o.minimize_subtitles = set.minimize_subtitles.unwrap_or(o.minimize_subtitles);
        o.exclusive_solo = set.exclusive_solo.unwrap_or(o.exclusive_solo);
        o.multiview = set.multiview.unwrap_or(o.multiview);
        o.layers = set.layers.unwrap_or(o.layers);
        o.layered = set.layered.unwrap_or(o.layered);
        o.preview_marks = set.preview_marks.unwrap_or(o.preview_marks);
        if let Some(follow) = set.selection_follows_playhead {
            if follow != o.selection_follows_playhead {
                self.timeline.follow_key = None;
            }
            self.timeline.options.selection_follows_playhead = follow;
        }
        let o = &mut self.timeline.options;
        if let Some(c) = &set.flag_color {
            o.flag_color.clone_from(c);
        }
        if let Some(hidden) = &set.hidden_flags {
            o.hidden_flags = (ops::MARKER_COLORS.iter())
                .filter(|c| hidden.iter().any(|h| h == *c))
                .map(|c| c.to_string())
                .collect();
        }
        if *o != before {
            o.save();
        }
        self.set_view_options(set);
        Ok(())
    }

    pub(crate) fn timeline_state(&self) -> crate::live::TimelineState {
        let o = &self.timeline.options;
        crate::live::TimelineState {
            zoom: o.ppf,
            fixed_playhead: o.fixed_playhead,
            snap: o.snapping,
            trim_to_audio: o.trim_to_audio,
            linked_selection: o.linked_selection,
            safe_edit: o.safe_edit,
            names: o.names,
            durations: o.durations,
            status: o.status,
            clip_view: o.clip_view,
            waveforms: o.waveforms,
            subtitle_tracks: o.subtitle_tracks,
            stacked_timelines: o.stacked_timelines,
            video_height: self.kind_row(TrackKind::Video),
            audio_height: self.kind_row(TrackKind::Audio),
            track_heights: self.shown_heights().map_or_else(Default::default, |h| {
                h.tracks().iter().map(|(k, v)| (k.clone(), *v)).collect()
            }),
            fixed_at: o.fixed_at,
            non_rectified: o.non_rectified,
            full_waveforms: o.full_waveforms,
            waveform_borders: o.waveform_borders,
            waveform_zoom: o.waveform_zoom,
            boring: o.boring,
            boring_secs: o.boring_secs,
            jump_frames: o.jump_frames,
            minimize_subtitles: o.minimize_subtitles,
            exclusive_solo: o.exclusive_solo,
            multiview: o.multiview,
            layers: o.layers,
            layered: o.layered,
            preview_marks: o.preview_marks,
            selection_follows_playhead: o.selection_follows_playhead,
            flag_color: o.flag_color.clone(),
            hidden_flags: o.hidden_flags.clone(),
        }
    }

    pub(crate) fn selected_edit_points(
        &self,
    ) -> (Option<crate::live::EditPoint>, Vec<crate::live::EditPoint>) {
        let point = |e: EditSel| crate::live::EditPoint {
            at: e.at,
            track: e.track.id(),
            side: e.side.into(),
        };
        let mut all = self.timeline.selected_edits();
        all.sort_by_key(|e| (e.at, e.track.audio, e.track.n));
        (
            self.timeline.edit.map(point),
            all.into_iter().map(point).collect(),
        )
    }
}

impl From<vidcut_core::request::TrimSide> for Side {
    fn from(s: vidcut_core::request::TrimSide) -> Self {
        use vidcut_core::request::TrimSide;
        match s {
            TrimSide::Out => Self::Out,
            TrimSide::In => Self::In,
            TrimSide::Both => Self::Both,
            TrimSide::Audio => Self::Audio,
        }
    }
}

impl From<Side> for vidcut_core::request::TrimSide {
    fn from(s: Side) -> Self {
        match s {
            Side::Out => Self::Out,
            Side::In => Self::In,
            Side::Both => Self::Both,
            Side::Audio => Self::Audio,
        }
    }
}

fn on_badge(c: &Clip, r: &geometry::TrackRect, pos: Pos2, x0: f32) -> bool {
    let dy = match c.video && r.audio_top - r.rect.top() > 3.0 {
        true => r.audio_top - pos.y,
        false => pos.y - r.rect.top(),
    };
    (0.0..BADGE).contains(&dy) && pos.x - x0.max(r.rect.left()) < BADGE
}

fn mark_grab(
    p: &Project,
    ruler: Rect,
    scale: &Scale,
    pos: Pos2,
    preview: Option<&(String, Implied)>,
) -> Option<Gesture> {
    let split = p.marks.audio.is_some();
    let top = match split {
        true => ruler.top(),
        false => ruler.bottom() - MARK_BAND,
    };
    let band = Rect::from_x_y_ranges(ruler.x_range(), top..=ruler.bottom() + 2.0);
    if !band.contains(pos) {
        return None;
    }
    let near = |f: i64| (scale.xf(f) - pos.x).abs() <= 5.0;
    if let Some(k) = p.markers.iter().find(|k| near(k.at)) {
        return Some(Gesture::Marker {
            id: k.id.clone(),
            from: k.at,
        });
    }
    let part = split.then(|| match pos.y > ruler.center().y + 2.0 {
        true => MarkPart::Audio,
        false => MarkPart::Video,
    });
    let pair = p.marks.of(part.unwrap_or(MarkPart::Video));
    let (is_in, from) = match (pair.mark_in, pair.mark_out) {
        (Some(i), _) if near(i) => (true, i),
        (_, Some(o)) if near(o) => (false, o),
        _ => {
            let (media, implied) = preview.filter(|(_, i)| i.on_timeline() && near(i.frame()))?;
            return Some(Gesture::PreviewMark {
                media: media.clone(),
                implied: *implied,
            });
        }
    };
    Some(Gesture::Mark { is_in, from, part })
}

fn focus(m: &crate::gui::history::Marks) -> Option<(i64, i64)> {
    let from = m.spans.iter().map(|s| s.from).min()?;
    let to = m.spans.iter().map(|s| s.to).max()?;
    Some((from, to))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Toolbar {
    ViewOptions,
    Title,
    Insert,
    Overwrite,
    Replace,
    Snap,
    Linked,
    PositionLock,
    Flag,
    Render,
    Clips,
    Filter,
    Monitor,
    BusAssign,
    Automation,
    FollowsEdit,
    Pencil,
    Recording,
    Marks,
    ZoomOut,
    ZoomIn,
    Summary,
}

fn renumbered(id: &str, removed: &str) -> Option<String> {
    let split = |x: &str| {
        let n: usize = x.get(1..)?.parse().ok()?;
        Some((x.get(..1)?.to_string(), n))
    };
    let (Some((k, n)), Some((rk, rn))) = (split(id), split(removed)) else {
        return Some(id.to_string());
    };
    match (k == rk, n.cmp(&rn)) {
        (true, std::cmp::Ordering::Equal) => None,
        (true, std::cmp::Ordering::Greater) => Some(format!("{k}{}", n - 1)),
        _ => Some(id.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use vidcut_core::model::{Clip, ClipAudio, TrackKind};

    use super::*;

    #[test]
    fn another_project_clears_what_the_timeline_held() {
        let mut t = TimelineView {
            scroll: 5.0,
            silence: Some(tools::SilenceDialog::new(vec!["c1".into()])),
            ..TimelineView::default()
        };
        t.switch_project(Some("b.vidcut".into()));
        assert_eq!((t.scroll, t.silence.is_none()), (0.0, true));
    }

    #[test]
    fn another_project_keeps_the_way_the_timeline_works() {
        let mut t = TimelineView {
            fade_in_frames: true,
            ..TimelineView::default()
        };
        t.switch_project(Some("b.vidcut".into()));
        assert!(t.fade_in_frames);
    }

    #[test]
    fn a_repaint_in_16_ms_comes_in_16_ms() {
        let ctx = egui::Context::default();
        let pass = || {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                repaint_in(ui.ctx(), Duration::from_millis(16));
            });
            out.textures_delta.clear();
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        let delays: Vec<Duration> = (0..3).map(|_| pass()).collect();
        assert_eq!(delays[2], Duration::from_millis(16), "{delays:?}");
    }

    fn clip(id: &str, start: i64, duration: i64, sound: bool) -> Clip {
        Clip {
            id: id.into(),
            media: "m1".into(),
            start,
            duration,
            source_in: 0,
            phase: 0.0,
            video: false,
            audio: sound.then(|| ClipAudio::of(0)),
            enabled: true,
            name: None,
            effects: None,
            generator: None,
            title: None,
            adjustment: false,
            picture: None,
            compound: None,
            speed: None,
            retime: vidcut_core::model::ClipRetime::Project,
            color: None,
            render_cache: vidcut_core::model::ClipCache::Auto,
            link: None,
            linked_at: None,
            color_group: None,
            angle: None,
            versions: None,
            takes: None,
            camera_raw: None,
            rendered: false,
            grade_modified: None,
            sound_channels: Vec::new(),
            markers: Vec::new(),
        }
    }

    #[test]
    fn the_nearest_audio_edit_is_that_of_the_nearest_cut_with_sound() {
        let t = Track {
            clips: vec![
                clip("c1", 0, 68, true),
                clip("c2", 68, 52, false),
                clip("c3", 120, 60, false),
            ]
            .into(),
            ..Track::new("A1", TrackKind::Audio)
        };
        assert_eq!(nearest_edit(&t, 110, Side::Audio), Some(68));
    }

    fn project_with_audio_clip() -> Arc<Project> {
        let mut p = Project::new(vidcut_core::model::Settings::default());
        p.tracks = vec![Track {
            clips: vec![clip("c1", 0, 100, true)].into(),
            ..Track::new("A1", TrackKind::Audio)
        }]
        .into();
        Arc::new(p)
    }

    #[test]
    fn drag_preview_cache_reuses_moved_project_when_move_fields_match() {
        let p = project_with_audio_clip();
        let mut cache = None;
        let mut a = Preview {
            gains: Some(gesture::Gains {
                clips: vec![("c1".into(), -6.0)],
                y: Some(10.0),
                ..Default::default()
            }),
            snapped: Some(10),
            ..Preview::default()
        };
        let first = drag_moved_with(&mut cache, &p, &a).unwrap();
        a.snapped = Some(20);
        a.gains.as_mut().unwrap().y = Some(11.0);
        let second = drag_moved_with(&mut cache, &p, &a).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(
            second.clip("c1").unwrap().audio.as_ref().unwrap().gain_db,
            -6.0
        );
    }

    #[test]
    fn drag_preview_cache_recomputes_when_move_values_change() {
        let p = project_with_audio_clip();
        let mut cache = None;
        let a = Preview {
            gains: Some(gesture::Gains {
                clips: vec![("c1".into(), -6.0)],
                ..Default::default()
            }),
            ..Preview::default()
        };
        let b = Preview {
            gains: Some(gesture::Gains {
                clips: vec![("c1".into(), -12.0)],
                ..Default::default()
            }),
            ..Preview::default()
        };
        let first = drag_moved_with(&mut cache, &p, &a).unwrap();
        let second = drag_moved_with(&mut cache, &p, &b).unwrap();
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(
            second.clip("c1").unwrap().audio.as_ref().unwrap().gain_db,
            -12.0
        );
    }

    #[test]
    fn drag_preview_cache_recomputes_when_base_project_changes() {
        let p1 = project_with_audio_clip();
        let p2 = project_with_audio_clip();
        let mut cache = None;
        let pv = Preview {
            gains: Some(gesture::Gains {
                clips: vec![("c1".into(), -3.0)],
                ..Default::default()
            }),
            ..Preview::default()
        };
        let first = drag_moved_with(&mut cache, &p1, &pv).unwrap();
        let second = drag_moved_with(&mut cache, &p2, &pv).unwrap();
        assert!(!Arc::ptr_eq(&first, &second));
        assert!(drag_moved_with(&mut cache, &p2, &Preview::default()).is_none());
        assert!(cache.is_none());
    }

    #[test]
    fn drawn_cache_reuses_derived_maps_for_the_same_project_arc() {
        let p = project_with_audio_clip();
        let q = Arc::new((*p).clone());
        let mut view = TimelineView::default();
        let placed_a = view.placed_for(&p);
        let pool_a = view.pool_for(&p);
        let sync_a = view.sync_for(&p);
        assert!(Arc::ptr_eq(&placed_a, &view.placed_for(&p)));
        assert!(Arc::ptr_eq(&pool_a, &view.pool_for(&p)));
        assert!(Arc::ptr_eq(&sync_a, &view.sync_for(&p)));
        assert!(!Arc::ptr_eq(&pool_a, &view.pool_for(&q)));
    }
}
