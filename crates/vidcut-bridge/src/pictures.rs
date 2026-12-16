use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use vidcut_project::model::SheetId;

use vidcut_commands::ViewerBackground;
use vidcut_project::Result;
use vidcut_project::model::{ClipId, GroupRow, Media, Project, TimelineSpace, WipeParams};
use vidcut_project::playback::Levels;
use vidcut_project::preferences::{Scope, Scopes, Thumbnails};
use vidcut_project::scopes::{CurveHistWanted, CurveHistogramBins, ShotsWanted};

use crate::PlayerStats;

pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct Card {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter: wgpu::AdapterInfo,
}

#[derive(Clone)]
pub struct Target {
    pub generation: u64,
    pub view: wgpu::TextureView,
}

#[derive(Clone, PartialEq)]
pub enum WipeSource {
    Still(PathBuf),
    Frame(OfflineFrame),
}

#[derive(Clone)]
pub struct OfflineFrame {
    pub project: Arc<Project>,
    pub media: vidcut_project::model::MediaId,
    pub frame: i64,
    pub size: (u32, u32),
    pub colors: TimelineSpace,
}

impl PartialEq for OfflineFrame {
    fn eq(&self, other: &Self) -> bool {
        let of = |f: &Self| (f.frame, f.size, f.colors);
        Arc::ptr_eq(&self.project, &other.project)
            && self.media == other.media
            && of(self) == of(other)
    }
}

#[derive(Clone, PartialEq)]
pub struct Wanted {
    pub size: [i32; 2],
    pub other: Option<[i32; 2]>,
    pub upscale: bool,
    pub luts: [Option<PathBuf>; 2],
    pub luts_checked: u64,
    pub wipe: Option<(WipeSource, WipeParams)>,
    pub other_wipe: Option<(WipeSource, WipeParams)>,
    pub background: ViewerBackground,
    pub overlay: Option<(ClipId, u32)>,
    pub scopes: Vec<(Scope, [i32; 2])>,
    pub scope_prefs: Scopes,
    pub shots: Option<ShotsWanted>,
    pub curve_hist: Option<CurveHistWanted>,
}

impl Default for Wanted {
    fn default() -> Self {
        Self {
            size: [640, 360],
            other: None,
            upscale: false,
            luts: [None, None],
            luts_checked: 0,
            wipe: None,
            other_wipe: None,
            background: ViewerBackground::default(),
            overlay: None,
            scopes: Vec::new(),
            scope_prefs: Scopes::default(),
            shots: None,
            curve_hist: None,
        }
    }
}

#[derive(Clone, Default)]
pub struct Drawn {
    pub picture: Option<Target>,
    pub has_frame: bool,
    pub other: Option<Target>,
    pub scopes: Vec<(Scope, Target)>,
    pub colors: TimelineSpace,
    pub shots: Option<Shots>,
    pub curve_hist: Option<CurveHistogramBins>,
}

#[derive(Clone)]
pub struct Shots {
    pub target: Target,
    pub size: (u32, u32),
    pub cells: Vec<(u32, [u32; 4])>,
}

pub trait Viewer: Send + Sync {
    fn draw(&self, wanted: Wanted) -> Drawn;
    fn gate(&self, open: bool);
    fn lut_failed(&self) -> Option<String>;
    fn stats(&self) -> Option<PlayerStats>;
    fn levels(&self) -> Option<Levels>;
    fn cells(&self, wake: Wake) -> Box<dyn Cells>;
    fn sync_sound(&self, p: &Project, rows: &[GroupRow]) -> Opened;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Counts {
    pub asked: u64,
    pub passed_over: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct CellLook {
    pub colors: TimelineSpace,
    pub pixels: [u32; 2],
    pub speed: f64,
}

#[derive(Clone, Default)]
pub struct CellFrame {
    pub picture: Option<Target>,
    pub exact: bool,
}

pub trait Cells {
    fn counts(&self) -> Counts;
    fn keep(&mut self, n: usize);
    fn media(
        &mut self,
        i: usize,
        p: &Project,
        shown: (&Media, Option<f64>),
        look: CellLook,
    ) -> CellFrame;
    fn reference(
        &mut self,
        i: usize,
        p: &Project,
        shown: (&Media, i64),
        look: CellLook,
    ) -> CellFrame;
    fn clip(
        &mut self,
        i: usize,
        p: &Project,
        sheet_id: &SheetId,
        shown: (ClipId, i64),
        look: CellLook,
    ) -> Option<CellFrame>;
    fn timeline(
        &mut self,
        i: usize,
        p: &Project,
        sheet_id: &SheetId,
        at: i64,
        look: CellLook,
    ) -> CellFrame;
    fn node_size(
        &mut self,
        i: usize,
        p: &Arc<Project>,
        sheet_id: &SheetId,
        of: (ClipId, &str),
    ) -> Option<(u32, u32)>;
    fn node(&mut self, i: usize, at: i64, look: CellLook) -> CellFrame;
    fn graded(
        &mut self,
        i: usize,
        p: &Arc<Project>,
        sheet_id: &SheetId,
        shown: (i64, Option<(ClipId, u32)>),
        look: CellLook,
    ) -> CellFrame;
}

pub struct SoundState {
    pub position: i64,
    pub playing: bool,
    pub error: Option<String>,
}

pub type Opened = Result<(Box<dyn SyncSound>, Option<String>)>;

pub trait SyncSound: Send {
    fn set(&self, p: &Project, rows: &[GroupRow], at: Option<i64>) -> Result<()>;
    fn hear(&self, row: usize, on: bool);
    fn play(&self);
    fn pause(&self);
    fn state(&self) -> SoundState;
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Tiled {
    Media(vidcut_project::model::MediaId),
    Graded(ClipId, String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub of: Tiled,
    pub frame: i64,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorStrip {
    pub samples: Vec<(i64, [u8; 3])>,
}

impl ColorStrip {
    pub fn sample_color(&self, frame: i64) -> Option<[u8; 3]> {
        if self.samples.is_empty() {
            return None;
        }
        match self.samples.binary_search_by_key(&frame, |(f, _)| *f) {
            Ok(i) => Some(self.samples[i].1),
            Err(0) => Some(self.samples[0].1),
            Err(i) if i >= self.samples.len() => Some(self.samples[self.samples.len() - 1].1),
            Err(i) => {
                let (f0, c0) = self.samples[i - 1];
                let (f1, c1) = self.samples[i];
                let span = (f1 - f0).max(1) as f32;
                let t = ((frame - f0) as f32 / span).clamp(0.0, 1.0);
                let lerp = |a: u8, b: u8| {
                    (f32::from(a) + (f32::from(b) - f32::from(a)) * t)
                        .round()
                        .clamp(0.0, 255.0) as u8
                };
                Some([lerp(c0[0], c1[0]), lerp(c0[1], c1[1]), lerp(c0[2], c1[2])])
            }
        }
    }
}

pub trait Sheets {
    fn made(&mut self, sheet: &wgpu::TextureView) -> u64;
    fn gone(&mut self, sheet: u64);
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picture {
    pub sheet: u64,
    pub from: [u16; 2],
    pub size: [u16; 2],
    pub side: [usize; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub page: u64,
    pub from: [u16; 2],
    pub size: [u16; 2],
}

pub trait Strips {
    fn start(&mut self, card: Card, wake: &Wake);
    fn set_prefs(&mut self, prefs: &Thumbnails);
    fn set_proxies(&mut self, dir: Arc<Path>);
    fn check_luts(&mut self, p: &Project);
    fn begin_frame(
        &mut self,
        p: Option<&Project>,
        thumbs: &HashSet<vidcut_project::model::MediaId>,
        sheets: &mut dyn Sheets,
    );
    fn end_frame(&mut self);
    fn color_strip(&self, p: &Project, m: &Media) -> Option<Arc<ColorStrip>>;
    fn held(
        &self,
        media: vidcut_project::model::MediaId,
        height: u32,
        frame: i64,
    ) -> Option<Picture>;
    fn want(&self, p: &Project, m: &Media, key: &TileKey, width: u32) -> Option<Picture>;
    fn want_graded(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        m: &Media,
        at: (ClipId, i64),
        key: &TileKey,
        width: u32,
    ) -> Option<Picture>;
    fn prefetch(&self, p: &Project, m: &Media, key: &TileKey, width: u32);
    fn nearest(
        &self,
        media: vidcut_project::model::MediaId,
        height: u32,
        frame: i64,
        within: i64,
    ) -> Option<Picture>;
    fn nearest_any_height(
        &self,
        media: vidcut_project::model::MediaId,
        frame: i64,
    ) -> Option<Picture>;
    fn thumbs(&self, p: &Project, m: &Media, shows: bool);
    fn wanted(&self) -> (usize, usize);
    fn shown_after(&self, first: usize) -> Vec<Spot>;
    fn show_again(&self, spots: &[Spot]) -> bool;
}
