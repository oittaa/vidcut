pub(crate) mod camera_raw;
pub(crate) mod clip_filter;
pub(crate) mod clip_info;
pub(crate) mod compound;
pub(crate) mod import;
pub(crate) mod input_sizing;
pub(crate) mod marks;
pub(crate) mod relink;
pub(crate) mod subclip;
pub(crate) mod sync_bin;
mod sync_clips;
pub(crate) mod timelines;

use crate::bridge;
use std::ops::Range;
use std::sync::Arc;
use vidcut_commands::GuiPanel;
use vidcut_project::model::SheetId;

use eframe::egui::{
    self, Color32, CornerRadius, Pos2, Rangef, Rect, RichText, Sense, Stroke, UiBuilder, Vec2,
    pos2, vec2,
};
use vidcut_commands::{
    EditCommand, EditDissolve, EditOverwrite, EditRemoveTransition, Envelope, MediaCommand,
    MediaSet, OneOrMany, Page, PoolMode, PoolSet, PoolSort, ProjectCommand, ProjectSet, Request,
    SelectionSet, SourceParams, SubtitlesCommand, SubtitlesImport, TimelineCommand, TimelineRef,
    TimelineSet, ViewerLoad, ViewerMode, WindowCommand,
};
use vidcut_project::model::{
    Compound, CompoundTarget, Course, Media, MediaId, PictureTransition, PoolItemId, Project,
    SmoothMode, SmoothProcess, TimelineId,
};
use vidcut_project::time::{RangeEnd, RangeSpec, TimeSpec};
use vidcut_settings::shortcuts::Action;

use crate::bridge::PoolView;
use crate::controls::labels::LeftTab;
use crate::controls::theme;
use crate::controls::theme::dim;
use crate::controls::theme::fit;
use crate::controls::tiles;
use crate::frame::workspace::Workspace;
use crate::panels::pool::clip_info::scene_shot_take;
use vidcut_project::lookup;

#[derive(Clone)]
pub(crate) enum PoolHover {
    Media(MediaId, i64),
    Timeline(TimelineId, i64),
}

#[derive(Default)]
pub(crate) struct PoolUi {
    search: String,
    bins: crate::panels::pool::BinsUi,
    new_subclip: Option<crate::panels::pool::subclip::NewSubclip>,
    new_compound: Option<crate::panels::pool::compound::NewCompound>,
    new_multicam: Option<crate::panels::pool::compound::NewMulticam>,
    multicam_ask: Option<crate::controls::ask::Ask>,
    multicam_sync_failed: bool,
    compound_tc: Option<crate::panels::pool::compound::CompoundStartTc>,
    compound_click: Option<crate::panels::pool::compound::CompoundClick>,
    compound_rename: Option<crate::panels::pool::compound::CompoundRename>,
    edit_subclip: Option<crate::panels::pool::subclip::EditSubclip>,
    hover: Option<PoolHover>,
    hovered_media: Option<MediaId>,
    clicked: Option<MediaId>,
    buttons: f32,
    least: f32,
    focus: bool,
    removing: Option<Vec<MediaId>>,
    timelines: crate::panels::pool::timelines::TimelinesUi,
    import: crate::panels::pool::import::ImportUi,
    relink: crate::panels::pool::relink::RelinkUi,
    clip_info: crate::panels::pool::clip_info::ClipInfo,
    metadata_strip: bool,
    sync_bin: crate::panels::pool::sync_bin::SyncBin,
    sync_clips: crate::panels::pool::sync_clips::SyncClips,
}

impl PoolUi {
    pub(crate) fn load() -> Self {
        Self {
            buttons: 84.0,
            metadata_strip: strip_kept(),
            ..Default::default()
        }
    }

    pub(crate) fn hover(&self) -> Option<&PoolHover> {
        self.hover.as_ref()
    }

    pub(crate) fn relink_missing(
        &mut self,
        ctx: &egui::Context,
        pickers: &dyn crate::controls::ask::Dialogs,
        folders: &crate::controls::folders::Folders,
        project_folder: Option<std::path::PathBuf>,
    ) {
        self.relink
            .relink_missing(ctx, pickers, folders, project_folder);
    }

    pub(crate) fn relink_one(
        &mut self,
        ctx: &egui::Context,
        pickers: &dyn crate::controls::ask::Dialogs,
        folders: &crate::controls::folders::Folders,
        project_folder: Option<std::path::PathBuf>,
        media: MediaId,
    ) {
        self.relink
            .relink_one(ctx, pickers, folders, project_folder, media);
    }

    pub(crate) fn relink_window(
        &mut self,
        ctx: &egui::Context,
        env: &mut crate::panels::pool::relink::RelinkEnv<'_>,
    ) -> crate::panels::pool::relink::RelinkOut {
        self.relink.relink_window(ctx, env)
    }

    pub(crate) fn set_new_subclip(&mut self, media: MediaId, range: (i64, i64)) {
        self.new_subclip = Some(crate::panels::pool::subclip::NewSubclip::new(media, range));
    }

    pub(crate) fn set_edit_subclip(&mut self, edit: crate::panels::pool::subclip::EditSubclip) {
        self.edit_subclip = Some(edit);
    }

    pub(crate) fn subclip_windows_tick(&mut self, ctx: &egui::Context, bin: &str) -> Vec<Request> {
        let mut out = Vec::new();
        if let Some(req) = crate::panels::pool::subclip::subclip_window(
            ctx,
            "New Subclip",
            true,
            bin,
            &mut self.new_subclip,
        ) {
            out.push(req);
        }
        if let Some(req) =
            crate::panels::pool::subclip::edit_subclip_window(ctx, &mut self.edit_subclip)
        {
            out.push(req);
        }
        out
    }
}

const TILE: egui::Vec2 = egui::Vec2::new(176.0, 99.0);
const TILE_FULL: egui::Vec2 = egui::Vec2::new(TILE.x, TILE.y + 30.0);
const TILE_GAP: f32 = 8.0;
const LIST_LEAST: f32 = 60.0;
const POSTER_PART: i64 = 48;
const LIST_COLUMNS: [&str; 10] = [
    "Name",
    "Duration",
    "Date",
    "Resolution",
    "FPS",
    "Codec",
    "Audio",
    "Proxy",
    "Color",
    "Clips",
];
const LIST_GAP: Vec2 = Vec2::new(12.0, 4.0);
const STRIP_HEIGHT: f32 = 54.0;
const HEADER: f32 = 20.0;
const EDIT_ICONS: f32 = 11.0;
const EDIT_ICON: f32 = 16.0;
const EDIT_ICON_GAP: f32 = 4.0;
const CARD_HEIGHT: f32 = 96.0;
const CARD_LEAST_WIDTH: f32 = 300.0;
const CARD_MARGIN: f32 = 6.0;
const CARD_PICTURE: egui::Vec2 = egui::Vec2::new(128.0, 72.0);
const CARD_LINES: [f32; 3] = [28.0, 50.0, 72.0];
const CLUSTER_HEADING: f32 = 26.0;
const NO_VALUE: &str = "---";

type UsageCache = (
    Arc<Project>,
    Option<TimelineId>,
    Arc<std::collections::HashMap<MediaId, usize>>,
);

#[derive(Default)]
pub(super) struct BinsUi {
    pub(super) targets: Vec<(Rect, String)>,
    pub(super) area: Option<Rect>,
    pub(super) selected_timelines: Vec<TimelineId>,
    pub(super) selected_compounds: Vec<TimelineId>,
    order: Vec<MediaId>,
    open: Vec<MediaId>,
    rename: Option<Rename>,
    list: Option<ListLayout>,
    places: Vec<Rect>,
    boxing: Option<Boxing>,
    usage: Option<UsageCache>,
}

pub(crate) use crate::controls::text::format_khz;

fn can_expand(p: &Project, id: MediaId) -> bool {
    p.clip_mattes(id).next().is_some() || p.media(id).is_some_and(|m| m.info.audio.len() > 1)
}

fn media_usage(p: &Project, sheet_id: &SheetId) -> std::collections::HashMap<MediaId, usize> {
    let mut counts = std::collections::HashMap::new();
    let mut seen_links: std::collections::HashSet<(u32, MediaId)> =
        std::collections::HashSet::new();
    for track in p.tracks(sheet_id) {
        for clip in track.every_clip() {
            let Some(media) = clip.media() else {
                continue;
            };
            if let Some(link) = clip.link
                && !seen_links.insert((link, media))
            {
                continue;
            }
            *counts.entry(media).or_insert(0) += 1;
        }
    }
    counts
}

impl BinsUi {
    fn usage_map(
        &mut self,
        sheet_id: &SheetId,
        project: &Arc<Project>,
    ) -> Arc<std::collections::HashMap<MediaId, usize>> {
        let tl_id = project.timeline().map(|t| t.id);
        if let Some((cached_p, cached_tl, counts)) = &self.usage
            && Arc::ptr_eq(cached_p, project)
            && *cached_tl == tl_id
        {
            return Arc::clone(counts);
        }
        let counts = Arc::new(media_usage(project, sheet_id));
        self.usage = Some((project.clone(), tl_id, Arc::clone(&counts)));
        counts
    }
}

#[derive(Clone, Copy)]
struct Boxing {
    from: Vec2,
    toggle: bool,
}

#[derive(Clone, Copy)]
enum ListRow<'a> {
    Header,
    Bin(&'a str),
    Media(&'a Media),
    AudioStream(&'a Media, usize),
}

impl<'a> ListRow<'a> {
    fn kind(self) -> usize {
        match self {
            Self::Header => 0,
            Self::Bin(_) => 1,
            Self::Media(_) => 2,
            Self::AudioStream(..) => 3,
        }
    }

    fn id(self) -> (&'static str, &'a str, Option<MediaId>, usize) {
        match self {
            Self::Header => ("header", "", None, 0),
            Self::Bin(b) => ("bin", b, None, 0),
            Self::Media(m) => ("media", "", Some(m.id), 0),
            Self::AudioStream(m, s) => ("stream", "", Some(m.id), s),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct ListSizes {
    columns: [f32; LIST_COLUMNS.len()],
    rows: [f32; 4],
}

impl ListSizes {
    fn least(ui: &egui::Ui) -> Self {
        let size = ui.spacing().interact_size;
        Self {
            columns: [size.x; LIST_COLUMNS.len()],
            rows: [size.y; 4],
        }
    }
}

struct ListLayout {
    project: Arc<Project>,
    bin: String,
    search: String,
    sort: (PoolSort, bool),
    open: Vec<MediaId>,
    scale: f32,
    sizes: ListSizes,
}

struct Rename {
    path: String,
    name: String,
    focus: bool,
    new: bool,
}

fn per_row(width: f32) -> usize {
    if width < TILE_FULL.x {
        1
    } else {
        ((width - TILE_FULL.x) / (TILE_FULL.x + TILE_GAP)) as usize + 1
    }
}

fn cards_per_row(width: f32) -> usize {
    (((width + TILE_GAP) / (CARD_LEAST_WIDTH + TILE_GAP)) as usize).max(1)
}

fn file_time(m: &Media) -> Option<vidcut_project::when::LocalTime> {
    u64::try_from(m.mtime_ns / 1_000_000)
        .ok()
        .filter(|&ms| ms > 0)
        .and_then(vidcut_project::when::local_time)
}

fn cluster(sort: PoolSort, m: &Media) -> Option<String> {
    match sort {
        PoolSort::Name => Some(crate::bridge::first_letter(&m.name)),
        PoolSort::Date => Some(file_time(m).map_or_else(|| "-".to_string(), |d| d.day())),
        PoolSort::Camera => m
            .camera
            .as_deref()
            .map(crate::panels::pool::clip_info::camera_label),
        PoolSort::DateTime | PoolSort::Timecode => m.created.clone(),
        PoolSort::Bin => Some(match m.bin.as_str() {
            "" => bin_name("").to_string(),
            path => path.to_string(),
        }),
        PoolSort::SceneShot => m.scene.as_ref().map(|s| format!("Scene {s}")),
        PoolSort::ClipColor => m.color.clone(),
        PoolSort::OnlineStatus => Some(
            match m.fresh_proxy() {
                Some(_) => "Proxy",
                None => "Original",
            }
            .to_string(),
        ),
        PoolSort::Added | PoolSort::Duration => None,
    }
}

fn main_description(sort: PoolSort, m: &Media, start: &str) -> String {
    let date = m.created.as_deref().unwrap_or(NO_VALUE);
    match sort {
        PoolSort::Camera => {
            let camera = m.camera.as_deref().map_or_else(
                || NO_VALUE.to_string(),
                crate::panels::pool::clip_info::camera_label,
            );
            format!("{camera}  {start}")
        }
        PoolSort::DateTime | PoolSort::Date | PoolSort::Added => {
            let file = m.path.file_name().unwrap_or_default().to_string_lossy();
            format!("{date}  {file}")
        }
        PoolSort::SceneShot => {
            let parts: Vec<String> = scene_shot_take(m).into_iter().flatten().collect();
            match parts.is_empty() {
                true => NO_VALUE.to_string(),
                false => parts.join(", "),
            }
        }
        PoolSort::Timecode | PoolSort::ClipColor => format!("{date}  {start}"),
        PoolSort::Name | PoolSort::Duration | PoolSort::Bin | PoolSort::OnlineStatus => {
            m.name.clone()
        }
    }
}

fn card_row(painter: &egui::Painter, x: Rangef, y: f32, cells: &[String], color: Color32) {
    let each = x.span() / cells.len() as f32;
    for (i, cell) in cells.iter().enumerate() {
        let galley = one_line(painter, cell.clone(), 12.0, color, each - CARD_MARGIN);
        let left = match i > 0 && i + 1 == cells.len() {
            true => x.max - galley.size().x,
            false => x.min + i as f32 * each,
        };
        painter.galley(Pos2::new(left, y), galley, color);
    }
}

fn one_line(
    painter: &egui::Painter,
    text: String,
    size: f32,
    color: Color32,
    width: f32,
) -> Arc<egui::Galley> {
    let font = egui::FontId::proportional(size);
    let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    painter.layout_job(job)
}

fn shown(view: Rangef, top: f32, step: f32, n: usize) -> Range<usize> {
    let row = |y: f32| ((y - top) / step).max(0.0);
    (row(view.min).floor() as usize).min(n)..(row(view.max).ceil() as usize).min(n)
}

fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(a, _)| a)
}

fn join(bin: &str, name: &str) -> String {
    if bin.is_empty() {
        name.to_string()
    } else {
        format!("{bin}/{name}")
    }
}

fn within(bin: &str, path: &str) -> bool {
    path.is_empty() || bin == path || bin.starts_with(&format!("{path}/"))
}

fn bin_at(targets: &[(Rect, String)], pos: Pos2) -> Option<&str> {
    targets
        .iter()
        .find(|(rect, _)| rect.contains(pos))
        .map(|(_, bin)| bin.as_str())
}

fn bin_drop_to(from: &str, onto: &str) -> Option<String> {
    if from.is_empty() || within(onto, from) || onto == parent(from) {
        None
    } else {
        Some(join(onto, leaf(from)))
    }
}

fn new_bin(p: &Project, bin: &str) -> String {
    (1..)
        .map(|n| join(bin, &format!("Bin {n}")))
        .find(|b| !p.bins.contains(b))
        .unwrap_or_default()
}

fn bin_list(p: &Project) -> Vec<(String, usize)> {
    std::iter::once((String::new(), 0))
        .chain(
            p.bins
                .iter()
                .map(|b| (b.clone(), b.matches('/').count() + 1)),
        )
        .collect()
}

pub(crate) fn shown_media<'a>(p: &'a Project, view: &PoolView, search: &str) -> Vec<&'a Media> {
    let needle = search.to_lowercase();
    view.media(p)
        .iter()
        .filter_map(|&id| p.media(id))
        .filter(|m| {
            if needle.is_empty() {
                m.bin == view.bin
            } else {
                m.name.to_lowercase().contains(&needle)
            }
        })
        .collect()
}

fn marked(p: &Project, m: &Media) -> (i64, i64) {
    let frames = p.clip_frames(m);
    (
        m.marks.mark_in.unwrap_or(0),
        m.marks.mark_out.unwrap_or(frames),
    )
}

fn chosen(clicked: Option<MediaId>, selected: &[MediaId]) -> Option<MediaId> {
    clicked
        .filter(|id| selected.contains(id))
        .or_else(|| selected.last().copied())
}

fn boxed(selected: &[MediaId], inside: Vec<MediaId>, toggle: bool) -> Vec<MediaId> {
    if !toggle {
        return inside;
    }
    let kept = selected.iter().filter(|id| !inside.contains(id)).copied();
    let mut out: Vec<MediaId> = kept.collect();
    out.extend(inside.into_iter().filter(|id| !selected.contains(id)));
    out
}

fn strip_kept() -> bool {
    crate::bridge::ask().pool_options().metadata
}

fn header_sort(column: usize, sort: PoolSort, descending: bool) -> Option<(PoolSort, bool)> {
    let by = match column {
        0 => PoolSort::Name,
        1 => PoolSort::Duration,
        2 => PoolSort::Date,
        _ => return None,
    };
    Some((by, by == sort && !descending))
}

fn bin_name(path: &str) -> &str {
    if path.is_empty() {
        "Master"
    } else {
        leaf(path)
    }
}

fn frame_at(rect: Rect, x: f32, frames: i64) -> i64 {
    let f = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    ((f64::from(f) * frames as f64) as i64).min((frames - 1).max(0))
}

fn strip_frames(slots: usize, frames: i64) -> Vec<i64> {
    (0..slots)
        .map(|i| ((i as f64 + 0.5) / slots as f64 * frames as f64) as i64)
        .collect()
}

fn scrub_frame(frame: i64, frames: i64, px: f32) -> i64 {
    let step = crate::controls::tiles::tile_step(frames as f64 / f64::from(px.max(1.0)));
    frame - frame.rem_euclid(step)
}

fn tile_key(ctx: &egui::Context, m: &Media, frame: i64, px: f32) -> Option<(bridge::TileKey, u32)> {
    let aspect = m.aspect()?;
    let height = crate::controls::tiles::tile_height(px * ctx.pixels_per_point());
    let width = (height as f32 * aspect).round().max(1.0) as u32;
    let key = bridge::TileKey {
        of: bridge::Tiled::Media(m.id),
        frame,
        height,
    };
    Some((key, width))
}

pub(crate) fn tile_picture(
    t: &dyn bridge::Strips,
    ctx: &egui::Context,
    p: &Project,
    m: &Media,
    frame: i64,
    px: f32,
    within: i64,
) -> Option<bridge::Picture> {
    let (key, width) = tile_key(ctx, m, frame, px)?;
    t.want(p, m, &key, width)
        .or_else(|| t.nearest(m.id, key.height, frame, within))
        .or_else(|| t.nearest_any_height(m.id, frame))
}

fn poster_frame(frames: i64) -> i64 {
    frames / POSTER_PART
}

fn strip_slots(width: f32, picture: f32) -> usize {
    (width / picture).ceil().max(1.0) as usize
}

fn near_view(view: Rangef) -> Rangef {
    view.expand(view.span())
}

fn no_pictures(painter: &egui::Painter, rect: Rect, m: &Media) {
    let text = if m.info.video.is_none() {
        "♪ audio"
    } else {
        "…"
    };
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(16.0),
        theme::colors().text_dim,
    );
}

fn corner_badge(painter: &egui::Painter, rect: Rect, glyph: &str) {
    let c = theme::colors();
    let icon = painter.layout_no_wrap(glyph.to_string(), egui::FontId::proportional(14.0), c.text);
    let r = Rect::from_min_size(
        Pos2::new(rect.left() + 3.0, rect.bottom() - icon.size().y - 5.0),
        icon.size() + vec2(6.0, 2.0),
    );
    painter.rect_filled(r, CornerRadius::same(2), c.panel_dark);
    painter.galley(r.min + vec2(3.0, 1.0), icon, c.text);
}

fn subtitle_card(painter: &egui::Painter, rect: Rect, m: &Media) {
    let Some(s) = &m.subtitles else { return };
    let c = theme::colors();
    let text = painter.layout(
        elide(&s.first.replace('\n', " "), 90),
        egui::FontId::proportional(12.0),
        c.text,
        rect.width() - 16.0,
    );
    painter.galley(rect.center() - text.size() / 2.0, text, c.text);
    corner_badge(painter, rect, egui_phosphor::regular::SUBTITLES);
}

fn font_card(painter: &egui::Painter, rect: Rect, m: &Media) {
    let Some(f) = &m.font else { return };
    let c = theme::colors();
    let sample = painter.layout_no_wrap("Aa".into(), egui::FontId::proportional(20.0), c.text);
    let detail = painter.layout_no_wrap(
        elide(&format!("{} · {}", f.family, f.style), 32),
        egui::FontId::proportional(11.0),
        c.text_dim,
    );
    let gap = 2.0;
    let total_h = sample.size().y + gap + detail.size().y;
    let top = rect.center().y - total_h / 2.0;
    painter.galley(
        Pos2::new(rect.center().x - sample.size().x / 2.0, top),
        sample,
        c.text,
    );
    painter.galley(
        Pos2::new(
            rect.center().x - detail.size().x / 2.0,
            top + total_h - detail.size().y,
        ),
        detail,
        c.text_dim,
    );
    corner_badge(painter, rect, egui_phosphor::regular::TEXT_AA);
}

fn font_template(m: &Media) -> Option<crate::panels::library::title_browser::Template> {
    let f = m.font.as_ref()?;
    let mut title = vidcut_project::model::Title::new("Title");
    title.style.font = Some(f.family.clone());
    Some(crate::panels::library::title_browser::Template {
        label: f.family.clone(),
        title,
        look: None,
        tip: format!("Add Title in {}", f.family),
    })
}

fn subtitle_frames(p: &Project, m: &Media) -> i64 {
    ((m.info.duration - m.info.start_time).max(0.0) * p.fps().as_f64()).round() as i64
}

fn marks(
    painter: &egui::Painter,
    rect: Rect,
    p: Option<&Project>,
    m: &Media,
    frames: i64,
    hovered: Option<i64>,
) {
    if frames <= 0 {
        return;
    }
    let x = |f: i64| rect.left() + rect.width() * (f as f32 / frames as f32);
    if let Some(p) = p
        && !m.marks.is_empty()
    {
        let a = x(m.marks.mark_in.map_or(0, |i| p.tape_frame(m, i)));
        let b = x(m.marks.mark_out.map_or(frames, |o| p.tape_frame(m, o)));
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(a, rect.bottom() - 4.0),
                Pos2::new(b, rect.bottom()),
            ),
            CornerRadius::ZERO,
            Color32::WHITE,
        );
    }
    if let Some(f) = hovered {
        painter.line_segment(
            [Pos2::new(x(f), rect.top()), Pos2::new(x(f), rect.bottom())],
            Stroke::new(1.0, theme::colors().playhead),
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinBar {
    Bins,
    Crumb(usize),
    SortLabel,
    Sort,
    Order,
}

fn sort_label(s: PoolSort) -> &'static str {
    match s {
        PoolSort::Added => "Added",
        PoolSort::Name => "Name",
        PoolSort::Duration => "Duration",
        PoolSort::Date => "Date",
        PoolSort::Timecode => "Timecode",
        PoolSort::Camera => "Camera",
        PoolSort::DateTime => "Date Time",
        PoolSort::Bin => "Bin",
        PoolSort::SceneShot => "Scene, Shot",
        PoolSort::ClipColor => "Clip Color",
        PoolSort::OnlineStatus => "Online Status",
    }
}

struct ProxyState {
    badge: &'static str,
    column: String,
    color: Color32,
}

fn proxy_state(m: &Media, lost: bool) -> Option<ProxyState> {
    let p = m.proxy.as_ref()?;
    Some(if lost {
        ProxyState {
            badge: "LOST PROXY",
            column: "file gone".into(),
            color: theme::colors().error,
        }
    } else if m.fresh_proxy().is_some() {
        ProxyState {
            badge: "PROXY",
            column: format!("{}x{}", p.width, p.height),
            color: theme::colors().ok,
        }
    } else {
        ProxyState {
            badge: "OLD PROXY",
            column: "out of date".into(),
            color: theme::colors().error,
        }
    })
}

impl Workspace {
    pub(crate) fn pool_takes_keys(&self) -> bool {
        self.pool.focus
            && match self.desk.page {
                Page::Audio => self.pages.opened(Page::Audio, GuiPanel::Media) == Some(true),
                Page::Effects | Page::Export => false,
                Page::Edit => self
                    .pages
                    .edit()
                    .visible(crate::pages::edit_page::EditLeft::Media),
                Page::Cut | Page::Color => self.desk.left == LeftTab::Pool,
            }
    }

    pub(crate) fn pool_panel(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        profiling::function_scope!();
        if self.pool.focus {
            let top = ui.max_rect();
            let line = egui::Rect::from_min_size(top.min, egui::vec2(top.width(), 2.0));
            ui.painter().rect_filled(line, 0.0, theme::colors().accent);
        }
        self.pool.hover = None;
        let prev_pool_hover = self.pool.hovered_media.take();
        self.pool.bins.targets.clear();
        self.pool.bins.area = Some(ui.max_rect());
        let press = ui.input(|i| i.pointer.press_origin().filter(|_| i.pointer.any_pressed()));
        let snap = self.snap.clone();
        let project = snap.project();
        let search_id = egui::Id::unique("pool-search");
        if !ui.ctx().memory(|m| m.has_focus(search_id)) && self.pool.search != snap.pool.search {
            self.pool.search = snap.pool.search.clone();
        }
        let live = self.live.clone();
        let search = |ui: &mut egui::Ui, text: &mut String| {
            let r = ui.add(
                egui::TextEdit::singleline(text)
                    .id(search_id)
                    .hint_text("Search")
                    .desired_width(f32::INFINITY),
            );
            if r.changed() {
                live.send(Envelope::new(Request::Media(MediaCommand::PoolSet(
                    PoolSet {
                        search: Some(text.clone()),
                        ..PoolSet::default()
                    },
                ))));
            }
        };
        let mut search_below = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Media").strong());
            let open = project.is_some();
            for (glyph, name, folder) in [
                (egui_phosphor::regular::FILE_PLUS, "Import Media", false),
                (
                    egui_phosphor::regular::FOLDER_PLUS,
                    "Import Media Folder",
                    true,
                ),
            ] {
                let b = egui::Button::new(RichText::new(glyph).size(14.0));
                let r = ui.add_enabled(open, b).on_hover_text(name);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, open, name));
                if r.clicked() {
                    match folder {
                        true => self.import_folder(),
                        false => self.import_media(),
                    }
                }
            }
            if let Some(p) = project {
                let mut on = p.settings.use_proxies;
                if ui.checkbox(&mut on, "Proxies").changed() {
                    self.send_request(Request::Project(ProjectCommand::ProjectSet(ProjectSet {
                        use_proxies: Some(on),
                        ..ProjectSet::default()
                    })));
                }
            }
            let missing = snap.missing.len();
            if missing > 0
                && ui
                    .button(
                        RichText::new(format!("Relink Media ({missing})"))
                            .color(theme::colors().error),
                    )
                    .clicked()
            {
                self.relink_missing(ui.ctx());
            }
            let on = snap.pool.view == PoolMode::Metadata;
            let cards = egui::Button::selectable(
                on,
                RichText::new(egui_phosphor::regular::IDENTIFICATION_CARD).size(14.0),
            );
            let cards = ui.add(cards).on_hover_text("Metadata");
            cards.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Metadata"));
            if cards.clicked() && !on {
                self.send_request(Request::Media(MediaCommand::PoolSet(PoolSet {
                    view: Some(PoolMode::Metadata),
                    ..PoolSet::default()
                })));
            }
            for (mode, name) in [
                (PoolMode::Thumbnail, "Grid"),
                (PoolMode::Filmstrip, "Filmstrip"),
                (PoolMode::List, "List"),
            ] {
                let on = snap.pool.view == mode;
                if ui.selectable_label(on, name).clicked() && !on {
                    self.send_request(Request::Media(MediaCommand::PoolSet(PoolSet {
                        view: Some(mode),
                        ..PoolSet::default()
                    })));
                }
            }
            let tag = egui::Button::selectable(
                self.pool.metadata_strip,
                RichText::new(egui_phosphor::regular::TAG).size(14.0),
            );
            if ui.add(tag).clicked() {
                self.pool.show_metadata_strip(!self.pool.metadata_strip);
            }
            let sync = egui::Button::new(
                RichText::new(egui_phosphor::regular::ARROWS_CLOCKWISE).size(14.0),
            );
            if ui.add(sync).on_hover_text("Sync Clips").clicked() {
                self.open_sync_clips(ui.ctx());
            }
            if ui.available_width() >= 120.0 {
                search(ui, &mut self.pool.search);
            } else {
                search_below = true;
            }
        });
        if search_below {
            search(ui, &mut self.pool.search);
        }
        if let Some(p) = project {
            self.bin_bar(ui, p);
            if self.pool.metadata_strip {
                self.metadata_strip(ui, p);
            }
        }
        ui.separator();
        let view = &snap.pool;
        let searching = !self.pool.search.is_empty();
        let (folders, media): (Vec<String>, Vec<&Media>) = match project {
            Some(p) => (
                p.bins
                    .iter()
                    .filter(|b| !searching && parent(b) == view.bin)
                    .cloned()
                    .collect(),
                shown_media(p, view, &self.pool.search),
            ),
            None => Default::default(),
        };
        if let Some(p) = project {
            (self.pool.bins.open).retain(|&id| can_expand(p, id));
        }
        let open = &self.pool.bins.open;
        let media: Vec<&Media> = match (project, snap.pool.view) {
            (Some(p), PoolMode::List) => (media.into_iter())
                .flat_map(|m| {
                    let shown = open.contains(&m.id);
                    std::iter::once(m).chain(p.clip_mattes(m.id).filter(move |_| shown))
                })
                .collect(),
            _ => media,
        };
        self.pool.bins.order = media.iter().map(|m| m.id).collect();
        let above = ui.cursor().min.y - ui.max_rect().min.y;
        self.pool.least = above + LIST_LEAST + self.pool.buttons;
        let height = (ui.available_height() - self.pool.buttons).max(0.0);
        let scroll = match snap.pool.view {
            PoolMode::List => egui::ScrollArea::both(),
            _ => egui::ScrollArea::vertical().horizontal_scroll_offset(0.0),
        };
        let shown = scroll
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                let background = ui.interact(
                    viewport.translate(ui.max_rect().min.to_vec2()),
                    ui.scope_id().with("background"),
                    Sense::click_and_drag(),
                );
                if let Some(p) = project {
                    background.context_menu(|ui| {
                        if ui.button("New Bin").clicked() {
                            self.send_request(Request::Media(MediaCommand::BinsAdd {
                                path: new_bin(p, &view.bin),
                            }));
                            ui.close();
                        }
                        if ui.button("Create New Timeline…").clicked() {
                            self.open_new_timeline(sheet_id);
                            ui.close();
                        }
                        if ui.button("Import Media…").clicked() {
                            self.import_media();
                            ui.close();
                        }
                        if ui.button("Import Media Folder…").clicked() {
                            self.import_folder();
                            ui.close();
                        }
                        if ui.button("Add Timeline Matte…").clicked() {
                            self.import_matte(None);
                            ui.close();
                        }
                    });
                }
                let mut items = false;
                if let Some(p) = project {
                    items = self.pooled_timelines(ui, p, sheet_id, &view.bin);
                    items |= self.pooled_compounds(ui, p, sheet_id, &view.bin);
                }
                if folders.is_empty() && media.is_empty() && !items {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| {
                        if searching {
                            ui.label(dim("Nothing matches"));
                        } else if !view.bin.is_empty() {
                            ui.label(dim("Empty bin. Drag clips here, or use Move to Bin."));
                        } else {
                            ui.label(dim(match snap.bindings.first(Action::Import) {
                                Some(key) => format!(
                                    "No media yet. Import with {key}, or `vidcut media add FILE…`"
                                ),
                                None => "No media yet. Use `vidcut media add FILE…`".to_string(),
                            }));
                            if ui.button("Import Media…").clicked() {
                                self.import_media();
                            }
                        }
                    });
                    return;
                }
                let Some(p) = project else { return };
                match snap.pool.view {
                    PoolMode::Thumbnail => self.grid(ui, viewport, p, sheet_id, &folders, &media),
                    PoolMode::Filmstrip => self.strips(ui, viewport, p, sheet_id, &folders, &media),
                    PoolMode::List => self.list(ui, viewport, p, sheet_id, &folders, &media),
                    PoolMode::Metadata => self.cards(ui, viewport, p, sheet_id, &folders, &media),
                }
                self.pool_box(ui, &background, &media);
            });
        if let Some(pos) = press {
            self.pool.focus = shown.inner_rect.contains(pos);
        }
        let top = ui.cursor().top();
        ui.separator();
        self.edit_buttons(sheet_id, ui);
        let buttons = ui.cursor().top() - top;
        if (buttons - self.pool.buttons).abs() > 0.5 {
            self.pool.buttons = buttons;
            ui.ctx().request_repaint();
        }
        self.rename_bin_window(ui.ctx());
        if self.pool.hovered_media != prev_pool_hover {
            ui.ctx().request_repaint();
        }
    }

    fn pooled_compounds(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        bin: &str,
    ) -> bool {
        let needle = self.pool.search.to_lowercase();
        let shown: Vec<_> = p
            .pool_compounds()
            .filter(|k| match needle.is_empty() {
                true => k.bin == bin,
                false => k.name.to_lowercase().contains(&needle),
            })
            .collect();
        let frame = ui.ctx().cumulative_frame_nr();
        if self
            .pool
            .compound_click
            .as_ref()
            .is_some_and(|c| c.frame + 1 < frame || !shown.iter().any(|k| k.id == c.id))
        {
            self.pool.compound_click = None;
        }
        if let Some(c) = &mut self.pool.compound_click {
            c.frame = frame;
        }
        if self
            .pool
            .compound_rename
            .as_ref()
            .is_some_and(|e| !shown.iter().any(|k| k.id == e.id))
        {
            self.pool.compound_rename = None;
        }
        if shown.is_empty() {
            return false;
        }
        let open_id = match p.compound_path.first().map(|c| c.target) {
            Some(CompoundTarget::Pooled { compound }) => Some(compound),
            _ => None,
        };
        let mut on_name = false;
        ui.horizontal_wrapped(|ui| {
            for k in shown {
                if self
                    .pool
                    .compound_rename
                    .as_ref()
                    .is_some_and(|e| e.id == k.id)
                {
                    self.compound_name_field(ui, k);
                    continue;
                }
                let on = open_id == Some(k.id);
                let frames = p.compound_frames(k);
                let length = p.length_timecode(frames);
                let label = match k.multicam {
                    true => format!(
                        "{} {}  {length}",
                        egui_phosphor::regular::SQUARES_FOUR,
                        k.name
                    ),
                    false => format!("{}  {length}", k.name),
                };
                let picked = self.pool.bins.selected_compounds.contains(&k.id);
                let r = ui
                    .selectable_label(on || picked, label)
                    .interact(Sense::click_and_drag());
                if r.clicked() {
                    on_name = true;
                    let cmd = ui.input(|i| i.modifiers.command);
                    if cmd {
                        if let Some(i) = self
                            .pool
                            .bins
                            .selected_compounds
                            .iter()
                            .position(|x| *x == k.id)
                        {
                            self.pool.bins.selected_compounds.remove(i);
                        } else {
                            self.pool.bins.selected_compounds.push(k.id);
                        }
                    } else {
                        self.pool.bins.selected_timelines.clear();
                        self.pool.bins.selected_compounds = vec![k.id];
                        self.pool.compound_name_clicked(ui, k, frame);
                    }
                }
                if r.double_clicked() {
                    self.pool.compound_click = None;
                    self.send_request(Request::Window(WindowCommand::ViewerLoad(ViewerLoad {
                        compound: Some(TimelineRef::Id(k.id)),
                        ..ViewerLoad::default()
                    })));
                }
                if r.drag_started()
                    && let Some(press) = r.ctx.input(|i| i.pointer.press_origin())
                {
                    self.pool.compound_click = None;
                    let (a, b) =
                        lookup::compound::host_span(p, k, lookup::compound::marked(p, sheet_id, k));
                    self.timeline
                        .start_compound_drag((k.id, false), &k.name, b - a, press);
                }
                r.context_menu(|ui| {
                    if ui.button("Open in Viewer").clicked() {
                        self.send_request(Request::Window(WindowCommand::ViewerLoad(ViewerLoad {
                            compound: Some(TimelineRef::Id(k.id)),
                            ..ViewerLoad::default()
                        })));
                        ui.close();
                    }
                    if ui.button("Open in Timeline").clicked() {
                        self.send_request(Request::Edit(EditCommand::CompoundOpen {
                            clip: None,
                            compound: Some(TimelineRef::Id(k.id)),
                        }));
                        ui.close();
                    }
                    if ui.button("Create Timeline Using Selected Clips…").clicked() {
                        let clips = self
                            .selected_timeline_sources(Some(timelines::Clicked::Compound(k.id)));
                        self.open_new_timeline_with(sheet_id, clips);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Append to Timeline").clicked() {
                        let source = SourceParams {
                            compound: Some(TimelineRef::Id(k.id)),
                            ..SourceParams::default()
                        };
                        self.send_request(Request::Edit(EditCommand::EditAppend {
                            source,
                            keep_marks: true,
                            across: false,
                        }));
                        ui.close();
                    }
                    if ui.button("Place at Playhead").clicked() {
                        let at = self.snap.player(crate::bridge::PlayerId::Timeline).position;
                        let mut place = EditOverwrite {
                            at: Some(TimeSpec::Frames(at)),
                            use_marks: false,
                            ..EditOverwrite::default()
                        };
                        place.source.compound = Some(TimelineRef::Id(k.id));
                        self.send_request(Request::Edit(EditCommand::EditOverwrite(place)));
                        ui.close();
                    }
                    let marked = !k.contents().marks.is_empty();
                    if ui
                        .add_enabled(marked, egui::Button::new("Clear In and Out"))
                        .clicked()
                    {
                        self.send_request(Request::Media(MediaCommand::MediaMarksClear {
                            media: None,
                            compound: Some(TimelineRef::Id(k.id)),
                            timeline: None,
                            part: None,
                        }));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Starting Timecode…").clicked() {
                        let drop = k.sheet.counts_drop_frame();
                        let tc = vidcut_project::time::format_timecode(
                            0,
                            k.sheet.fps,
                            k.sheet.start_tc,
                            drop,
                        );
                        self.pool.compound_tc =
                            Some(crate::panels::pool::compound::CompoundStartTc::new(
                                k.id,
                                &k.name,
                                tc,
                                k.sheet.fps,
                                drop,
                            ));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Delete").clicked() {
                        self.send_request(Request::Media(MediaCommand::MediaCompoundRemove {
                            compound: k.id,
                        }));
                        ui.close();
                    }
                });
            }
        });
        if !on_name && ui.input(|i| i.pointer.primary_clicked()) {
            self.pool.compound_click = None;
        }
        ui.separator();
        true
    }

    fn compound_name_field(&mut self, ui: &mut egui::Ui, k: &Compound) {
        let Some(mut edit) = self.pool.compound_rename.take() else {
            return;
        };
        let field = ui.add(egui::TextEdit::singleline(&mut edit.text).desired_width(160.0));
        if edit.focus {
            field.request_focus();
            edit.focus = false;
            self.pool.compound_rename = Some(edit);
            return;
        }
        if field.has_focus() {
            self.pool.compound_rename = Some(edit);
            return;
        }
        if !field.lost_focus() {
            return;
        }
        let name = edit.text.trim();
        let keep = !ui.input(|i| i.key_pressed(egui::Key::Escape));
        if keep && !name.is_empty() && name != k.name {
            self.send_request(Request::Edit(EditCommand::CompoundSet {
                clip: None,
                compound: Some(TimelineRef::Id(k.id)),
                name: Some(name.to_string()),
                start_tc: None,
            }));
        }
    }

    fn pool_box(&mut self, ui: &egui::Ui, background: &egui::Response, media: &[&Media]) {
        let content = ui.max_rect().min;
        if background.drag_started_by(egui::PointerButton::Primary)
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
        {
            self.pool.bins.boxing = Some(Boxing {
                from: press - content,
                toggle: ui.input(|i| i.modifiers.command),
            });
        }
        let Some(Boxing { from, toggle }) = self.pool.bins.boxing else {
            return;
        };
        let Some(pos) = ui.input(|i| i.pointer.latest_pos()) else {
            return;
        };
        let rect = Rect::from_two_pos(content + from, pos);
        if background.dragged() {
            crate::panels::timeline::paint::marquee(ui.painter(), rect);
            return;
        }
        self.pool.bins.boxing = None;
        if background.drag_stopped() {
            let inside = media
                .iter()
                .zip(&self.pool.bins.places)
                .filter(|(_, place)| place.intersects(rect))
                .map(|(m, _)| m.id)
                .collect();
            let selection = boxed(&self.snap.selection.media, inside, toggle);
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    media: Some(OneOrMany::Many(selection)),
                    ..SelectionSet::default()
                },
            )));
        }
    }

    pub(crate) fn chosen_media(&self) -> Option<MediaId> {
        chosen(self.pool.clicked, &self.snap.selection.media)
    }

    fn metadata_strip(&mut self, ui: &mut egui::Ui, p: &Project) {
        let m = self.chosen_media().and_then(|id| p.media(id).cloned());
        egui::Frame::new()
            .fill(theme::colors().panel_dark)
            .inner_margin(egui::Margin::symmetric(6, 4))
            .corner_radius(3)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let Some(m) = m else {
                    ui.label(dim("Select a clip to see its format"));
                    return;
                };
                ui.horizontal(|ui| {
                    if ui.small_button(egui_phosphor::regular::INFO).clicked() {
                        self.pool.open_clip_info(Some(m.id));
                    }
                    ui.label(RichText::new(elide(&m.name, 48)).strong());
                });
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (i, fact) in crate::panels::pool::clip_info::glance(&m)
                        .iter()
                        .enumerate()
                    {
                        if i > 0 {
                            ui.label(dim("·"));
                        }
                        ui.add(egui::Label::new(fact).extend());
                    }
                });
            });
    }

    fn bin_bar(&mut self, ui: &mut egui::Ui, p: &Project) {
        let view = self.snap.pool.clone();
        let mut levels = vec![("Master".to_string(), String::new())];
        for name in view.bin.split('/').filter(|s| !s.is_empty()) {
            let at = join(&levels[levels.len() - 1].1, name);
            levels.push((name.to_string(), at));
        }
        let last = levels.len() - 1;
        let left: Vec<BinBar> = std::iter::once(BinBar::Bins)
            .chain((0..last).map(BinBar::Crumb))
            .collect();
        let leaving: Vec<BinBar> = (0..last).map(BinBar::Crumb).collect();
        let row = crate::controls::row::Row {
            left: &left,
            fill: Some((BinBar::Crumb(last), egui::Align::Min)),
            right: &[BinBar::SortLabel, BinBar::Sort, BinBar::Order],
            leaving: &leaving,
            group: |_| 0,
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            self.fit_row(ui, row, |ws, ui, item| match item {
                BinBar::Bins => {
                    ui.menu_button("Bins", |ui| {
                        for (path, depth) in bin_list(p) {
                            let text = format!("{}{}", "    ".repeat(depth), bin_name(&path));
                            if ui.selectable_label(view.bin == path, text).clicked() {
                                ws.send_request(Request::Media(MediaCommand::PoolSet(PoolSet {
                                    bin: Some(path),
                                    ..PoolSet::default()
                                })));
                                ui.close();
                            }
                        }
                        ui.separator();
                        if ui.button("New Bin").clicked() {
                            ws.send_request(Request::Media(MediaCommand::BinsAdd {
                                path: new_bin(p, &view.bin),
                            }));
                            ui.close();
                        }
                    })
                    .response
                }
                BinBar::Crumb(i) => {
                    let (name, at) = &levels[i];
                    ui.horizontal(|ui| {
                        if i > 0 && !egui::containers::menu::is_in_menu(ui) {
                            ui.label(dim("›"));
                        }
                        let here = *at == view.bin;
                        let text = if here {
                            RichText::new(name).strong()
                        } else {
                            RichText::new(name)
                        };
                        let r = ui.add(egui::Button::new(text).frame(false).truncate());
                        if !ui.is_sizing_pass() {
                            ws.drop_highlight(ui, r.rect, at);
                        }
                        if r.clicked() && !here {
                            ws.send_request(Request::Media(MediaCommand::PoolSet(PoolSet {
                                bin: Some(at.clone()),
                                ..PoolSet::default()
                            })));
                        }
                    })
                    .response
                }
                BinBar::SortLabel => ui.label(dim("Sort")),
                BinBar::Sort => {
                    let mut sort = view.sort;
                    let r = egui::ComboBox::from_id_salt("pool-sort")
                        .selected_text(sort_label(sort))
                        .width(100.0)
                        .show_ui(ui, |ui| {
                            for s in [
                                PoolSort::Added,
                                PoolSort::Name,
                                PoolSort::Duration,
                                PoolSort::Date,
                                PoolSort::Timecode,
                                PoolSort::Camera,
                                PoolSort::DateTime,
                                PoolSort::Bin,
                                PoolSort::SceneShot,
                                PoolSort::ClipColor,
                                PoolSort::OnlineStatus,
                            ] {
                                ui.selectable_value(&mut sort, s, sort_label(s));
                            }
                        })
                        .response;
                    if sort != view.sort {
                        ws.send_request(Request::Media(MediaCommand::PoolSet(PoolSet {
                            sort: Some(sort),
                            ..PoolSet::default()
                        })));
                    }
                    r
                }
                BinBar::Order => {
                    let arrow = if view.descending { "⬇" } else { "⬆" };
                    let r = ui.small_button(arrow);
                    if r.clicked() {
                        ws.send_request(Request::Media(MediaCommand::PoolSet(PoolSet {
                            descending: Some(!view.descending),
                            ..PoolSet::default()
                        })));
                    }
                    r
                }
            });
        });
    }

    pub(crate) fn bin_drag_label(&self) -> Option<String> {
        self.timeline
            .dragged_bin()
            .map(|path| elide(leaf(path), 30))
    }

    fn drop_highlight(&mut self, ui: &egui::Ui, rect: Rect, bin: &str) {
        self.pool.bins.targets.push((rect, bin.to_string()));
        let over = ui
            .input(|i| i.pointer.latest_pos())
            .is_some_and(|p| rect.contains(p));
        let show = if let Some(from) = self.timeline.dragged_bin() {
            bin_drop_to(from, bin).is_some()
        } else {
            self.timeline.dragging_media()
        };
        if over && show {
            ui.painter().rect_stroke(
                rect.expand(1.0),
                CornerRadius::same(3),
                Stroke::new(2.0, theme::colors().accent),
                egui::StrokeKind::Inside,
            );
        }
    }

    fn grid(
        &mut self,
        ui: &mut egui::Ui,
        viewport: Rect,
        p: &Project,
        sheet_id: &SheetId,
        folders: &[String],
        media: &[&Media],
    ) {
        let origin = ui.cursor().min;
        let per_row = per_row(ui.available_width());
        let count = folders.len() + media.len();
        let rows = count.div_ceil(per_row);
        let step = TILE_FULL + Vec2::splat(TILE_GAP);
        let top = origin.y - ui.max_rect().top();
        let place = |k: usize| {
            let at = vec2((k % per_row) as f32 * step.x, (k / per_row) as f32 * step.y);
            Rect::from_min_size(origin + at, TILE_FULL)
        };
        let visible = shown(viewport.y_range(), top, step.y, rows);
        for row in visible.clone() {
            for k in row * per_row..((row + 1) * per_row).min(count) {
                let rect = place(k);
                match k.checked_sub(folders.len()) {
                    None => self.folder_tile(ui, rect, p, &folders[k]),
                    Some(i) => self.tile(sheet_id, ui, rect, media[i]),
                }
            }
        }
        let cells = |row: usize| {
            let at = |k: usize| k.min(count).saturating_sub(folders.len());
            &media[at(row * per_row)..at((row + 1) * per_row)]
        };
        let seen: Vec<&Media> = visible.clone().flat_map(cells).copied().collect();
        let near: Vec<&Media> = shown(near_view(viewport.y_range()), top, step.y, rows)
            .filter(|row| !visible.contains(row))
            .flat_map(cells)
            .copied()
            .collect();
        self.preload(ui.ctx(), &seen, &near, TILE);
        self.pool.bins.places = (folders.len()..count).map(place).collect();
        let size = vec2(per_row.min(count) as f32, rows as f32) * step - Vec2::splat(TILE_GAP);
        ui.expand_to_include_rect(Rect::from_min_size(origin, size));
    }

    fn strips(
        &mut self,
        ui: &mut egui::Ui,
        viewport: Rect,
        p: &Project,
        sheet_id: &SheetId,
        folders: &[String],
        media: &[&Media],
    ) {
        for b in folders {
            self.folder_row(ui, p, sheet_id, b);
        }
        let origin = ui.cursor().min;
        let size = vec2(ui.available_width(), STRIP_HEIGHT + HEADER);
        let gap = ui.spacing().item_spacing.y;
        let top = origin.y - ui.max_rect().top();
        let place =
            |i: usize| Rect::from_min_size(origin + vec2(0.0, i as f32 * (size.y + gap)), size);
        let visible = shown(viewport.y_range(), top, size.y + gap, media.len());
        for i in visible.clone() {
            self.filmstrip(sheet_id, ui, place(i), media[i]);
            self.pool_thumbs(media[i], true);
        }
        for i in shown(
            near_view(viewport.y_range()),
            top,
            size.y + gap,
            media.len(),
        ) {
            if !visible.contains(&i) {
                self.preload_strip(ui.ctx(), media[i], size.x);
            }
        }
        self.pool.bins.places = (0..media.len()).map(place).collect();
        if !media.is_empty() {
            let height = media.len() as f32 * (size.y + gap) - gap;
            ui.expand_to_include_rect(Rect::from_min_size(origin, vec2(size.x, height)));
        }
    }

    fn folder_tile(&mut self, ui: &mut egui::Ui, rect: Rect, p: &Project, path: &str) {
        let resp = ui.interact(
            rect,
            ui.scope_id().with(("bin", path)),
            Sense::click_and_drag(),
        );
        let picture = Rect::from_min_size(rect.min, TILE);
        let painter = ui.painter_at(rect);
        painter.rect_filled(picture, CornerRadius::same(3), theme::colors().track);
        let color = Color32::from_rgb(150, 132, 92);
        let body = Rect::from_center_size(picture.center() + vec2(0.0, 4.0), vec2(64.0, 42.0));
        let tab = Rect::from_min_size(body.min - vec2(0.0, 7.0), vec2(26.0, 9.0));
        painter.rect_filled(tab, CornerRadius::same(2), color);
        painter.rect_filled(body, CornerRadius::same(3), color);
        let count = p.pool_media().filter(|m| within(&m.bin, path)).count();
        for (y, text, color) in [
            (2.0, elide(leaf(path), 28), theme::colors().text),
            (16.0, format!("{count} clip(s)"), theme::colors().text_dim),
        ] {
            painter.text(
                Pos2::new(picture.left(), picture.bottom() + y),
                egui::Align2::LEFT_TOP,
                text,
                egui::FontId::proportional(12.0),
                color,
            );
        }
        self.drop_highlight(ui, picture, path);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, leaf(path)));
        self.bin_interaction(&resp, path);
    }

    fn folder_row(&mut self, ui: &mut egui::Ui, p: &Project, sheet_id: &SheetId, path: &str) {
        let count = p.pool_media().filter(|m| within(&m.bin, path)).count();
        let used = self
            .project_shared()
            .map(|proj| self.pool.bins.usage_map(sheet_id, &proj))
            .unwrap_or_default();
        let used_clips: usize = p
            .pool_media()
            .filter(|m| within(&m.bin, path))
            .map(|m| used.get(&m.id).copied().unwrap_or(0))
            .sum();
        let label = if used_clips > 0 {
            format!(
                "📁 {}   {count} item(s) · {used_clips} used",
                elide(leaf(path), 54)
            )
        } else {
            format!("📁 {}   {count} clip(s)", elide(leaf(path), 60))
        };
        let r = ui.selectable_label(false, label).interact(Sense::drag());
        self.drop_highlight(ui, r.rect, path);
        self.bin_interaction(&r, path);
    }

    fn bin_interaction(&mut self, resp: &egui::Response, path: &str) {
        if resp.drag_started()
            && let Some(press) = resp.ctx.input(|i| i.pointer.press_origin())
        {
            self.timeline.start_bin_drag(path, press);
            resp.ctx.request_repaint();
            return;
        }
        if resp.double_clicked() {
            self.send_request(Request::Media(MediaCommand::PoolSet(PoolSet {
                bin: Some(path.to_string()),
                ..PoolSet::default()
            })));
        }
        resp.context_menu(|ui| {
            if ui.button("Open").clicked() {
                self.send_request(Request::Media(MediaCommand::PoolSet(PoolSet {
                    bin: Some(path.to_string()),
                    ..PoolSet::default()
                })));
                ui.close();
            }
            if ui.button("Rename Bin…").clicked() {
                self.pool.bins.rename = Some(Rename {
                    path: path.to_string(),
                    name: leaf(path).to_string(),
                    focus: true,
                    new: false,
                });
                ui.close();
            }
            if ui.button("Delete Bin").clicked() {
                self.send_request(Request::Media(MediaCommand::BinsRemove {
                    path: path.to_string(),
                }));
                ui.close();
            }
        });
    }

    fn rename_bin_window(&mut self, ctx: &egui::Context) {
        let Some(r) = &mut self.pool.bins.rename else {
            return;
        };
        let Some(apply) = crate::controls::dialog::name_window(
            ctx,
            crate::controls::dialog::NamePrompt {
                title: if r.new { "New Bin" } else { "Rename Bin" },
                form_id: "bin-form",
                ok: if r.new { "Create" } else { "Rename" },
                empty_why: Some("Name it first"),
            },
            &mut r.name,
            &mut r.focus,
            |_, _| {},
        ) else {
            return;
        };
        let name = r.name.trim();
        if apply && !name.is_empty() {
            let to = join(parent(&r.path), name);
            if r.new {
                self.send_request(Request::Media(MediaCommand::BinsAdd { path: to }));
            } else if to != r.path {
                let path = r.path.clone();
                self.send_request(Request::Media(MediaCommand::BinsRename { path, to }));
            }
        }
        self.pool.bins.rename = None;
    }

    pub(crate) fn new_bin(&mut self) {
        if let Some(p) = self.project() {
            let path = new_bin(p, &self.snap.pool.bin);
            self.pool.bins.rename = Some(Rename {
                name: leaf(&path).to_string(),
                path,
                focus: true,
                new: true,
            });
        }
    }

    fn tile_picture(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        picture: Rect,
        m: &Media,
        frames: i64,
        hovered_frame: Option<i64>,
    ) {
        painter.rect_filled(picture, CornerRadius::same(3), theme::colors().track);
        if let Some(f) = hovered_frame {
            self.pool.hover = Some(crate::panels::pool::PoolHover::Media(
                m.id,
                self.clip_frame(m, f),
            ));
        }
        match m.aspect() {
            _ if m.subtitles.is_some() => subtitle_card(painter, picture, m),
            _ if m.is_font() => font_card(painter, picture, m),
            Some(aspect) => {
                let r = fit(picture, aspect);
                let poster = poster_frame(frames);
                let shown = hovered_frame
                    .and_then(|f| {
                        let f = scrub_frame(f, frames, picture.width());
                        self.pool_picture(ui.ctx(), m, f, r.height(), 0)
                    })
                    .or_else(|| self.pool_picture(ui.ctx(), m, poster, r.height(), 0));
                match shown {
                    Some(shown) => {
                        tiles::paint(&shown, painter, r, Color32::WHITE);
                    }
                    None => no_pictures(painter, picture, m),
                }
            }
            None if ui.is_rect_visible(picture) => self.sound(painter, picture, m),
            None => no_pictures(painter, picture, m),
        }
        marks(painter, picture, self.project(), m, frames, hovered_frame);
        if let Some(color) = m.color.as_deref().and_then(theme::clip_color) {
            painter.circle_filled(picture.right_bottom() + vec2(-9.0, -11.0), 4.5, color);
        }
    }

    fn clip_frame(&self, m: &Media, f: i64) -> i64 {
        self.project().map_or(f, |p| p.clip_frame_at(m, f as f64))
    }

    fn tile_time(&self, m: &Media, hovered: Option<i64>) -> String {
        let Some(p) = self.project() else {
            return self.src_tc(hovered.unwrap_or(0));
        };
        let f = match hovered {
            Some(f) => p.clip_frame_at(m, f as f64),
            None => p.clip_frames(m),
        };
        p.clip_timecode(m, f)
    }

    fn cues_text(&self, m: &Media) -> Option<String> {
        if let Some(f) = &m.font {
            return Some(format!("{} · {}", f.family, f.style));
        }
        let (s, p) = (m.subtitles.as_ref()?, self.project()?);
        let length = self.src_tc(subtitle_frames(p, m));
        Some(format!("{} cues · {length}", s.cues))
    }

    fn cards(
        &mut self,
        ui: &mut egui::Ui,
        viewport: Rect,
        p: &Project,
        sheet_id: &SheetId,
        folders: &[String],
        media: &[&Media],
    ) {
        for b in folders {
            self.folder_row(ui, p, sheet_id, b);
        }
        let origin = ui.cursor().min;
        let top = origin.y - ui.max_rect().top();
        let width = ui.available_width();
        let per_row = cards_per_row(width);
        let size = vec2(
            (width - (per_row - 1) as f32 * TILE_GAP) / per_row as f32,
            CARD_HEIGHT,
        );
        let step = size + Vec2::splat(TILE_GAP);
        let sort = self.snap.pool.sort;
        let clusters: Vec<Option<String>> = media.iter().map(|m| cluster(sort, m)).collect();
        self.pool.bins.places.clear();
        let mut y = 0.0;
        let mut first = 0;
        let (mut seen, mut near): (Vec<&Media>, Vec<&Media>) = (Vec::new(), Vec::new());
        for run in clusters.chunk_by(|a, b| a == b) {
            if let Some(name) = &run[0] {
                ui.painter().text(
                    origin + vec2(0.0, y + 4.0),
                    egui::Align2::LEFT_TOP,
                    name,
                    egui::FontId::proportional(14.0),
                    theme::colors().text,
                );
                y += CLUSTER_HEADING;
            }
            let rows = run.len().div_ceil(per_row);
            let place = |i: usize| {
                let at = vec2(
                    (i % per_row) as f32 * step.x,
                    y + (i / per_row) as f32 * step.y,
                );
                Rect::from_min_size(origin + at, size)
            };
            let visible = shown(viewport.y_range(), top + y, step.y, rows);
            for row in shown(near_view(viewport.y_range()), top + y, step.y, rows) {
                let cells = row * per_row..((row + 1) * per_row).min(run.len());
                if !visible.contains(&row) {
                    near.extend(cells.map(|i| media[first + i]));
                    continue;
                }
                for i in cells {
                    self.card(sheet_id, ui, place(i), media[first + i]);
                    seen.push(media[first + i]);
                }
            }
            self.pool.bins.places.extend((0..run.len()).map(place));
            first += run.len();
            y += rows as f32 * step.y;
        }
        self.preload(ui.ctx(), &seen, &near, CARD_PICTURE);
        if y > 0.0 {
            ui.expand_to_include_rect(Rect::from_min_size(origin, vec2(width, y - TILE_GAP)));
        }
    }

    fn card(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, rect: Rect, m: &Media) {
        let resp = ui.interact(
            rect,
            ui.scope_id().with(("media", &m.id)),
            Sense::click_and_drag(),
        );
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(3), ui.visuals().faint_bg_color);
        let picture = Rect::from_min_size(rect.min + Vec2::splat(CARD_MARGIN), CARD_PICTURE);
        let frames = self.project().map_or(0, |p| p.media_frames(m));
        let hovered_frame = resp
            .hover_pos()
            .filter(|pos| picture.contains(*pos))
            .map(|pos| frame_at(picture, pos.x, frames));
        self.tile_picture(ui, &painter, picture, m, frames, hovered_frame);
        self.outline(&painter, rect, m);
        self.badges(&painter, picture, m);
        let start = m.info.timecode.as_ref().map_or_else(
            || self.src_tc(0),
            crate::panels::pool::clip_info::start_label,
        );
        let title = main_description(self.snap.pool.sort, m, &start);
        let left = picture.right() + CARD_MARGIN;
        let room = rect.right() - CARD_MARGIN - left;
        let at = |y: f32| rect.top() + y;
        let (text, dim) = (theme::colors().text, theme::colors().text_dim);
        let line = Stroke::new(1.0, theme::colors().panel_dark);
        painter.galley(
            Pos2::new(left, at(CARD_MARGIN)),
            one_line(&painter, title, 14.0, text, room),
            text,
        );
        let x = Rangef::new(left, left + room);
        for y in CARD_LINES {
            painter.hline(x, at(y), line);
        }
        let row = |y: f32, cells: &[String]| card_row(&painter, x, at(y + 4.0), cells, dim);
        let name = m.name.clone();
        match self.cues_text(m) {
            Some(cues) => {
                row(CARD_LINES[0], &[cues]);
                row(CARD_LINES[2], &[name]);
            }
            None => {
                let note =
                    |value: &Option<String>| value.clone().unwrap_or_else(|| NO_VALUE.to_string());
                let camera = m.camera.as_ref().map(|name| format!("Cam {name}"));
                row(CARD_LINES[0], &[start, note(&m.created), note(&camera)]);
                let scene = scene_shot_take(m).map(|cell| note(&cell));
                row(CARD_LINES[1], &scene);
                row(CARD_LINES[2], &[name, note(&m.comment)]);
            }
        }
        self.media_interaction(sheet_id, &resp, m);
    }

    fn tile(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, rect: Rect, m: &Media) {
        let resp = ui.interact(
            rect,
            ui.scope_id().with(("media", &m.id)),
            Sense::click_and_drag(),
        );
        let picture = Rect::from_min_size(rect.min, TILE);
        let painter = ui.painter_at(rect);
        let frames = self.project().map_or(0, |p| p.media_frames(m));
        let hovered_frame = resp.hover_pos().map(|pos| frame_at(picture, pos.x, frames));
        self.tile_picture(ui, &painter, picture, m, frames, hovered_frame);
        self.outline(&painter, picture, m);
        self.badges(&painter, picture, m);
        let label = |pos: Pos2, text: String, color: Color32| {
            painter.text(
                pos,
                egui::Align2::LEFT_TOP,
                text,
                egui::FontId::proportional(12.0),
                color,
            )
        };
        label(
            Pos2::new(picture.left(), picture.bottom() + 2.0),
            elide(&m.name, 28),
            theme::colors().text,
        );
        let second = self
            .cues_text(m)
            .unwrap_or_else(|| self.tile_time(m, hovered_frame));
        label(
            Pos2::new(picture.left(), picture.bottom() + 16.0),
            second,
            theme::colors().text_dim,
        );
        self.media_interaction(sheet_id, &resp, m);
        if resp.hovered() || ui.rect_contains_pointer(picture) {
            let at = Rect::from_min_size(
                picture.right_bottom() + vec2(-40.0, -22.0),
                vec2(20.0, 18.0),
            );
            if ui
                .put(at, egui::Button::new(egui_phosphor::regular::INFO).small())
                .clicked()
            {
                self.pool.open_clip_info(Some(m.id));
            }
        }
    }

    fn filmstrip(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, rect: Rect, m: &Media) {
        let width = rect.width();
        let resp = ui.interact(
            rect,
            ui.scope_id().with(("media", &m.id)),
            Sense::click_and_drag(),
        );
        let header = Rect::from_min_size(rect.min, vec2(width, HEADER - 2.0));
        let film = Rect::from_min_max(Pos2::new(rect.left(), header.bottom() + 2.0), rect.max);
        let painter = ui.painter_at(rect);
        let frames = self.project().map_or(0, |p| p.media_frames(m));
        let hovered_frame = resp.hover_pos().map(|pos| frame_at(film, pos.x, frames));
        if let Some(f) = hovered_frame {
            self.pool.hover = Some(crate::panels::pool::PoolHover::Media(
                m.id,
                self.clip_frame(m, f),
            ));
        }
        if let Some(color) = m.color.as_deref().and_then(theme::clip_color) {
            painter.rect_filled(header, CornerRadius::same(2), color.gamma_multiply(0.6));
        }
        let font = egui::FontId::proportional(12.0);
        let time = self
            .cues_text(m)
            .unwrap_or_else(|| self.tile_time(m, hovered_frame));
        let time = painter.layout_no_wrap(time, font.clone(), theme::colors().text_dim);
        let room = ((width - time.size().x - 16.0) / 6.5).max(3.0) as usize;
        let name = painter.layout_no_wrap(elide(&m.name, room), font, theme::colors().text);
        let y = header.center().y;
        painter.galley(
            Pos2::new(header.left() + 4.0, y - name.size().y / 2.0),
            name,
            theme::colors().text,
        );
        painter.galley(
            Pos2::new(
                header.right() - time.size().x - 4.0,
                y - time.size().y / 2.0,
            ),
            time,
            theme::colors().text_dim,
        );
        painter.rect_filled(film, CornerRadius::same(3), theme::colors().track);
        match m.aspect() {
            _ if !ui.is_rect_visible(rect) => {}
            _ if m.subtitles.is_some() => subtitle_card(&painter, film, m),
            _ if m.is_font() => font_card(&painter, film, m),
            Some(aspect) => {
                let w = film.height() * aspect;
                let slots = strip_slots(film.width(), w);
                let mut at = strip_frames(slots, frames);
                let mut within = vec![frames / slots as i64 / 2; slots];
                if let (Some(f), Some(pos)) = (hovered_frame, resp.hover_pos()) {
                    let slot = (((pos.x - film.left()) / w) as usize).min(slots - 1);
                    at[slot] = scrub_frame(f, frames, film.width());
                    within[slot] = 0;
                }
                let mut drawn = false;
                for (i, f) in at.into_iter().enumerate() {
                    let r = Rect::from_min_size(
                        film.min + vec2(i as f32 * w, 0.0),
                        vec2(w, film.height()),
                    );
                    if let Some(shown) = self.pool_picture(ui.ctx(), m, f, r.height(), within[i]) {
                        tiles::paint(&shown, &painter, r, Color32::WHITE);
                        drawn = true;
                    }
                }
                if !drawn {
                    no_pictures(&painter, film, m);
                }
            }
            None => self.sound(&painter, film, m),
        }
        marks(&painter, film, self.project(), m, frames, hovered_frame);
        self.outline(&painter, film, m);
        self.badges(&painter, film, m);
        self.media_interaction(sheet_id, &resp, m);
    }

    fn pool_picture(
        &self,
        ctx: &egui::Context,
        m: &Media,
        frame: i64,
        px: f32,
        within: i64,
    ) -> Option<bridge::Picture> {
        tile_picture(
            self.desk.tiles.as_deref()?,
            ctx,
            self.project()?,
            m,
            frame,
            px,
            within,
        )
    }

    fn pool_ahead(&self, ctx: &egui::Context, m: &Media, frame: i64, px: f32) {
        let (Some(p), Some(t)) = (self.project(), self.desk.tiles.as_ref()) else {
            return;
        };
        if let Some((key, width)) = tile_key(ctx, m, frame, px) {
            t.prefetch(p, m, &key, width);
        }
    }

    fn pool_thumbs(&self, m: &Media, shows: bool) {
        if let (Some(p), Some(t)) = (self.project(), self.desk.tiles.as_ref())
            && self.snap.thumbs.contains(&m.id)
        {
            t.thumbs(p, m, shows);
        }
    }

    fn preload(&self, ctx: &egui::Context, seen: &[&Media], near: &[&Media], cell: Vec2) {
        let Some(p) = self.project() else { return };
        let picture = Rect::from_min_size(Pos2::ZERO, cell);
        let px = |m: &Media| m.aspect().map_or(cell.y, |a| fit(picture, a).height());
        for m in seen {
            self.pool_thumbs(m, true);
        }
        for m in near {
            self.pool_thumbs(m, false);
        }
        for m in near {
            let poster = poster_frame(p.media_frames(m));
            self.pool_ahead(ctx, m, poster, px(m));
        }
    }

    fn preload_strip(&self, ctx: &egui::Context, m: &Media, width: f32) {
        self.pool_thumbs(m, false);
        let (Some(p), Some(aspect)) = (self.project(), m.aspect()) else {
            return;
        };
        let slots = strip_slots(width, STRIP_HEIGHT * aspect);
        for f in strip_frames(slots, p.media_frames(m)) {
            self.pool_ahead(ctx, m, f, STRIP_HEIGHT);
        }
    }

    fn sound(&self, painter: &egui::Painter, rect: Rect, m: &Media) {
        let (Some(w), Some(p)) = (self.snap.waveforms.get(&m.id), self.project()) else {
            return no_pictures(painter, rect, m);
        };
        let secs = p.fps().frames_to_secs(p.media_frames(m));
        let origin = m.origin();
        let per_px = secs / f64::from(rect.width().max(1.0));
        painter.rect_filled(rect, CornerRadius::same(3), theme::colors().audio);
        crate::controls::waveform::wave_columns(
            painter,
            rect,
            self.timeline.options().waveform_style,
            |x| {
                let t = origin + f64::from(x - rect.left()) * per_px;
                w.column(t, t + per_px)
            },
        );
    }

    fn outline(&self, painter: &egui::Painter, rect: Rect, m: &Media) {
        let selected = self.snap.selection.media.contains(&m.id);
        let open = self.snap.source_at().map(|(id, _)| id) == Some(m.id);
        let border = if selected {
            Stroke::new(2.0, theme::colors().accent)
        } else if open {
            Stroke::new(1.0, theme::colors().text_dim)
        } else {
            Stroke::NONE
        };
        painter.rect_stroke(
            rect,
            CornerRadius::same(3),
            border,
            egui::StrokeKind::Inside,
        );
    }

    fn badges(&self, painter: &egui::Painter, rect: Rect, m: &Media) {
        let badge = |text: &str, color: Color32, right: bool| {
            let galley =
                painter.layout_no_wrap(text.to_string(), egui::FontId::proportional(10.0), color);
            let x = if right {
                rect.right() - galley.size().x - 8.0
            } else {
                rect.left() + 3.0
            };
            let r = Rect::from_min_size(
                Pos2::new(x, rect.top() + 3.0),
                galley.size() + vec2(6.0, 2.0),
            );
            painter.rect_filled(r, CornerRadius::same(2), theme::colors().panel_dark);
            painter.galley(r.min + vec2(3.0, 1.0), galley, color);
        };
        let missing = self.snap.missing.contains(&m.id);
        if missing {
            badge("MISSING", theme::colors().error, false);
        }
        let lost = self.snap.lost_proxies.contains_key(&m.id);
        let proxy = proxy_state(m, lost);
        if let Some(px) = &proxy {
            badge(px.badge, px.color, true);
        }
        if self.project().is_some_and(|p| p.group_of(m.id).is_some()) {
            let top = if proxy.is_some() { 20.0 } else { 3.0 };
            let at = Pos2::new(rect.right() - 20.0, rect.top() + top);
            painter.text(
                at,
                egui::Align2::LEFT_TOP,
                egui_phosphor::regular::ARROWS_CLOCKWISE,
                egui::FontId::proportional(13.0),
                Color32::from_rgb(90, 170, 240),
            );
        }
        let matte = m.matte.is_some()
            || (self.project()).is_some_and(|p| p.clip_mattes(m.id).next().is_some());
        if matte {
            let galley = painter.layout_no_wrap(
                egui_phosphor::regular::SELECTION_BACKGROUND.to_string(),
                egui::FontId::proportional(12.0),
                theme::colors().text,
            );
            let size = galley.size() + vec2(6.0, 2.0);
            let r = Rect::from_min_size(rect.right_bottom() - size - vec2(3.0, 5.0), size);
            painter.rect_filled(r, CornerRadius::same(2), theme::colors().panel_dark);
            painter.galley(r.min + vec2(3.0, 1.0), galley, theme::colors().text);
        }
        let transcribed = self.snap.transcribed.contains(&m.id);
        if transcribed {
            let galley = painter.layout_no_wrap(
                egui_phosphor::regular::CHAT_TEXT.to_string(),
                egui::FontId::proportional(12.0),
                theme::colors().text,
            );
            let r = Rect::from_min_size(
                Pos2::new(rect.left() + 3.0, rect.bottom() - galley.size().y - 5.0),
                galley.size() + vec2(6.0, 2.0),
            );
            painter.rect_filled(r, CornerRadius::same(2), theme::colors().panel_dark);
            painter.galley(r.min + vec2(3.0, 1.0), galley, theme::colors().text);
        }
    }

    fn list(
        &mut self,
        ui: &mut egui::Ui,
        viewport: Rect,
        p: &Project,
        sheet_id: &SheetId,
        folders: &[String],
        media: &[&Media],
    ) {
        let Some(project) = self.project_shared() else {
            return;
        };
        let usage = self.pool.bins.usage_map(sheet_id, &project);
        let (bin, search) = (self.snap.pool.bin.clone(), self.pool.search.clone());
        let sort = (self.snap.pool.sort, self.snap.pool.descending);
        let open_now = self.pool.bins.open.clone();
        let scale = ui.ctx().pixels_per_point();
        let measured_for = |l: &&ListLayout| {
            Arc::ptr_eq(&l.project, &project)
                && l.bin == bin
                && l.search == search
                && l.sort == sort
                && l.open == open_now
                && l.scale == scale
        };
        let fresh = self
            .pool
            .bins
            .list
            .as_ref()
            .filter(measured_for)
            .map(|l| l.sizes);
        let sizes = fresh
            .or_else(|| self.pool.bins.list.as_ref().map(|l| l.sizes))
            .unwrap_or_else(|| ListSizes::least(ui));
        let origin = ui.cursor().min;
        let top = origin.y - ui.max_rect().top();
        let mut flat: Vec<ListRow<'_>> = Vec::with_capacity(1 + folders.len() + media.len());
        flat.push(ListRow::Header);
        flat.extend(folders.iter().map(|b| ListRow::Bin(b)));
        for &m in media {
            flat.push(ListRow::Media(m));
            if m.info.audio.len() > 1 && open_now.contains(&m.id) {
                for s in 0..m.info.audio.len() {
                    flat.push(ListRow::AudioStream(m, s));
                }
            }
        }
        let width =
            sizes.columns.iter().sum::<f32>() + (LIST_COLUMNS.len() - 1) as f32 * LIST_GAP.x;
        let mut y_acc = 0.0f32;
        let mut positioned: Vec<(usize, f32, f32, ListRow<'_>)> = Vec::with_capacity(flat.len());
        self.pool.bins.places.clear();
        for (idx, row) in flat.into_iter().enumerate() {
            let h = sizes.rows[row.kind()];
            if matches!(row, ListRow::Media(_)) {
                self.pool.bins.places.push(Rect::from_min_size(
                    origin + vec2(0.0, y_acc),
                    vec2(width, h),
                ));
            }
            positioned.push((idx, y_acc, h, row));
            y_acc += h + LIST_GAP.y;
        }
        let total_h = (y_acc - LIST_GAP.y).max(0.0);
        let view = viewport.y_range();
        let mut measured = ListSizes::least(ui);
        for (r, y, height, row) in positioned {
            let screen_top = top + y;
            if fresh.is_some() && (screen_top + height < view.min || screen_top > view.max) {
                continue;
            }
            let kind = row.kind();
            let at = origin + vec2(0.0, y);
            if r % 2 == 1 {
                let stripe = Rect::from_min_size(at, vec2(width, height));
                let stripe = stripe.expand2(vec2(2.0, LIST_GAP.y / 2.0));
                ui.painter()
                    .rect_filled(stripe, 2.0, ui.visuals().faint_bg_color);
            }
            let mut x = at.x;
            for (c, column) in sizes.columns.iter().enumerate() {
                let cell = Rect::from_min_size(pos2(x, at.y), vec2(*column, height));
                let builder = UiBuilder::new()
                    .id_salt((row.id(), c))
                    .max_rect(cell)
                    .layout(egui::Layout::left_to_right(egui::Align::Center));
                let rect = ui
                    .scope_builder(builder, |ui| {
                        self.list_cell(ui, p, sheet_id, row, c, &usage)
                    })
                    .response
                    .rect;
                measured.columns[c] = measured.columns[c].max(rect.width());
                measured.rows[kind] = measured.rows[kind].max(rect.height());
                x += column + LIST_GAP.x;
            }
        }
        if fresh.is_none() {
            if measured != sizes {
                ui.ctx().request_discard("the List view's sizes changed");
            }
            self.pool.bins.list = Some(ListLayout {
                project,
                bin,
                search,
                sort,
                open: open_now,
                scale,
                sizes: measured,
            });
        }
        ui.expand_to_include_rect(Rect::from_min_size(origin, vec2(width, total_h)));
    }

    fn list_cell(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        row: ListRow,
        c: usize,
        usage: &std::collections::HashMap<MediaId, usize>,
    ) {
        match row {
            ListRow::Header => {
                let view = &self.snap.pool;
                let Some((sort, descending)) = header_sort(c, view.sort, view.descending) else {
                    ui.label(dim(LIST_COLUMNS[c]));
                    return;
                };
                let text = match (sort == view.sort, view.descending) {
                    (false, _) => LIST_COLUMNS[c].to_string(),
                    (true, false) => format!("{} ⬆", LIST_COLUMNS[c]),
                    (true, true) => format!("{} ⬇", LIST_COLUMNS[c]),
                };
                let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
                let (rect, r) = ui.allocate_exact_size(size, Sense::click());
                let builder = UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center));
                ui.scope_builder(builder, |ui| {
                    ui.add(egui::Label::new(dim(text)).selectable(false))
                });
                if r.clicked() {
                    self.send_request(Request::Media(MediaCommand::PoolSet(PoolSet {
                        sort: Some(sort),
                        descending: Some(descending),
                        ..PoolSet::default()
                    })));
                }
            }
            ListRow::Bin(b) => match c {
                0 => {
                    let r = ui
                        .selectable_label(false, format!("📁 {}", elide(leaf(b), 38)))
                        .interact(Sense::drag());
                    self.drop_highlight(ui, r.rect, b);
                    self.bin_interaction(&r, b);
                }
                1 => {
                    let count = p.pool_media().filter(|m| within(&m.bin, b)).count();
                    ui.label(dim(format!("{count} item(s)")));
                }
                9 => {
                    let used: usize = p
                        .pool_media()
                        .filter(|m| within(&m.bin, b))
                        .map(|m| usage.get(&m.id).copied().unwrap_or(0))
                        .sum();
                    let label = match used {
                        0 => "-".into(),
                        n => n.to_string(),
                    };
                    ui.label(dim(label));
                }
                _ => {
                    ui.label("");
                }
            },
            ListRow::Media(m) => self.media_cell(sheet_id, ui, m, c, usage),
            ListRow::AudioStream(m, s) => self.stream_cell(ui, p, m, s, c),
        }
    }

    fn stream_cell(&mut self, ui: &mut egui::Ui, p: &Project, m: &Media, stream: usize, c: usize) {
        let Some(a) = m.info.audio.get(stream) else {
            return;
        };
        match c {
            0 => {
                let label = format!("    ↳ Stream {} (A{})", stream + 1, stream + 1);
                let resp = ui
                    .selectable_label(false, dim(label))
                    .interact(Sense::drag());
                if resp.drag_started()
                    && let Some(press) = resp.ctx.input(|i| i.pointer.press_origin())
                {
                    self.timeline.start_media_stream_drag(
                        (m.id, marked(p, m)),
                        Vec::new(),
                        0,
                        Some(stream as u32),
                        press,
                    );
                }
            }
            6 => {
                let text = format!(
                    "{} {} ch {} kHz",
                    a.codec,
                    a.channels,
                    format_khz(a.sample_rate)
                );
                ui.label(dim(text));
            }
            _ => {
                ui.label("");
            }
        }
    }

    fn media_cell(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        m: &Media,
        c: usize,
        usage: &std::collections::HashMap<MediaId, usize>,
    ) {
        let video = m.info.video.as_ref();
        match c {
            0 => {
                let selected = self.snap.selection.media.contains(&m.id);
                let expandable =
                    m.matte.is_none() && (self.project()).is_some_and(|p| can_expand(p, m.id));
                let icon = egui_phosphor::regular::SELECTION_BACKGROUND;
                let mut name = RichText::new(match m.matte.as_ref().map(|x| x.of.is_some()) {
                    Some(true) => format!("      {icon} {}", elide(&m.name, 36)),
                    Some(false) => format!("{icon} {}", elide(&m.name, 38)),
                    None => elide(&m.name, 40),
                });
                if m.matte.is_some() {
                    name = name.color(theme::colors().text_dim);
                }
                if self.snap.missing.contains(&m.id) {
                    name = name.color(theme::colors().error);
                }
                ui.horizontal(|ui| {
                    if expandable {
                        let open = self.pool.bins.open.contains(&m.id);
                        let caret = match open {
                            true => egui_phosphor::regular::CARET_DOWN,
                            false => egui_phosphor::regular::CARET_RIGHT,
                        };
                        if ui.add(egui::Button::new(caret).frame(false)).clicked() {
                            match open {
                                true => self.pool.bins.open.retain(|id| *id != m.id),
                                false => self.pool.bins.open.push(m.id),
                            }
                        }
                    }
                    let resp = ui.selectable_label(selected, name).interact(Sense::drag());
                    self.media_interaction(sheet_id, &resp, m);
                });
            }
            1 => {
                let length = match (self.project(), &m.subtitles) {
                    _ if m.is_font() => "-".to_string(),
                    (Some(p), Some(_)) => self.src_tc(subtitle_frames(p, m)),
                    (Some(p), None) => p.clip_timecode(m, p.clip_frames(m)),
                    (None, _) => self.src_tc(0),
                };
                ui.label(length);
            }
            2 => {
                ui.label(file_time(m).map_or_else(|| "-".to_string(), |d| d.minutes()));
            }
            3 => {
                ui.label(video.map_or_else(
                    || "-".to_string(),
                    |v| {
                        let (w, h) = v.display_size();
                        format!("{w}x{h}")
                    },
                ));
            }
            4 => match video.filter(|v| !v.still) {
                Some(v) => {
                    ui.label(v.fps.decimal());
                }
                None => {
                    ui.label("-");
                }
            },
            5 => match (&m.subtitles, &m.font) {
                (Some(s), _) => {
                    let mut text = format!(
                        "{}, {} cues",
                        crate::controls::text::format_name(s.format),
                        s.cues
                    );
                    if let Some(l) = &s.language {
                        text.push_str(&format!(", {l}"));
                    }
                    ui.label(text);
                }
                (None, Some(f)) => {
                    ui.label(format!(
                        "{}, {} ({})",
                        f.family,
                        f.style,
                        m.info.format.to_uppercase()
                    ));
                }
                (None, None) => {
                    ui.label(video.map_or_else(|| "-".to_string(), |v| v.codec_display()));
                }
            },
            6 => {
                ui.label(match (m.info.audio.first(), &m.subtitles) {
                    (Some(a), _) if m.info.audio.len() > 1 => {
                        format!(
                            "{} streams ({} {} ch)",
                            m.info.audio.len(),
                            a.codec,
                            a.channels
                        )
                    }
                    (Some(a), _) => format!("{} {} ch", a.codec, a.channels),
                    (None, Some(_)) => "-".into(),
                    (None, None) if m.is_font() => "-".into(),
                    (None, None) => "none".into(),
                });
            }
            7 => match proxy_state(m, self.snap.lost_proxies.contains_key(&m.id)) {
                Some(px) => {
                    ui.label(RichText::new(px.column).color(px.color));
                }
                None => {
                    ui.label("-");
                }
            },
            8 => match m.color.as_deref().and_then(theme::clip_color) {
                Some(color) => {
                    let (patch, _) = ui.allocate_exact_size(vec2(14.0, 12.0), Sense::hover());
                    ui.painter()
                        .rect_filled(patch, CornerRadius::same(2), color);
                }
                None => {
                    ui.label("");
                }
            },
            _ => {
                let label = match usage.get(&m.id).copied().unwrap_or(0) {
                    0 => "-".into(),
                    n => n.to_string(),
                };
                ui.label(label);
            }
        }
    }

    fn media_interaction(&mut self, sheet_id: &SheetId, resp: &egui::Response, m: &Media) {
        if resp.hovered() {
            self.pool.hovered_media = Some(m.id);
        }
        if resp.drag_started()
            && let Some(template) = font_template(m)
            && let Some(p) = self.project().cloned()
            && let Some(press) = resp.ctx.input(|i| i.pointer.press_origin())
        {
            self.timeline.start_title_drag(&p, template, press);
            return;
        }
        if resp.drag_started()
            && m.subtitles.is_some()
            && let Some(press) = resp.ctx.input(|i| i.pointer.press_origin())
        {
            self.start_subtitle_drag(m.id, press);
            return;
        }
        if resp.drag_started()
            && let Some(press) = resp.ctx.input(|i| i.pointer.press_origin())
        {
            let Some(p) = self.project() else {
                return;
            };
            let picked = &self.snap.selection.media;
            let mut all: Vec<(MediaId, (i64, i64))> =
                match self.desk.page == Page::Edit && picked.contains(&m.id) {
                    true => shown_media(p, &self.snap.pool, &self.pool.search)
                        .into_iter()
                        .filter(|x| x.subtitles.is_none() && !x.is_font() && picked.contains(&x.id))
                        .map(|x| (x.id, marked(p, x)))
                        .collect(),
                    false => vec![(m.id, marked(p, m))],
                };
            if all.is_empty() {
                return;
            }
            let grab = all.iter().position(|(id, _)| *id == m.id).unwrap_or(0);
            let (first, range) = all.remove(0);
            self.timeline
                .start_media_drag((first, range), all, grab, press);
            return;
        }
        if resp.double_clicked() {
            if m.subtitles.is_none() && !m.is_font() {
                self.send_request(Request::Window(WindowCommand::ViewerLoad(ViewerLoad {
                    media: Some(m.id),
                    ..ViewerLoad::default()
                })));
            }
            return;
        }
        if resp.clicked() {
            self.pool.clicked = Some(m.id);
            let mods = resp.ctx.input(|i| i.modifiers);
            let mut selection = self.snap.selection.media.clone();
            if mods.command {
                if let Some(i) = selection.iter().position(|x| x == &m.id) {
                    selection.remove(i);
                } else {
                    selection.push(m.id);
                }
            } else if mods.shift
                && let Some(last) = selection.last()
            {
                let ids = &self.pool.bins.order;
                let (a, b) = (
                    ids.iter().position(|x| x == last).unwrap_or(0),
                    ids.iter().position(|x| *x == m.id).unwrap_or(0),
                );
                selection = ids[a.min(b)..=a.max(b)].to_vec();
            } else {
                self.pool.bins.selected_timelines.clear();
                self.pool.bins.selected_compounds.clear();
                selection = vec![m.id];
            }
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    media: Some(OneOrMany::Many(selection)),
                    ..SelectionSet::default()
                },
            )));
            if !mods.command && !mods.shift && m.subtitles.is_none() && !m.is_font() {
                match self.snap.viewer {
                    ViewerMode::SourceClip => {
                        self.send_request(Request::Window(WindowCommand::ViewerLoad(ViewerLoad {
                            media: Some(m.id),
                            ..ViewerLoad::default()
                        })));
                    }
                    ViewerMode::SourceTape => {
                        if let Some(e) = self.snap.tape.iter().find(|e| e.media == m.id) {
                            self.send_request(Request::Window(WindowCommand::PlayerSeek {
                                at: TimeSpec::Frames(e.start),
                                viewer: Some(ViewerMode::SourceTape),
                                fast: false,
                            }));
                        }
                    }
                    ViewerMode::MultiSource | ViewerMode::Timeline => {}
                }
            }
        }
        resp.context_menu(|ui| {
            if let Some(template) = font_template(m) {
                if ui.button("Add Title with Font").clicked() {
                    self.add_title_template(ui.ctx(), &template);
                    ui.close();
                }
                if ui.button("Relink…").clicked() {
                    self.relink_one(ui.ctx(), m.id);
                    ui.close();
                }
                ui.separator();
                self.pool_item_menu(sheet_id, ui, m);
                return;
            }
            if m.subtitles.is_some() {
                if ui
                    .button("Insert Selected Subtitles to Timeline Using Timecode")
                    .clicked()
                {
                    self.insert_subtitles(m.id);
                    ui.close();
                }
                if ui.button("Relink…").clicked() {
                    self.relink_one(ui.ctx(), m.id);
                    ui.close();
                }
                ui.separator();
                self.pool_item_menu(sheet_id, ui, m);
                return;
            }
            if m.matte.as_ref().is_some_and(|x| x.of.is_some()) {
                self.clip_matte_menu(ui, m);
                return;
            }
            if ui.button("Open in Viewer").clicked() {
                self.send_request(Request::Window(WindowCommand::ViewerLoad(ViewerLoad {
                    media: Some(m.id),
                    ..ViewerLoad::default()
                })));
                ui.close();
            }
            let group = self.project().and_then(|p| p.group_of(m.id)).map(|g| g.id);
            if let Some(group) = group
                && ui.button("Open Sync Group…").clicked()
            {
                self.open_sync_group(group);
                ui.close();
            }
            if m.matte.is_none()
                && (m.info.video.is_some() || !m.info.audio.is_empty())
                && ui.button("Create Timeline Using Selected Clips…").clicked()
            {
                let clips = self.selected_timeline_sources(Some(timelines::Clicked::Media(m.id)));
                self.open_new_timeline_with(sheet_id, clips);
                ui.close();
            }
            if m.matte.is_none()
                && (m.info.video.is_some() || !m.info.audio.is_empty())
                && ui
                    .button("Create Multicam Clip Using Selected Clips")
                    .clicked()
            {
                let ids = match self.snap.selection.media.contains(&m.id) {
                    true => (self.snap.selection.media.iter())
                        .filter(|&&id| {
                            self.project()
                                .and_then(|p| p.media(id))
                                .is_some_and(|x| x.matte.is_none() && !x.is_font())
                        })
                        .copied()
                        .collect(),
                    false => vec![m.id],
                };
                self.pool.new_multicam = Some(crate::panels::pool::compound::NewMulticam::new(ids));
                ui.close();
            }
            if m.matte.is_none() && ui.button("Append to Timeline").clicked() {
                let frames = self.project().map_or(0, |p| p.clip_frames(m));
                let (a, b) = (
                    m.marks.mark_in.unwrap_or(0),
                    m.marks.mark_out.unwrap_or(frames),
                );
                let source = SourceParams {
                    media: Some(m.id),
                    range: Some(RangeSpec {
                        start: TimeSpec::Frames(a),
                        end: RangeEnd::At(TimeSpec::Frames(b)),
                    }),
                    ..SourceParams::default()
                };
                self.send_request(Request::Edit(EditCommand::EditAppend {
                    source,
                    keep_marks: true,
                    across: false,
                }));
                ui.close();
            }
            if m.matte.is_none()
                && m.info.video.is_some()
                && let Some(p) = self.project()
                && p.open_id().is_some()
            {
                let linked = p.offline_ref().is_some_and(|r| r.media == m.id);
                let label = match linked {
                    true => "Unlink Offline Reference",
                    false => "Link as Offline Reference",
                };
                if ui.button(label).clicked() {
                    let offline_ref = Some((!linked).then_some(m.id));
                    self.send_request(Request::Timeline(TimelineCommand::TimelineSet(
                        TimelineSet {
                            offline_ref,
                            ..TimelineSet::default()
                        },
                    )));
                    ui.close();
                }
            }
            if ui
                .add_enabled(!m.marks.is_empty(), egui::Button::new("Clear In and Out"))
                .clicked()
            {
                self.send_request(Request::Media(MediaCommand::MediaMarksClear {
                    media: Some(m.id),
                    compound: None,
                    timeline: None,
                    part: None,
                }));
                ui.close();
            }
            if m.info.video.is_some() && !m.is_still() && ui.button("Generate Proxy").clicked() {
                self.send_request(Request::Media(MediaCommand::ProxyGenerate {
                    media: Some(OneOrMany::One(m.id)),
                    width: None,
                    auto: false,
                }));
                ui.close();
            }
            if m.proxy.is_some() && ui.button("Remove Proxy").clicked() {
                self.send_request(Request::Media(MediaCommand::ProxyRemove {
                    media: Some(OneOrMany::One(m.id)),
                }));
                ui.close();
            }
            if !m.info.audio.is_empty() && ui.button("Transcribe Audio…").clicked() {
                let ids = match self.snap.selection.media.contains(&m.id) {
                    true => self
                        .snap
                        .selection
                        .media
                        .iter()
                        .filter(|&&id| {
                            self.project()
                                .and_then(|p| p.media(id))
                                .is_some_and(|x| !x.info.audio.is_empty())
                        })
                        .copied()
                        .collect(),
                    false => vec![m.id],
                };
                self.open_transcribe(ids);
                ui.close();
            }
            if ui.button("Relink…").clicked() {
                self.relink_one(ui.ctx(), m.id);
                ui.close();
            }
            if m.matte.is_none() && m.info.video.is_some() && ui.button("Add Clip Matte…").clicked()
            {
                self.import_matte(Some(m.id));
                ui.close();
            }
            ui.separator();
            self.pool_item_menu(sheet_id, ui, m);
        });
    }

    pub(crate) fn alpha_mode_menu(&mut self, ui: &mut egui::Ui, media: &[MediaId]) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let alpha: Vec<&Media> = media
            .iter()
            .filter_map(|&id| p.media(id))
            .filter(|m| m.info.video.as_ref().is_some_and(|v| v.alpha))
            .collect();
        let Some(first) = alpha.first() else {
            return;
        };
        let current = alpha
            .iter()
            .all(|m| m.alpha_mode == first.alpha_mode)
            .then_some(first.alpha_mode);
        let ids: Vec<MediaId> = alpha.iter().map(|m| m.id).collect();
        ui.menu_button("Alpha Mode", |ui| {
            for mode in vidcut_project::model::AlphaMode::ALL {
                if ui.radio(current == Some(mode), mode.title()).clicked() {
                    let mut set = MediaSet::new(OneOrMany::Many(ids.clone()));
                    set.alpha_mode = Some(mode);
                    self.send_request(Request::Media(MediaCommand::MediaSet(set)));
                    ui.close();
                }
            }
        });
    }

    fn clip_matte_menu(&mut self, ui: &mut egui::Ui, m: &Media) {
        if ui.button("Clip Info…").clicked() {
            self.pool.open_clip_info(Some(m.id));
            ui.close();
        }
        ui.menu_button("Clip Color", |ui| {
            if let Some(color) = theme::clip_color_menu(ui, m.color.as_deref()) {
                let mut set = MediaSet::new(OneOrMany::One(m.id));
                set.color = Some(color);
                self.send_request(Request::Media(MediaCommand::MediaSet(set)));
                ui.close();
            }
        });
        let now = m.input_lut.as_deref();
        let mut lut = None;
        ui.menu_button(crate::controls::luts::menu_title(now), |ui| {
            lut = crate::controls::luts::menu(ui, &self.snap.luts, now);
        });
        if let Some(path) = lut {
            let path = path.unwrap_or_default();
            let mut set = MediaSet::new(OneOrMany::One(m.id));
            set.input_lut = Some(path);
            self.send_request(Request::Media(MediaCommand::MediaSet(set)));
        }
        if ui.button("Relink…").clicked() {
            self.relink_one(ui.ctx(), m.id);
            ui.close();
        }
        ui.separator();
        if ui.button("Remove from Pool").clicked() {
            self.remove_media(std::slice::from_ref(&m.id));
            ui.close();
        }
    }

    fn pool_item_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, m: &Media) {
        let ids = if self.snap.selection.media.contains(&m.id) {
            self.snap.selection.media.clone()
        } else {
            vec![m.id]
        };
        let current = self.project().and_then(|p| {
            let colors = ids
                .iter()
                .map(|&id| p.media(id).and_then(|m| m.color.as_deref()));
            theme::same_color(colors).map(str::to_string)
        });
        if ui.button("Clip Info…").clicked() {
            self.pool.open_clip_info(Some(m.id));
            ui.close();
        }
        if m.subclip.is_some() && ui.button("Edit Subclip…").clicked() {
            self.open_edit_subclip(m.id);
            ui.close();
        }
        ui.menu_button("Clip Color", |ui| {
            if let Some(color) = theme::clip_color_menu(ui, current.as_deref()) {
                let mut set = MediaSet::new(OneOrMany::Many(ids.clone()));
                set.color = Some(color);
                self.send_request(Request::Media(MediaCommand::MediaSet(set)));
                ui.close();
            }
        });
        if let Some(v) = &m.info.video {
            use vidcut_project::model::{ColorSpace, Hdr};
            self.alpha_mode_menu(ui, &ids);
            let tagged = match v.hdr {
                Some(Hdr::Pq) => "As Tagged (BT.2100 PQ)",
                Some(Hdr::Hlg) => "As Tagged (BT.2100 HLG)",
                None => "As Tagged (SDR)",
            };
            ui.menu_button("Input Color Space", |ui| {
                for (space, label) in [
                    (ColorSpace::Tagged, tagged),
                    (ColorSpace::Bt709, "BT.709 (SDR, HD)"),
                    (ColorSpace::Bt601, "BT.601 (SDR, SD)"),
                    (ColorSpace::Pq, "BT.2100 PQ (HDR10)"),
                    (ColorSpace::Hlg, "BT.2100 HLG"),
                ] {
                    if ui.radio(m.color_space == space, label).clicked() {
                        let mut set = MediaSet::new(OneOrMany::Many(ids.clone()));
                        set.color_space = Some(space);
                        self.send_request(Request::Media(MediaCommand::MediaSet(set)));
                        ui.close();
                    }
                }
            });
            let now = m.input_lut.as_deref();
            let mut lut = None;
            ui.menu_button(crate::controls::luts::menu_title(now), |ui| {
                lut = crate::controls::luts::menu(ui, &self.snap.luts, now);
            });
            if let Some(path) = lut {
                let path = path.unwrap_or_default();
                let mut set = MediaSet::new(OneOrMany::Many(ids.clone()));
                set.input_lut = Some(path);
                self.send_request(Request::Media(MediaCommand::MediaSet(set)));
            }
            let mut put: Option<MediaSet> = None;
            ui.menu_button("Upscale", |ui| {
                use crate::controls::upscale::{SHARPNESS, UPSCALERS};
                use vidcut_project::model::Upscaler;
                let now = m.upscale;
                let settings = self.project_shared().map(|p| p.settings.clone());
                let project = settings
                    .as_ref()
                    .map_or_else(Default::default, |s| s.upscaler);
                let shown = settings.as_ref().map_or_else(Default::default, |s| {
                    vidcut_project::model::upscale_of(now, s)
                });
                for (on, label) in [(false, "Off"), (true, "On")] {
                    if ui.radio(now.on == on, label).clicked() {
                        let mut set = MediaSet::new(OneOrMany::Many(ids.clone()));
                        set.upscale = Some(on);
                        put = Some(set);
                    }
                }
                ui.separator();
                ui.add_enabled_ui(!now.is_off(), |ui| {
                    ui.menu_button("Upscaler", |ui| {
                        for &(upscaler, label) in UPSCALERS {
                            let text =
                                crate::controls::upscale::upscaler_text(upscaler, label, project);
                            if ui.radio(now.upscaler == upscaler, text).clicked() {
                                let mut set = MediaSet::new(OneOrMany::Many(ids.clone()));
                                set.upscaler = Some(upscaler);
                                put = Some(set);
                            }
                        }
                    });
                    let timeline = self.timeline_colors();
                    if let Some(text) = crate::controls::upscale::unfit(shown, [m], timeline) {
                        crate::controls::dialog::warn(ui, text);
                    }
                    ui.add_enabled_ui(shown.upscaler == Upscaler::Classic, |ui| {
                        ui.menu_button("Sharpness", |ui| {
                            for (sharpness, label) in SHARPNESS {
                                if ui.radio(now.sharpness == sharpness, label).clicked() {
                                    let mut set = MediaSet::new(OneOrMany::Many(ids.clone()));
                                    set.sharpness = Some(sharpness);
                                    put = Some(set);
                                }
                            }
                        });
                    });
                });
                if put.is_some() {
                    ui.close();
                }
            });
            if let Some(set) = put {
                self.send_asking_request(sheet_id, Request::Media(MediaCommand::MediaSet(set)));
            }
        }
        if let Some(p) = self.project_shared() {
            ui.menu_button("Move to Bin", |ui| {
                for (path, depth) in bin_list(&p) {
                    let text = format!("{}{}", "    ".repeat(depth), bin_name(&path));
                    let here = ids.len() == 1 && m.bin == path;
                    if ui.add_enabled(!here, egui::Button::new(text)).clicked() {
                        let items: Vec<PoolItemId> =
                            ids.iter().copied().map(PoolItemId::Media).collect();
                        self.send_request(Request::Media(MediaCommand::MediaMove {
                            media: OneOrMany::Many(items),
                            bin: path,
                        }));
                        ui.close();
                    }
                }
            });
            if ui.button("Create Bin With Selected Clips").clicked() {
                let bin = new_bin(&p, &self.snap.pool.bin);
                let items: Vec<PoolItemId> = ids.iter().copied().map(PoolItemId::Media).collect();
                self.send_requests(
                    vec![
                        Request::Media(MediaCommand::BinsAdd { path: bin.clone() }),
                        Request::Media(MediaCommand::MediaMove {
                            media: OneOrMany::Many(items),
                            bin,
                        }),
                    ],
                    Some("Create Bin With Selected Clips".into()),
                );
                ui.close();
            }
            ui.separator();
        }
        if ui.button("Remove from Pool").clicked() {
            self.remove_media(std::slice::from_ref(&m.id));
            ui.close();
        }
    }

    fn insert_subtitles(&mut self, id: MediaId) {
        let ids: Vec<MediaId> = match self.snap.selection.media.contains(&id) {
            true => self
                .snap
                .selection
                .media
                .iter()
                .filter(|&&x| {
                    self.project()
                        .and_then(|p| p.media(x))
                        .is_some_and(|m| m.subtitles.is_some())
                })
                .copied()
                .collect(),
            false => vec![id],
        };
        let commands: Vec<Request> = ids
            .into_iter()
            .map(|m| {
                Request::Subtitles(SubtitlesCommand::SubtitlesImport(SubtitlesImport {
                    media: Some(m),
                    ..SubtitlesImport::default()
                }))
            })
            .collect();
        self.send_requests(
            commands,
            Some("Insert Selected Subtitles to Timeline Using Timecode".into()),
        );
    }

    pub(crate) fn remove_media_window(&mut self, ctx: &egui::Context) {
        let Some(ids) = self.pool.removing.clone() else {
            return;
        };
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("remove-media")).show(ctx, |ui| {
            ui.set_max_width(crate::controls::dialog::WIDTH);
            let items = match ids.len() {
                1 => "1 item".to_string(),
                n => format!("{n} items"),
            };
            ui.label(RichText::new(format!("Remove {items} from Media?")).strong());
            crate::controls::dialog::footer(ui, |ui| {
                if crate::controls::dialog::main_button(ui, "Remove", true) {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    done = Some(false);
                }
            });
        });
        if done.is_none() && crate::controls::dialog::escape_cancels(ctx, &modal) {
            done = Some(false);
        }
        if done.is_none() {
            return;
        }
        self.pool.removing = None;
        if done == Some(true) {
            self.remove_media(&ids);
        }
    }

    fn remove_media(&mut self, ids: &[MediaId]) {
        if !ids.is_empty() {
            self.send_request(Request::Media(MediaCommand::MediaRemove {
                media: OneOrMany::Many(ids.to_vec()),
            }));
        }
    }

    fn edit_buttons(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let spare = ui.available_width() - EDIT_ICONS * (EDIT_ICON + EDIT_ICON_GAP);
            let spacing = ui.spacing_mut();
            spacing.item_spacing.x = EDIT_ICON_GAP;
            spacing.button_padding.x = spacing
                .button_padding
                .x
                .min((spare / (2.0 * EDIT_ICONS)).max(0.0));
            self.edit_only_toggles(ui, EDIT_ICON);
            let buttons = [
                (icon::SMART_INSERT, "Smart Insert", "edit.smart_insert"),
                (icon::APPEND, "Append", "edit.append"),
                (
                    icon::RIPPLE_OVERWRITE,
                    "Ripple Overwrite",
                    "edit.ripple_overwrite",
                ),
            ];
            for (glyph, name, method) in buttons {
                if edit_icon(ui, glyph, name) {
                    self.edit_function(sheet_id, method);
                }
            }
            if edit_icon(ui, icon::CLOSE_UP, "Close Up") {
                self.close_up(sheet_id);
            }
            if edit_icon(ui, icon::PLACE_ON_TOP, "Place On Top") {
                self.edit_function(sheet_id, "edit.place_on_top");
            }
            if edit_icon(ui, icon::SOURCE_OVERWRITE, "Source Overwrite") {
                if self.desk.left == LeftTab::SyncBin && self.snap.viewer == ViewerMode::SourceClip
                {
                    self.sync_overwrite(ui.ctx());
                } else {
                    self.edit_function(sheet_id, "edit.source_overwrite");
                }
            }
            let at = self.snap.timeline.position;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if edit_icon(ui, icon::SMOOTH_CUT, "Smooth Cut") {
                    self.send_asking_request(
                        sheet_id,
                        Request::Edit(EditCommand::EditDissolve(EditDissolve {
                            at: Some(TimeSpec::Frames(at)),
                            transition: PictureTransition::SmoothCut {
                                mode: SmoothMode::Better,
                                process: SmoothProcess::Ai,
                                course: Course::PLAIN,
                            },
                            ..EditDissolve::default()
                        })),
                    );
                }
                if edit_icon(ui, icon::DISSOLVE, "Dissolve") {
                    self.send_request(Request::Edit(EditCommand::EditDissolve(EditDissolve {
                        at: Some(TimeSpec::Frames(at)),
                        ..EditDissolve::default()
                    })));
                }
                if edit_icon(ui, icon::CUT, "Cut") {
                    self.send_request(Request::Edit(EditCommand::EditRemoveTransition(
                        EditRemoveTransition {
                            at: Some(TimeSpec::Frames(at)),
                            ..EditRemoveTransition::default()
                        },
                    )));
                }
            });
        });
        let sources = self.edit_sources();
        let text = match sources.len() {
            0 if self.sync_grid_on() => "No source: select a camera".to_string(),
            0 => "No source: open a clip or select pool media".to_string(),
            1 => match self.snap.open_generator() {
                Some(g) => {
                    let (a, b) = g.range();
                    format!("Source: {} ({} long)", g.name(), self.src_tc(b - a))
                }
                None if sources[0].source.compound.is_some() => {
                    let shown = self.project().zip(self.snap.open_compound()).map(|(p, k)| {
                        let (a, b) = lookup::compound::host_span(
                            p,
                            k,
                            lookup::compound::marked(p, sheet_id, k),
                        );
                        (k.name.clone(), b - a)
                    });
                    let (name, len) = shown.unwrap_or_default();
                    format!("Source: {} ({} long)", elide(&name, 30), self.src_tc(len))
                }
                None if sources[0].source.timeline.is_some() => {
                    let shown =
                        self.project()
                            .zip(self.snap.open_source_timeline())
                            .map(|(p, t)| {
                                let len = p
                                    .played(t.id)
                                    .map(|k| {
                                        let (a, b) = lookup::nested::span(k);
                                        let (a, b) = lookup::compound::host_span(p, k, (a, b));
                                        (b - a).max(0)
                                    })
                                    .unwrap_or(0);
                                (t.name.clone(), len)
                            });
                    let (name, len) = shown.unwrap_or_default();
                    format!("Source: {} ({} long)", elide(&name, 30), self.src_tc(len))
                }
                None => {
                    let s = &sources[0].source;
                    let name = s.media.map_or_else(String::new, |id| {
                        self.project()
                            .and_then(|p| p.media(id))
                            .map_or_else(|| id.to_string(), |m| m.name.clone())
                    });
                    format!("Source: {} ({})", elide(&name, 30), range_text(self, s))
                }
            },
            n => format!("Source: {n} selected clips"),
        };
        ui.label(dim(text).small());
    }

    pub(crate) fn left_content(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        profiling::function_scope!();
        self.pool.bins.area = None;
        match self.desk.left {
            LeftTab::Pool => self.pool_panel(sheet_id, ui),
            LeftTab::SyncBin => self.sync_bin_panel(sheet_id, ui),
            LeftTab::Transitions => {
                self.pool.focus = false;
                self.transitions_panel(sheet_id, ui);
            }
            LeftTab::Titles => {
                self.pool.focus = false;
                self.titles_panel(sheet_id, ui);
            }
            LeftTab::Effects => {
                self.pool.focus = false;
                self.effects_panel(sheet_id, ui);
            }
            LeftTab::Inspector => {
                self.pool.focus = false;
                self.inspector_panel(sheet_id, ui);
            }
            LeftTab::Keyframes => {
                self.pool.focus = false;
                self.keyframe_panel(sheet_id, ui);
            }
            LeftTab::Hidden => self.pool.pool_gone(ui.ctx()),
        }
    }
}

mod icon {
    pub(crate) use egui_phosphor::regular::{
        ARROW_LINE_DOWN as SMART_INSERT, ARROW_LINE_RIGHT as APPEND,
        ARROWS_LEFT_RIGHT as RIPPLE_OVERWRITE, CLOCK as SOURCE_OVERWRITE, INTERSECT as DISSOLVE,
        LINE_VERTICAL as CUT, MAGNIFYING_GLASS_PLUS as CLOSE_UP, STACK as PLACE_ON_TOP,
        WAVE_SINE as SMOOTH_CUT,
    };
}

fn edit_icon(ui: &mut egui::Ui, glyph: &str, name: &str) -> bool {
    let r = ui
        .add(egui::Button::new(RichText::new(glyph).size(EDIT_ICON)))
        .on_hover_text(name);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    r.clicked()
}

fn range_text(app: &Workspace, source: &SourceParams) -> String {
    let (a, b) = match &source.range {
        Some(RangeSpec {
            start: TimeSpec::Frames(a),
            end: RangeEnd::At(TimeSpec::Frames(b)),
        }) => (*a, *b),
        Some(RangeSpec {
            start: TimeSpec::Frames(a),
            end: RangeEnd::Length(TimeSpec::Frames(d)),
        }) => (*a, *a + *d),
        _ => (0, 0),
    };
    let length = match app
        .project()
        .and_then(|p| Some((p, p.media(source.media?)?)))
    {
        Some((p, m)) => p.clip_timecode(m, b - a),
        None => app.src_tc(b - a),
    };
    format!("{length} long")
}

pub(crate) use crate::controls::text::elide;

impl PoolUi {
    pub(crate) fn opened(&self, panel: GuiPanel) -> Option<bool> {
        Some(match panel {
            GuiPanel::SyncClips => self.sync_clips.open,
            GuiPanel::Metadata => self.metadata_strip,
            GuiPanel::ClipInfo => self.clip_info.open,
            _ => return None,
        })
    }

    pub(crate) fn close(&mut self, panel: GuiPanel, live: &crate::bridge::Bridge) -> bool {
        match panel {
            GuiPanel::SyncClips => self.close_sync_clips(live),
            GuiPanel::Metadata => self.show_metadata_strip(false),
            GuiPanel::ClipInfo => self.clip_info.open = false,
            _ => return false,
        }
        true
    }

    pub(crate) fn asking(&self) -> bool {
        self.import.asking() || self.removing.is_some() || self.sync_clips.open
    }

    pub(crate) fn syncing(&self) -> bool {
        self.sync_clips.open
    }

    pub(crate) fn search(&self) -> &str {
        &self.search
    }

    pub(crate) fn clear_search(&mut self) {
        self.search.clear();
    }

    pub(crate) fn unfocus(&mut self) {
        self.focus = false;
    }

    pub(crate) fn hovered(&self) -> (Option<&PoolHover>, Option<&MediaId>) {
        (self.hover.as_ref(), self.hovered_media.as_ref())
    }

    pub(crate) fn unhover(&mut self) {
        (self.hover, self.hovered_media) = (None, None);
    }

    pub(crate) fn ask_remove(&mut self, media: Vec<MediaId>) {
        self.removing = (!media.is_empty()).then_some(media);
    }

    pub(crate) fn ask_subclip(&mut self, subclip: subclip::NewSubclip) {
        self.new_subclip = Some(subclip);
    }

    pub(crate) fn ask_compound(&mut self, compound: compound::NewCompound) {
        self.new_compound = Some(compound);
    }

    pub(crate) fn rename_timeline(&mut self, id: TimelineId, name: String) {
        self.timelines.start_rename(id, name);
    }

    pub(crate) fn least_height(&self) -> f32 {
        self.least
    }

    pub(crate) fn keep_strip(&mut self, on: bool) {
        self.metadata_strip = on;
    }

    pub(crate) fn over_bins(&self, pos: Pos2) -> bool {
        self.bins.area.is_some_and(|area| area.contains(pos))
    }

    pub(crate) fn map_bins(&mut self, map: impl Fn(Rect) -> Rect) {
        for t in &mut self.bins.targets {
            t.0 = map(t.0);
        }
        self.bins.area = self.bins.area.map(map);
    }
}

impl crate::panels::pool::PoolUi {
    fn compound_name_clicked(&mut self, ui: &egui::Ui, k: &Compound, frame: u64) {
        let now = ui.input(|i| i.time);
        let quick = ui.ctx().options(|o| o.input_options.max_double_click_delay);
        let again = self
            .compound_click
            .as_ref()
            .is_some_and(|c| c.id == k.id && now - c.at > quick);
        if again {
            self.compound_click = None;
            self.compound_rename = Some(crate::panels::pool::compound::CompoundRename {
                id: k.id,
                text: k.name.clone(),
                focus: true,
            });
        } else {
            self.compound_click = Some(crate::panels::pool::compound::CompoundClick {
                id: k.id,
                at: now,
                frame,
            });
        }
    }

    pub(crate) fn show_metadata_strip(&mut self, on: bool) {
        self.metadata_strip = on;
        crate::bridge::ask()
            .save_pool_options(&vidcut_settings::window::PoolOptions { metadata: on });
    }

    pub(crate) fn bin_target_at(&self, pos: Pos2) -> Option<String> {
        bin_at(&self.bins.targets, pos).map(str::to_string)
    }

    pub(crate) fn bin_rename_to(&self, from: &str, pos: Pos2) -> Option<String> {
        bin_drop_to(from, bin_at(&self.bins.targets, pos)?)
    }

    pub(crate) fn pool_gone(&mut self, ctx: &egui::Context) {
        let had = self.hover.take().is_some() | self.hovered_media.take().is_some();
        self.bins.targets.clear();
        self.bins.area = None;
        self.focus = false;
        if had {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use serde_json::json;
    use vidcut_project::model::{NextIds, Settings};

    fn media(id: MediaId, name: &str, bin: &str) -> Media {
        serde_json::from_value(json!({
            "id": id,
            "path": format!("/{id}.mp4"),
            "name": name,
            "size": 0,
            "mtime_ns": 0,
            "info": { "format": "mov", "duration": 1.0, "start_time": 0.0, "video": null, "audio": [] },
            "bin": bin,
        }))
        .unwrap()
    }

    fn pool() -> Project {
        let mut p = Project::new(Settings::default());
        p.bins = vec!["Day 1".into(), "Day 1/Noon".into()];
        for (name, bin) in [
            ("Beach", ""),
            ("Beach walk", "Day 1/Noon"),
            ("Forest", "Day 1"),
        ] {
            let id = p.alloc_media_id();
            p.media.push(media(id, name, bin));
        }
        p
    }

    fn day_1() -> PoolView {
        PoolView {
            bin: "Day 1".into(),
            ..PoolView::default()
        }
    }

    #[test]
    fn the_strip_shows_the_clip_clicked_last_while_it_is_selected() {
        let mut ids = NextIds::first();
        let selected = [ids.alloc_media(), ids.alloc_media(), ids.alloc_media()];
        assert_eq!(
            super::chosen(Some(selected[0]), &selected),
            Some(selected[0])
        );
    }

    #[test]
    fn select_all_takes_what_a_search_finds_in_the_bin_and_the_bins_inside_it() {
        let p = pool();
        let ids: Vec<MediaId> = shown_media(&p, &day_1(), "beach")
            .iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(ids, [p.media.iter().nth(1).unwrap().id]);
    }

    #[test]
    fn select_all_without_a_search_takes_the_open_bins_own_media() {
        let p = pool();
        let ids: Vec<MediaId> = shown_media(&p, &day_1(), "").iter().map(|m| m.id).collect();
        assert_eq!(ids, [p.media.iter().nth(2).unwrap().id]);
    }

    #[test]
    fn a_click_on_the_sorted_columns_header_reverses_the_order() {
        assert_eq!(
            header_sort(0, PoolSort::Name, false),
            Some((PoolSort::Name, true))
        );
    }

    #[test]
    fn a_click_on_another_columns_header_sorts_by_it_ascending() {
        assert_eq!(
            header_sort(1, PoolSort::Name, true),
            Some((PoolSort::Duration, false))
        );
    }

    #[test]
    fn a_click_on_the_date_header_sorts_by_the_files_time() {
        assert_eq!(
            header_sort(2, PoolSort::Name, false),
            Some((PoolSort::Date, false))
        );
    }

    #[test]
    fn a_click_on_a_header_without_a_sort_does_nothing() {
        assert_eq!(header_sort(3, PoolSort::Name, false), None);
    }

    #[test]
    fn each_place_on_a_filmstrip_shows_the_frame_at_its_middle() {
        assert_eq!(strip_frames(4, 100), vec![12, 37, 62, 87]);
    }

    #[test]
    fn the_pools_usual_width_fits_two_tiles_a_row() {
        assert_eq!(per_row(418.0), 2);
    }

    #[test]
    fn a_pool_narrower_than_a_tile_still_shows_one_a_row() {
        assert_eq!(per_row(100.0), 1);
    }

    #[test]
    fn only_the_rows_in_view_are_laid_out() {
        assert_eq!(shown(Rangef::new(300.0, 700.0), 0.0, 137.0, 100), 2..6);
    }

    #[test]
    fn the_rows_laid_out_end_at_the_last() {
        assert_eq!(shown(Rangef::new(300.0, 700.0), 0.0, 137.0, 4), 2..4);
    }

    #[test]
    fn scrubbing_a_long_clip_steps_by_whole_frames_per_point() {
        assert_eq!(scrub_frame(1000, 18_000, 400.0), 992);
    }

    #[test]
    fn bin_drop_to_names_the_moved_bin() {
        assert_eq!(
            bin_drop_to("Day 1", "Interviews").as_deref(),
            Some("Interviews/Day 1")
        );
        assert_eq!(bin_drop_to("A/B", "C").as_deref(), Some("C/B"));
        assert_eq!(bin_drop_to("Hold/Inner", "").as_deref(), Some("Inner"));
        assert_eq!(
            bin_drop_to("Bin 1", "Bin 2").as_deref(),
            Some("Bin 2/Bin 1")
        );
    }

    #[test]
    fn bin_drop_to_rejects_self_descendant_and_parent() {
        assert_eq!(bin_drop_to("A", "A"), None, "onto itself");
        assert_eq!(bin_drop_to("A", "A/Child"), None, "into a descendant");
        assert_eq!(
            bin_drop_to("A/B", "A/B/C"),
            None,
            "into a nested descendant"
        );
        assert_eq!(bin_drop_to("A/B", "A"), None, "onto its parent");
        assert_eq!(bin_drop_to("Top", ""), None, "a top-level bin onto Master");
        assert_eq!(bin_drop_to("", "A"), None, "Master is not a bin to drag");
    }

    #[test]
    fn media_usage_counts_active_timeline_clips() {
        let mut p = Project::new(vidcut_project::model::Settings::default());
        let (m1, m2) = (p.alloc_media_id(), p.alloc_media_id());
        let (c1, c2) = (p.alloc_clip_id(), p.alloc_clip_id());
        p.tracks_mut(&p.open_sheet()).clips_mut(0).push(
            serde_json::from_value(json!({
                "id": c1, "media": m1, "start": 0, "duration": 24,
                "source_in": 0, "video": true, "enabled": true
            }))
            .unwrap(),
        );
        p.tracks_mut(&p.open_sheet()).clips_mut(0).push(
            serde_json::from_value(json!({
                "id": c2, "media": m1, "start": 24, "duration": 24,
                "source_in": 0, "video": true, "enabled": true
            }))
            .unwrap(),
        );
        let usage = media_usage(&p, &p.open_sheet());
        assert_eq!(usage.get(&m1), Some(&2));
        assert_eq!(usage.get(&m2), None);
    }
}
