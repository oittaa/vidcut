use crate::bridge::GuiState;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use vidcut_project::model::SheetId;

use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, CursorIcon, FontId, Pos2, Rect, Response,
    RichText, Sense, Stroke, TextureOptions, pos2, vec2,
};
use vidcut_base::lru::Lru;
use vidcut_commands::{
    Answer, ClipRef, ColorAnswer, ColorCommand, GalleryAppend, GalleryApply, GalleryExport,
    GalleryMemoryApply, GradeApply, GuiGallery, OneOrMany, ProjectCommand, ProjectSet, Request,
    SelectionSet, TimelineCommand, WindowCommand,
};
use vidcut_project::grade::GradeLevel;
use vidcut_project::image::Image;
use vidcut_project::model::{
    Album, AlbumId, AlbumKind, AlbumSort, ApplyKeys, ClipId, Copied, Grade, GradeLink, PowerGrades,
    Project, Settings, SortOrder, SplitScreenMode, Still, StillFormat, StillId, WipeParams,
    WipeStyle, sorted_albums,
};
use vidcut_project::time::TimeSpec;

use crate::bridge;
use crate::bridge::CellLook;
use crate::controls::ask::{Picked, PickedFiles};
use crate::controls::dialog;
use crate::controls::drag::DraggedStills;
use crate::controls::grid::grid_pictures;
use crate::controls::theme::{self, dim};
use crate::controls::video::wake;
use vidcut_project::lookup;
use vidcut_project::lookup::gallery::{is_powergrade_album, numbered_in};
use vidcut_project::lookup::grade::{GradeOf, PRESERVED_NODES};

pub(crate) const STILLS_KEPT: usize = 96;
const SPLIT_CELLS_KEPT: usize = 4;
const PICTURE: egui::Vec2 = vec2(112.0, 63.0);
const SLOT: egui::Vec2 = vec2(56.0, 32.0);
const CELL_GAP: f32 = 8.0;
const SLOT_GAP: f32 = 4.0;
const ALBUMS_WIDTH: f32 = 132.0;

type Loading = ((PathBuf, u32), bridge::Pending<Option<Image>>);
type PickingImport = (Option<AlbumId>, bool, PickedFiles);

type Texture = (egui::TextureId, egui::Vec2);

#[derive(Clone, Copy)]
struct DraggedMemory(char);

struct Renaming {
    album: AlbumId,
    text: String,
    fresh: bool,
}

struct Labeling {
    still: StillId,
    text: String,
    fresh: bool,
}

struct ExportStills {
    stills: Vec<StillId>,
    album: Option<AlbumId>,
    folder: String,
    prefix: String,
    format: StillFormat,
    with_display_lut: bool,
    picking_folder: Option<Picked>,
}

#[derive(Clone)]
pub(crate) struct PreviewSnapshot {
    pub(crate) level: GradeLevel,
    pub(crate) clip: Option<ClipId>,
    pub(crate) grade: Copied<Grade>,
}

#[derive(Clone, Copy)]
enum BoxGrab {
    Move(Pos2, [f64; 4]),
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct SplitKey {
    rev: u64,
    mode: SplitScreenMode,
    frame: i64,
    active_clip: Option<ClipId>,
    active_node: u32,
    open_album: Option<AlbumId>,
    selected_clips: crate::bridge::Picked<ClipId>,
    selected_stills: Vec<StillId>,
}

struct SplitEntry {
    project: Arc<Project>,
    powergrades: Arc<PowerGrades>,
    cells: Arc<Vec<SplitCell>>,
}

pub(crate) struct Gallery {
    kept: Lru<(PathBuf, u32), Option<egui::TextureHandle>, STILLS_KEPT>,
    split_cells: Lru<SplitKey, SplitEntry, SPLIT_CELLS_KEPT>,
    loading: Option<Loading>,
    picking_import: Vec<PickingImport>,
    album: Option<AlbumId>,
    pub(crate) albums: bool,
    pub(crate) memories: bool,
    pub(crate) album_sort: AlbumSort,
    pub(crate) album_sort_order: SortOrder,
    pub(crate) preview_memory: Option<PreviewSnapshot>,
    pub(crate) wipe_on: bool,
    pub(crate) wipe_still: Option<StillId>,
    pub(crate) wipe: WipeParams,
    box_grab: Option<BoxGrab>,
    pub(crate) split_screen_on: bool,
    pub(crate) split_screen_mode: SplitScreenMode,
    pub(crate) split_screen_outline: bool,
    renaming: Option<Renaming>,
    labeling: Option<Labeling>,
    removing: Option<AlbumId>,
    exporting: Option<ExportStills>,
    pending_album: Option<crate::bridge::Answer>,
    pending_move: Option<crate::bridge::Answer>,
}

impl Default for Gallery {
    fn default() -> Self {
        Self {
            kept: Lru::default(),
            split_cells: Lru::default(),
            loading: None,
            picking_import: Vec::new(),
            album: None,
            albums: false,
            memories: false,
            album_sort: AlbumSort::DateCreated,
            album_sort_order: SortOrder::Ascending,
            preview_memory: None,
            wipe_on: false,
            wipe_still: None,
            wipe: WipeParams::default(),
            box_grab: None,
            split_screen_on: false,
            split_screen_mode: SplitScreenMode::SelectedClips,
            split_screen_outline: true,
            renaming: None,
            labeling: None,
            removing: None,
            exporting: None,
            pending_album: None,
            pending_move: None,
        }
    }
}

impl Gallery {
    pub(crate) fn take_loaded(&mut self, ctx: &egui::Context) {
        if let Some((key, pending)) = self.loading.take() {
            match pending.take() {
                Some(image) => {
                    let texture = image.map(|i| {
                        let size = [i.width as usize, i.height as usize];
                        let picture = ColorImage::from_rgba_unmultiplied(size, &i.rgba);
                        ctx.load_texture("gallery-still", picture, TextureOptions::LINEAR)
                    });
                    self.kept.insert(key, texture);
                }
                None => self.loading = Some((key, pending)),
            }
        }
    }

    pub(crate) fn texture(
        &mut self,
        ctx: &egui::Context,
        live: &bridge::Bridge,
        path: &Path,
        height: u32,
    ) -> Option<Texture> {
        let bucket = height.clamp(32, 1080);
        let key = (path.to_path_buf(), bucket);
        if self.kept.contains(&key) {
            let t = self.kept.get(&key)?.as_ref()?;
            return Some((t.id(), t.resolution_vec2()));
        }
        if self.loading.is_some() {
            return None;
        }
        let pending = live.still_picture_bg(path.to_path_buf(), bucket, wake(ctx));
        self.loading = Some((key, pending));
        None
    }
}

enum Act {
    Pick(StillId, bool),
    Apply(StillId),
    ApplyLayer(StillId),
    ApplyClip(StillId),
    Append(StillId),
    WipeStill(StillId),
    Delete(Vec<StillId>),
    Move(Vec<StillId>, AlbumId),
    Albums(bool),
    Open(AlbumId),
    AddAlbum(AlbumKind),
    StartRename(AlbumId, String),
    Rename(AlbumId, String),
    StopRename,
    Remove(AlbumId),
    Sort(AlbumSort),
    SortOrder(SortOrder),
    Memories(bool),
    PreviewMemory,
    ToMemory(StillId, char),
    MemoryToStill(char, AlbumId),
    ApplyMemory(char),
    ApplyMemoryLayer(char),
    ClearMemory(char),
    StartLabel(StillId, String),
    Label(StillId, String),
    StopLabel,
    Import(bool),
    Export(Vec<StillId>, Option<AlbumId>, bool),
    UseLabels(bool),
}

#[derive(Default)]
pub(crate) struct WipeSet {
    pub(crate) on: Option<bool>,
    pub(crate) still: Option<Option<StillId>>,
    pub(crate) style: Option<WipeStyle>,
    pub(crate) invert: Option<bool>,
    pub(crate) position: Option<f64>,
    pub(crate) angle: Option<f64>,
    pub(crate) box_rect: Option<[f64; 4]>,
}

pub(crate) struct GallerySnap<'a> {
    pub(crate) project: Option<&'a Project>,
    pub(crate) powergrades: &'a Arc<PowerGrades>,
    pub(crate) still_dir: &'a Path,
    pub(crate) powergrades_dir: &'a Path,
    pub(crate) selected_stills: &'a [StillId],
    pub(crate) selected_clips: &'a [ClipId],
    pub(crate) position: i64,
}

pub(crate) struct GalleryPanelEnv<'a> {
    pub(crate) snap: GallerySnap<'a>,
    pub(crate) project: Option<Arc<Project>>,
    pub(crate) project_path: Option<&'a Path>,
    pub(crate) level: GradeLevel,
    pub(crate) layer: usize,
    pub(crate) color_clip: Option<ClipId>,
    pub(crate) grade_target: Option<(GradeOf, u32, usize)>,
    pub(crate) live: &'a bridge::Bridge,
}

pub(crate) struct SplitEnv<'a> {
    pub(crate) snap: GallerySnap<'a>,
    pub(crate) project: Option<Arc<Project>>,
    pub(crate) sheet_id: &'a SheetId,
    pub(crate) level: GradeLevel,
    pub(crate) active_clip: Option<ClipId>,
    pub(crate) active_node: u32,
    pub(crate) colors: vidcut_project::model::TimelineSpace,
    pub(crate) split_key: String,
    pub(crate) live: &'a bridge::Bridge,
    pub(crate) cells: &'a mut Option<crate::controls::video::Cells>,
    pub(crate) drawer: Option<&'a crate::controls::video::Drawer>,
}

#[derive(Default)]
pub(crate) struct GalleryOut {
    pub(crate) send: Vec<Request>,
    pub(crate) ask_album: Option<Request>,
    pub(crate) ask_move: Option<Request>,
    pub(crate) pick_import: Option<(Option<AlbumId>, bool)>,
    pub(crate) preview_memory: bool,
}

#[derive(Default)]
pub(crate) struct SplitOut {
    pub(crate) send: Vec<Request>,
    pub(crate) draw_footer: bool,
}

impl Gallery {
    pub(crate) fn shown_album(&self, p: Option<&Project>, pg: &PowerGrades) -> Option<AlbumId> {
        let p = p?;
        let kept = self
            .album
            .and_then(|id| p.album(id).or_else(|| pg.album(id)).map(|a| a.id));
        kept.or_else(|| p.albums.first().map(|a| a.id))
    }

    pub(crate) fn find_still(snap: &GallerySnap<'_>, id: StillId) -> Option<(Still, PathBuf)> {
        if let Some(p) = snap.project
            && let Some(s) = p.still(id)
        {
            return Some((s.clone(), snap.still_dir.join(&s.picture)));
        }
        if let Some(s) = snap.powergrades.still(id) {
            return Some((s.clone(), snap.powergrades_dir.join(&s.picture)));
        }
        None
    }

    fn open_album_stills(&self, snap: &GallerySnap<'_>) -> Vec<(Still, PathBuf)> {
        let Some(album) = self.shown_album(snap.project, snap.powergrades) else {
            return Vec::new();
        };
        if is_powergrade_album(album) {
            snap.powergrades
                .stills
                .iter()
                .filter(|s| s.album == album)
                .map(|s| (s.clone(), snap.powergrades_dir.join(&s.picture)))
                .collect()
        } else {
            snap.project
                .map(|p| {
                    p.stills
                        .iter()
                        .filter(|s| s.album == album)
                        .map(|s| (s.clone(), snap.still_dir.join(&s.picture)))
                        .collect()
                })
                .unwrap_or_default()
        }
    }

    pub(crate) fn active_wipe_still_id(&self, snap: &GallerySnap<'_>) -> Option<StillId> {
        if let Some(id) = self.wipe_still
            && Self::find_still(snap, id).is_some()
        {
            return Some(id);
        }
        if let Some(&id) =
            (snap.selected_stills.first()).filter(|id| Self::find_still(snap, **id).is_some())
        {
            return Some(id);
        }
        self.open_album_stills(snap).first().map(|(s, _)| s.id)
    }

    pub(crate) fn wipe_target(
        &self,
        on_color_page: bool,
        snap: &GallerySnap<'_>,
    ) -> Option<(PathBuf, WipeParams)> {
        if !on_color_page || !self.wipe_on || self.split_screen_on {
            return None;
        }
        let id = self.active_wipe_still_id(snap)?;
        let (_, path) = Self::find_still(snap, id)?;
        Some((path, self.wipe))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn set_gallery(
        &mut self,
        p: Option<&Project>,
        pg: &PowerGrades,
        album: Option<AlbumId>,
        albums: Option<bool>,
        memories: Option<bool>,
        album_sort: Option<AlbumSort>,
        album_sort_order: Option<SortOrder>,
    ) -> Result<(), String> {
        if let Some(id) = album {
            let known = p.is_some_and(|p| p.album(id).is_some()) || pg.album(id).is_some();
            if !known {
                return Err(format!("No album {id}"));
            }
            self.album = Some(id);
        }
        self.albums = albums.unwrap_or(self.albums);
        self.memories = memories.unwrap_or(self.memories);
        self.album_sort = album_sort.unwrap_or(self.album_sort);
        self.album_sort_order = album_sort_order.unwrap_or(self.album_sort_order);
        Ok(())
    }

    pub(crate) fn set_wipe(&mut self, snap: &GallerySnap<'_>, set: WipeSet) -> Result<(), String> {
        match set.still {
            None => {}
            Some(None) => self.wipe_still = None,
            Some(Some(id)) if Self::find_still(snap, id).is_some() => self.wipe_still = Some(id),
            Some(Some(id)) => return Err(format!("No still {id}")),
        }
        if let Some(style) = set.style {
            self.wipe.style = style;
        }
        if let Some(invert) = set.invert {
            self.wipe.invert = invert;
        }
        if let Some(position) = set.position {
            self.wipe.position = position.clamp(0.0, 1.0);
        }
        if let Some(angle) = set.angle {
            self.wipe.angle = angle.clamp(-180.0, 180.0);
        }
        if let Some(rect) = set.box_rect {
            let [x0, y0, x1, y1] = rect.map(|v| v.clamp(0.0, 1.0));
            self.wipe.box_rect = [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)];
        }
        if let Some(on) = set.on {
            self.wipe_on = on;
            if on {
                self.split_screen_on = false;
            }
        }
        Ok(())
    }

    pub(crate) fn toggle_wipe(&mut self, snap: &GallerySnap<'_>) {
        let on = !self.wipe_on;
        let _ = self.set_wipe(
            snap,
            WipeSet {
                on: Some(on),
                ..Default::default()
            },
        );
    }

    pub(crate) fn step_wipe_still(&mut self, snap: &GallerySnap<'_>, delta: isize) {
        let list = self.open_album_stills(snap);
        if list.is_empty() {
            return;
        }
        let cur = self
            .active_wipe_still_id(snap)
            .and_then(|id| list.iter().position(|(s, _)| s.id == id))
            .unwrap_or(0);
        let len = list.len() as isize;
        let next = (cur as isize + delta).rem_euclid(len) as usize;
        self.wipe_still = Some(list[next].0.id);
        self.wipe_on = true;
        self.split_screen_on = false;
    }

    pub(crate) fn set_preview_memory(
        &mut self,
        p: Option<&Project>,
        sheet_id: &SheetId,
        level: GradeLevel,
        color_clip: Option<ClipId>,
        on: bool,
    ) -> Option<Request> {
        match on {
            true => {
                if self.preview_memory.is_some() {
                    return None;
                }
                let p = p?;
                let size = p.frame_size();
                let (clip, grade) = match level {
                    GradeLevel::Timeline => (
                        None,
                        p.timeline_grade()
                            .cloned()
                            .unwrap_or_else(|| Grade::usual(size)),
                    ),
                    _ => {
                        let clip = color_clip?;
                        let g = match level.group() {
                            Some(side) => lookup::color_groups::side_of(p, sheet_id, clip, side)
                                .ok()
                                .flatten()
                                .map_or_else(|| Grade::usual(size), Cow::into_owned),
                            None => lookup::grade::whole(p, sheet_id, clip)
                                .ok()
                                .flatten()
                                .unwrap_or_else(|| Grade::usual(size)),
                        };
                        (Some(clip), g)
                    }
                };
                let grade = Copied::new(grade, p.fps());
                self.preview_memory = Some(PreviewSnapshot { level, clip, grade });
                None
            }
            false => {
                let snap = self.preview_memory.take()?;
                Some(Request::Color(ColorCommand::GradeApply(GradeApply {
                    grade: Some(snap.grade.raw().clone()),
                    fps: Some(snap.grade.fps()),
                    level: snap.level,
                    exact: true,
                    clips: snap.clip.map(|c| OneOrMany::One(ClipRef::Id(c))),
                    ..Default::default()
                })))
            }
        }
    }

    fn take_gallery_replies(&mut self, selected_stills: &[StillId]) -> Option<Request> {
        if let Some(done) = self
            .pending_album
            .as_ref()
            .and_then(crate::bridge::Answer::take)
        {
            self.pending_album = None;
            if let Ok(r) = done
                && let Answer::Color(ColorAnswer::GalleryAlbumAdd { album }) = r.result
            {
                self.album = Some(album);
            }
        }
        if let Some(done) = self
            .pending_move
            .as_ref()
            .and_then(crate::bridge::Answer::take)
        {
            self.pending_move = None;
            if let Ok(r) = done
                && let Answer::Color(ColorAnswer::GalleryMove { moved }) = r.result
            {
                let moved = |id: StillId| moved.get(&id).copied();
                if let Some(cur) = self.wipe_still
                    && let Some(next) = moved(cur)
                {
                    self.wipe_still = Some(next);
                }
                let mut changed = false;
                let next_sel: Vec<StillId> = (selected_stills.iter())
                    .map(|&id| match moved(id) {
                        Some(new_id) => {
                            changed = true;
                            new_id
                        }
                        None => id,
                    })
                    .collect();
                if changed {
                    return Some(Request::Timeline(TimelineCommand::SelectionSet(
                        SelectionSet {
                            stills: Some(OneOrMany::Many(next_sel)),
                            ..Default::default()
                        },
                    )));
                }
            }
        }
        None
    }

    pub(crate) fn keep_preview_memory_if_moved(
        &mut self,
        level: GradeLevel,
        color_clip: Option<ClipId>,
    ) {
        let Some(snap) = &self.preview_memory else {
            return;
        };
        let clip = match level {
            GradeLevel::Timeline => None,
            _ => color_clip,
        };
        if snap.level != level || snap.clip != clip {
            self.preview_memory = None;
        }
    }

    pub(crate) fn gallery_panel(
        &mut self,
        ui: &mut egui::Ui,
        env: &GalleryPanelEnv<'_>,
    ) -> GalleryOut {
        let mut out = GalleryOut::default();
        self.keep_preview_memory_if_moved(env.level, env.color_clip);
        if let Some(req) = self.take_gallery_replies(env.snap.selected_stills) {
            out.send.push(req);
        }
        let mut act = None;
        ui.horizontal(|ui| {
            let on = self.albums;
            let list = egui::Button::selectable(on, egui_phosphor::regular::FOLDERS);
            if ui.add(list).on_hover_text("Albums").clicked() {
                act = Some(Act::Albums(!on));
            }
            let on = self.memories;
            let bank = egui::Button::selectable(on, egui_phosphor::regular::SQUARES_FOUR);
            if ui.add(bank).on_hover_text("Memories").clicked() {
                act = Some(Act::Memories(!on));
            }
            let previewing = self.preview_memory.is_some();
            let prev = egui::Button::selectable(previewing, egui_phosphor::regular::EYE);
            if ui.add(prev).on_hover_text("Preview Memory").clicked() {
                act = Some(Act::PreviewMemory);
            }
            ui.label(RichText::new("Gallery").strong());
        });
        let Some(p) = &env.project else {
            return out;
        };
        let shown = self.shown_album(env.snap.project, env.snap.powergrades);
        let area = ui.available_rect_before_wrap();
        let back = ui.interact(area, ui.make_persistent_id("gallery-area"), Sense::click());
        let mut set = None;
        back.context_menu(|ui| {
            set = gallery_menu(ui, &p.settings, shown, &mut act);
        });
        if let Some(set) = set {
            out.send
                .push(Request::Project(ProjectCommand::ProjectSet(set)));
        }
        self.take_loaded(ui.ctx());
        ui.horizontal_top(|ui| {
            if self.albums {
                self.album_list(ui, p, env.snap.powergrades, shown, &mut act);
                ui.separator();
            }
            ui.vertical(|ui| {
                if self.memories {
                    self.memory_bank(ui, p, env, &mut act);
                    ui.separator();
                }
                self.still_grid(ui, p, env, shown, &mut act);
            });
        });
        out.send.extend(self.gallery_import_tick());
        if let Some(req) = self.remove_album_window(ui.ctx(), p, env.snap.powergrades) {
            out.send.push(req);
        }
        out.send.extend(self.export_stills_window(ui.ctx(), p));
        self.gallery_act(env, act, &mut out);
        out
    }

    fn album_list(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        pg: &PowerGrades,
        shown: Option<AlbumId>,
        act: &mut Option<Act>,
    ) {
        let sort = self.album_sort;
        let order = self.album_sort_order;
        let still_albums: Vec<Album> = sorted_albums(&p.albums, sort, order)
            .into_iter()
            .cloned()
            .collect();
        let pg_albums: Vec<Album> = sorted_albums(&pg.albums, sort, order)
            .into_iter()
            .cloned()
            .collect();
        ui.vertical(|ui| {
            ui.set_width(ALBUMS_WIDTH);
            for a in &still_albums {
                self.album_row(ui, a, shown, act);
            }
            ui.separator();
            ui.label(dim("PowerGrades").small());
            for a in &pg_albums {
                self.album_row(ui, a, shown, act);
            }
            let rest = ui.available_size().max(vec2(ALBUMS_WIDTH, 24.0));
            let below = ui.allocate_response(rest, Sense::click());
            below.context_menu(|ui| {
                album_context_menu(ui, None, (sort, order), act);
            });
        });
    }

    fn memory_bank(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        env: &GalleryPanelEnv<'_>,
        act: &mut Option<Act>,
    ) {
        let dir = env.snap.still_dir;
        let height = (PICTURE.y * ui.ctx().pixels_per_point()).round().max(1.0) as u32;
        let colors = theme::colors();
        let font = egui::TextStyle::Small.resolve(ui.style());
        let open_album = self.shown_album(env.snap.project, env.snap.powergrades);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(SLOT_GAP, SLOT_GAP);
            for slot in 'A'..='Z' {
                let memory = p.memory(slot);
                let sense = match memory.is_some() {
                    true => Sense::click_and_drag(),
                    false => Sense::click(),
                };
                let (rect, r) = ui.allocate_exact_size(SLOT, sense);
                if memory.is_some() {
                    r.dnd_set_drag_payload(DraggedMemory(slot));
                }
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, 2.0, Color32::BLACK);
                if let Some(m) = memory
                    && ui.is_rect_visible(rect)
                    && let Some((texture, size)) =
                        self.texture(ui.ctx(), env.live, &dir.join(&m.picture), height)
                {
                    let shown = Rect::from_center_size(rect.center(), fit(size, SLOT));
                    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    painter.image(texture, shown, uv, Color32::WHITE);
                }
                let corner = rect.left_top() + vec2(3.0, 1.0);
                let letter = slot.to_string();
                painter.text(corner, Align2::LEFT_TOP, letter, font.clone(), colors.text);
                if r.dnd_hover_payload::<DraggedStills>().is_some() {
                    let stroke = Stroke::new(2.0, colors.accent);
                    painter.rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
                }
                if let Some(dropped) = r.dnd_release_payload::<DraggedStills>()
                    && let Some(first) = dropped.0.first()
                {
                    *act = Some(Act::ToMemory(*first, slot));
                }
                if memory.is_none() {
                    continue;
                }
                if r.middle_clicked() {
                    *act = Some(Act::ApplyMemory(slot));
                }
                let clip_mode = env.level == GradeLevel::Clip;
                r.context_menu(|ui| {
                    if ui.button("Apply Grade").clicked() {
                        *act = Some(Act::ApplyMemory(slot));
                        ui.close();
                    }
                    if ui
                        .add_enabled(clip_mode, egui::Button::new("Apply Active Layer"))
                        .clicked()
                    {
                        *act = Some(Act::ApplyMemoryLayer(slot));
                        ui.close();
                    }
                    if let Some(album) = open_album
                        && ui.button("Copy to Gallery").clicked()
                    {
                        *act = Some(Act::MemoryToStill(slot, album));
                        ui.close();
                    }
                    if ui.button("Clear").clicked() {
                        *act = Some(Act::ClearMemory(slot));
                        ui.close();
                    }
                });
            }
        });
    }

    fn still_grid(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        env: &GalleryPanelEnv<'_>,
        shown: Option<AlbumId>,
        act: &mut Option<Act>,
    ) {
        let is_pg = shown.is_some_and(is_powergrade_album);
        let dir = match is_pg {
            true => env.snap.powergrades_dir,
            false => env.snap.still_dir,
        };
        let stills: Vec<(Still, String)> = match (shown, is_pg) {
            (Some(album), true) => numbered_in(&env.snap.powergrades.stills, album)
                .into_iter()
                .map(|(s, n)| (s.clone(), n))
                .collect(),
            (Some(album), false) => numbered_in(&p.stills, album)
                .into_iter()
                .map(|(s, n)| (s.clone(), n))
                .collect(),
            (None, _) => Vec::new(),
        };
        let colors = theme::colors();
        let drop_rect = ui.available_rect_before_wrap();
        let drop_zone = ui.interact(
            drop_rect,
            ui.make_persistent_id("gallery-still-drop"),
            Sense::hover(),
        );
        if drop_zone.dnd_hover_payload::<DraggedMemory>().is_some() {
            let stroke = Stroke::new(2.0, colors.accent);
            ui.painter()
                .rect_stroke(drop_rect, 2.0, stroke, egui::StrokeKind::Inside);
        }
        if let Some(mem) = drop_zone.dnd_release_payload::<DraggedMemory>()
            && let Some(album) = shown
        {
            *act = Some(Act::MemoryToStill(mem.0, album));
        }
        if stills.is_empty() {
            ui.label(dim("No Stills"));
            return;
        }
        let selected: Vec<StillId> = (env.snap.selected_stills.iter())
            .filter(|id| stills.iter().any(|(s, _)| s.id == **id))
            .copied()
            .collect();
        let wipe_id = self
            .wipe_on
            .then(|| self.active_wipe_still_id(&env.snap))
            .flatten();
        let height = (PICTURE.y * ui.ctx().pixels_per_point()).round().max(1.0) as u32;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(CELL_GAP, CELL_GAP);
                    for (s, number) in &stills {
                        let chosen = selected.contains(&s.id);
                        let wiping = wipe_id == Some(s.id);
                        let cell = ui.vertical(|ui| {
                            ui.set_width(PICTURE.x);
                            let sense = Sense::click_and_drag();
                            let (rect, picture) = ui.allocate_exact_size(PICTURE, sense);
                            let painter = ui.painter_at(rect);
                            painter.rect_filled(rect, 2.0, colors.panel_dark);
                            let path = dir.join(&s.picture);
                            if ui.is_rect_visible(rect)
                                && let Some((texture, size)) =
                                    self.texture(ui.ctx(), env.live, &path, height)
                            {
                                let shown =
                                    Rect::from_center_size(rect.center(), fit(size, PICTURE));
                                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                                painter.image(texture, shown, uv, Color32::WHITE);
                            }
                            if wiping {
                                let stroke = Stroke::new(2.0, Color32::WHITE);
                                painter.rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
                            } else if chosen {
                                let stroke = Stroke::new(2.0, colors.accent);
                                painter.rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
                            }
                            let id_resp = ui.add(
                                egui::Label::new(dim(number.as_str()).small())
                                    .truncate()
                                    .sense(Sense::click()),
                            );
                            let labeling = (self.labeling.as_mut()).filter(|l| l.still == s.id);
                            let mut label_dbl = false;
                            match labeling {
                                Some(l) => label_field(ui, l, act),
                                None if s.label.is_empty() => {}
                                None => {
                                    let label = egui::Label::new(s.label.as_str())
                                        .truncate()
                                        .sense(Sense::click());
                                    label_dbl = ui.add(label).double_clicked();
                                }
                            }
                            (picture, id_resp.double_clicked() || label_dbl)
                        });
                        let (picture, under_dbl) = cell.inner;
                        let mine = match chosen {
                            true => selected.clone(),
                            false => vec![s.id],
                        };
                        picture.dnd_set_drag_payload(DraggedStills(mine.clone()));
                        if picture.double_clicked() || under_dbl {
                            *act = Some(Act::WipeStill(s.id));
                        } else if picture.clicked() {
                            let toggle = ui.input(|i| i.modifiers.command);
                            *act = Some(Act::Pick(s.id, toggle));
                        }
                        if picture.middle_clicked() {
                            *act = Some(Act::Apply(s.id));
                        }
                        if picture.secondary_clicked() && !chosen {
                            *act = Some(Act::Pick(s.id, false));
                        }
                        let level = env.level;
                        let clip_mode = level == GradeLevel::Clip;
                        let timeline_mode = level == GradeLevel::Timeline;
                        picture.context_menu(|ui| {
                            if ui.button("Apply Grade").clicked() {
                                *act = Some(Act::Apply(s.id));
                                ui.close();
                            }
                            if ui
                                .add_enabled(clip_mode, egui::Button::new("Apply Active Layer"))
                                .clicked()
                            {
                                *act = Some(Act::ApplyLayer(s.id));
                                ui.close();
                            }
                            if timeline_mode && ui.button("Add Correction (Clip)").clicked() {
                                *act = Some(Act::ApplyClip(s.id));
                                ui.close();
                            }
                            if ui.button("Append Node Graph").clicked() {
                                *act = Some(Act::Append(s.id));
                                ui.close();
                            }
                            let wipe_label = match wiping {
                                true => "Stop Wipe",
                                false => "Display Wipe",
                            };
                            if ui.button(wipe_label).clicked() {
                                *act = Some(Act::WipeStill(s.id));
                                ui.close();
                            }
                            if ui.button("Delete Selected").clicked() {
                                *act = Some(Act::Delete(mine.clone()));
                                ui.close();
                            }
                            if ui.button("Change Label").clicked() {
                                *act = Some(Act::StartLabel(s.id, s.label.clone()));
                                ui.close();
                            }
                            ui.separator();
                            if ui.button("Export...").clicked() {
                                *act = Some(Act::Export(mine.clone(), None, false));
                                ui.close();
                            }
                            if ui.button("Export With Display LUT...").clicked() {
                                *act = Some(Act::Export(mine, None, true));
                                ui.close();
                            }
                            if ui.button("Import...").clicked() {
                                *act = Some(Act::Import(false));
                                ui.close();
                            }
                            if ui.button("Import With Output LUT...").clicked() {
                                *act = Some(Act::Import(true));
                                ui.close();
                            }
                            let mut use_labels = p.settings.use_labels_on_still_export;
                            if ui
                                .checkbox(&mut use_labels, "Use Labels on Still Export")
                                .clicked()
                            {
                                *act = Some(Act::UseLabels(use_labels));
                                ui.close();
                            }
                        });
                    }
                });
            });
    }

    fn remove_album_window(
        &mut self,
        ctx: &egui::Context,
        p: &Project,
        pg: &PowerGrades,
    ) -> Option<Request> {
        let id = self.removing.take()?;
        let album = p.album(id).or_else(|| pg.album(id))?;
        let name = album.name.clone();
        let (mut open, mut delete, mut cancel) = (true, false, false);
        dialog::window(ctx, "Remove Album", &mut open, |ui| {
            ui.label(format!("Delete {name} and its stills?"));
            dialog::footer(ui, |ui| {
                delete = dialog::main_button(ui, "Delete", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if delete {
            return Some(Request::Color(ColorCommand::GalleryAlbumRemove {
                album: id,
            }));
        } else if open && !cancel {
            self.removing = Some(id);
        }
        None
    }

    fn export_stills_window(&mut self, ctx: &egui::Context, p: &Project) -> Vec<Request> {
        let mut send = Vec::new();
        let Some(mut dlg) = self.exporting.take() else {
            return send;
        };
        let title = match dlg.with_display_lut {
            true => "Export With Display LUT",
            false => "Export Stills",
        };
        let (mut open, mut export, mut cancel) = (true, false, false);
        let mut use_labels = p.settings.use_labels_on_still_export;
        let mut labels_changed = false;
        dialog::window(ctx, title, &mut open, |ui| {
            dialog::form(ui, "export-stills-form", |ui| {
                dialog::row(ui, "Folder", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut dlg.folder).desired_width(210.0));
                    if let Some(picked) = &dlg.picking_folder
                        && let Some(got) = picked.take()
                    {
                        dlg.picking_folder = None;
                        if let Some(dir) = got {
                            dlg.folder = dir.to_string_lossy().into_owned();
                        }
                    }
                    if ui.button("Browse").clicked() {
                        dlg.picking_folder = Some(Picked::folder(ui.ctx(), "Export Folder"));
                    }
                });
                dialog::row(ui, "Format", |ui| {
                    dialog::pick(
                        ui,
                        "still-export-format",
                        &mut dlg.format,
                        StillFormat::ALL,
                        |fmt| fmt.label(),
                    );
                });
                dialog::row(ui, "Prefix", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut dlg.prefix).desired_width(210.0));
                });
                dialog::row(ui, "Labels", |ui| {
                    labels_changed = ui
                        .checkbox(&mut use_labels, "Use Labels on Still Export")
                        .clicked();
                });
            });
            if dlg.with_display_lut && p.settings.viewer_lut_file().is_none() {
                dialog::note(ui, "No Display LUT Selected");
            }
            let ready = !dlg.folder.trim().is_empty();
            dialog::footer(ui, |ui| {
                export = dialog::main_button(ui, "Export", ready);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if labels_changed {
            send.push(Request::Project(ProjectCommand::ProjectSet(ProjectSet {
                use_labels_on_still_export: Some(use_labels),
                ..Default::default()
            })));
        }
        if export {
            let mut cmd = GalleryExport::new(PathBuf::from(dlg.folder.trim()));
            cmd.format = Some(dlg.format);
            cmd.with_display_lut = dlg.with_display_lut;
            if !dlg.stills.is_empty() {
                cmd.stills = Some(OneOrMany::Many(dlg.stills));
            } else {
                cmd.album = dlg.album;
            }
            if !dlg.prefix.trim().is_empty() {
                cmd.prefix = Some(dlg.prefix.trim().to_owned());
            }
            send.push(Request::Color(ColorCommand::GalleryExport(cmd)));
        } else if open && !cancel {
            self.exporting = Some(dlg);
        }
        send
    }

    pub(crate) fn queue_import(
        &mut self,
        album: Option<AlbumId>,
        with_output_lut: bool,
        picked: PickedFiles,
    ) {
        self.picking_import.push((album, with_output_lut, picked));
    }

    pub(crate) fn set_pending_album(&mut self, answer: crate::bridge::Answer) {
        self.pending_album = Some(answer);
    }

    pub(crate) fn set_pending_move(&mut self, answer: crate::bridge::Answer) {
        self.pending_move = Some(answer);
    }

    pub(crate) fn gallery_import_tick(&mut self) -> Vec<Request> {
        let mut out = Vec::new();
        for (album, with_output_lut, picked) in std::mem::take(&mut self.picking_import) {
            match picked.take() {
                None => {
                    self.picking_import.push((album, with_output_lut, picked));
                }
                Some(files) if !files.is_empty() => {
                    out.push(Request::Color(ColorCommand::GalleryImport {
                        paths: OneOrMany::Many(files),
                        album,
                        with_output_lut,
                        output_lut: None,
                    }));
                }
                Some(_) => {}
            }
        }
        out
    }

    fn gallery_act(&mut self, env: &GalleryPanelEnv<'_>, act: Option<Act>, out: &mut GalleryOut) {
        match act {
            Some(Act::Pick(id, true)) => {
                let mut stills = env.snap.selected_stills.to_vec();
                match stills.iter().position(|s| *s == id) {
                    Some(i) => {
                        stills.remove(i);
                    }
                    None => stills.push(id),
                }
                out.send
                    .push(Request::Timeline(TimelineCommand::SelectionSet(
                        SelectionSet {
                            stills: Some(OneOrMany::Many(stills)),
                            ..Default::default()
                        },
                    )));
            }
            Some(Act::Pick(id, false)) => {
                out.send
                    .push(Request::Timeline(TimelineCommand::SelectionSet(
                        SelectionSet {
                            stills: Some(OneOrMany::Many(vec![id])),
                            ..Default::default()
                        },
                    )));
            }
            Some(Act::Apply(id)) => out.send.push(Self::apply_still(env.level, id)),
            Some(Act::ApplyLayer(id)) if env.level == GradeLevel::Clip => {
                let mut cmd = GalleryApply::new(id);
                cmd.grade = GradeLevel::Clip;
                cmd.layer = Some(env.layer);
                out.send
                    .push(Request::Color(ColorCommand::GalleryApply(cmd)));
            }
            Some(Act::ApplyLayer(_)) => {}
            Some(Act::ApplyClip(id)) => {
                let mut cmd = GalleryApply::new(id);
                cmd.grade = GradeLevel::Clip;
                out.send
                    .push(Request::Color(ColorCommand::GalleryApply(cmd)));
            }
            Some(Act::Append(id)) => out.send.push(Self::append_still_at(
                env.level,
                env.grade_target.as_ref(),
                id,
                None,
                false,
            )),
            Some(Act::WipeStill(id)) => {
                let same = self.wipe_on && self.active_wipe_still_id(&env.snap) == Some(id);
                let _ = self.set_wipe(
                    &env.snap,
                    WipeSet {
                        on: Some(!same),
                        still: Some(Some(id)),
                        ..Default::default()
                    },
                );
            }
            Some(Act::Delete(stills)) => {
                out.send.push(Request::Color(ColorCommand::GalleryRemove {
                    stills: OneOrMany::Many(stills),
                }))
            }
            Some(Act::Move(stills, album)) => {
                out.ask_move = Some(Request::Color(ColorCommand::GalleryMove {
                    stills: OneOrMany::Many(stills),
                    album,
                }));
            }
            Some(Act::Albums(on)) => {
                out.send
                    .push(Request::Window(WindowCommand::GuiGallery(GuiGallery {
                        albums: Some(on),
                        ..Default::default()
                    })))
            }
            Some(Act::Open(album)) => {
                out.send
                    .push(Request::Window(WindowCommand::GuiGallery(GuiGallery {
                        album: Some(album),
                        ..Default::default()
                    })))
            }
            Some(Act::AddAlbum(kind)) => {
                out.ask_album = Some(Request::Color(ColorCommand::GalleryAlbumAdd {
                    name: None,
                    kind,
                }));
            }
            Some(Act::StartRename(album, text)) => {
                self.renaming = Some(Renaming {
                    album,
                    text,
                    fresh: true,
                });
            }
            Some(Act::Rename(album, name)) => {
                self.renaming = None;
                if !name.trim().is_empty() {
                    out.send
                        .push(Request::Color(ColorCommand::GalleryAlbumRename {
                            album,
                            name: name.trim().to_owned(),
                        }));
                }
            }
            Some(Act::StopRename) => self.renaming = None,
            Some(Act::Remove(album)) => self.removing = Some(album),
            Some(Act::Sort(sort)) => {
                out.send
                    .push(Request::Window(WindowCommand::GuiGallery(GuiGallery {
                        album_sort: Some(sort),
                        ..Default::default()
                    })))
            }
            Some(Act::SortOrder(order)) => {
                out.send
                    .push(Request::Window(WindowCommand::GuiGallery(GuiGallery {
                        album_sort_order: Some(order),
                        ..Default::default()
                    })))
            }
            Some(Act::Memories(on)) => {
                out.send
                    .push(Request::Window(WindowCommand::GuiGallery(GuiGallery {
                        memories: Some(on),
                        ..Default::default()
                    })))
            }
            Some(Act::PreviewMemory) => out.preview_memory = true,
            Some(Act::ToMemory(still, slot)) => {
                out.send
                    .push(Request::Color(ColorCommand::GalleryMemoryCopy {
                        still,
                        memory: slot,
                    }));
            }
            Some(Act::MemoryToStill(slot, album)) => {
                out.send
                    .push(Request::Color(ColorCommand::GalleryMemoryToStill {
                        memory: slot,
                        album: Some(album),
                    }));
            }
            Some(Act::ApplyMemory(slot)) => {
                let mut cmd = GalleryMemoryApply::new(slot);
                cmd.grade = env.level;
                out.send
                    .push(Request::Color(ColorCommand::GalleryMemoryApply(cmd)));
            }
            Some(Act::ApplyMemoryLayer(slot)) if env.level == GradeLevel::Clip => {
                let mut cmd = GalleryMemoryApply::new(slot);
                cmd.grade = GradeLevel::Clip;
                cmd.layer = Some(env.layer);
                out.send
                    .push(Request::Color(ColorCommand::GalleryMemoryApply(cmd)));
            }
            Some(Act::ApplyMemoryLayer(_)) => {}
            Some(Act::ClearMemory(slot)) => {
                out.send
                    .push(Request::Color(ColorCommand::GalleryMemoryClear {
                        memory: slot,
                    }));
            }
            Some(Act::StartLabel(still, text)) => {
                self.labeling = Some(Labeling {
                    still,
                    text,
                    fresh: true,
                });
            }
            Some(Act::Label(still, label)) => {
                self.labeling = None;
                out.send
                    .push(Request::Color(ColorCommand::GalleryLabel { still, label }));
            }
            Some(Act::StopLabel) => self.labeling = None,
            Some(Act::Import(with_output_lut)) => {
                let album = self.shown_album(env.snap.project, env.snap.powergrades);
                out.pick_import = Some((album, with_output_lut));
            }
            Some(Act::Export(stills, album, with_display_lut)) => {
                let folder = env
                    .project_path
                    .and_then(Path::parent)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.exporting = Some(ExportStills {
                    stills,
                    album,
                    folder,
                    prefix: String::new(),
                    format: StillFormat::Dpx,
                    with_display_lut,
                    picking_folder: None,
                });
            }
            Some(Act::UseLabels(on)) => {
                out.send
                    .push(Request::Project(ProjectCommand::ProjectSet(ProjectSet {
                        use_labels_on_still_export: Some(on),
                        ..Default::default()
                    })));
            }
            None => {}
        }
    }

    pub(crate) fn save_memory(position: i64, level: GradeLevel, slot: char) -> Request {
        Request::Color(ColorCommand::GalleryGrab {
            at: Some(TimeSpec::Frames(position)),
            album: None,
            grade: level,
            memory: Some(slot),
        })
    }

    pub(crate) fn apply_still(level: GradeLevel, id: StillId) -> Request {
        let mut cmd = GalleryApply::new(id);
        cmd.grade = level;
        Request::Color(ColorCommand::GalleryApply(cmd))
    }

    pub(crate) fn apply_still_keys(
        position: i64,
        level: GradeLevel,
        id: StillId,
        keys: ApplyKeys,
    ) -> Request {
        let mut cmd = GalleryApply::new(id);
        cmd.grade = level;
        cmd.keyframes = Some(keys);
        if keys == ApplyKeys::CurrentFrame {
            cmd.at = Some(TimeSpec::Frames(position));
        }
        Request::Color(ColorCommand::GalleryApply(cmd))
    }

    pub(crate) fn load_memory(
        p: Option<&Project>,
        level: GradeLevel,
        layer: usize,
        slot: char,
    ) -> Option<Request> {
        if p.is_none_or(|p| p.memory(slot).is_none()) {
            return None;
        }
        let layer = matches!(level, GradeLevel::Clip).then_some(layer);
        Some(Request::Color(ColorCommand::GalleryMemoryLoad {
            memory: slot,
            clips: None,
            layer,
            grade: level,
        }))
    }

    pub(crate) fn append_still_at(
        level: GradeLevel,
        grade_target: Option<&(GradeOf, u32, usize)>,
        id: StillId,
        target: Option<(u32, usize)>,
        compound: bool,
    ) -> Request {
        let mut cmd = GalleryAppend::new(id);
        cmd.grade = level;
        match grade_target {
            Some((GradeOf::Clip(clip, layer), _, _)) => {
                cmd.clips = Some(OneOrMany::One(ClipRef::Id(*clip)));
                cmd.layer = Some(*layer);
            }
            Some((GradeOf::Group(clip, _), _, _)) => {
                cmd.clips = Some(OneOrMany::One(ClipRef::Id(*clip)));
            }
            _ => {}
        }
        if let Some((node, input)) = target {
            cmd.to_node = Some(node);
            cmd.to_input = Some(input);
        }
        cmd.compound = compound;
        Request::Color(ColorCommand::GalleryAppend(cmd))
    }

    pub(crate) fn grab_still(&self, snap: &GallerySnap<'_>, level: GradeLevel) -> Request {
        Request::Color(ColorCommand::GalleryGrab {
            at: Some(TimeSpec::Frames(snap.position)),
            album: self.shown_album(snap.project, snap.powergrades),
            grade: level,
            memory: None,
        })
    }

    pub(crate) fn wipe_controls(
        &mut self,
        on_color_page: bool,
        snap: &GallerySnap<'_>,
        ui: &egui::Ui,
        resp: &Response,
        picture: Rect,
    ) -> bool {
        if !on_color_page
            || !self.wipe_on
            || self.split_screen_on
            || self.active_wipe_still_id(snap).is_none()
        {
            self.box_grab = None;
            return false;
        }
        let painter = ui.painter_at(picture);
        let line_stroke = Stroke::new(1.5, Color32::from_rgba_unmultiplied(255, 255, 255, 210));
        let w = &self.wipe;
        let to_pos = |u: f64, v: f64| {
            pos2(
                picture.left() + u as f32 * picture.width(),
                picture.top() + v as f32 * picture.height(),
            )
        };
        match w.style {
            WipeStyle::Horizontal => {
                let x = picture.left() + w.position as f32 * picture.width();
                painter.line_segment(
                    [pos2(x, picture.top()), pos2(x, picture.bottom())],
                    line_stroke,
                );
            }
            WipeStyle::Vertical => {
                let y = picture.top() + w.position as f32 * picture.height();
                painter.line_segment(
                    [pos2(picture.left(), y), pos2(picture.right(), y)],
                    line_stroke,
                );
            }
            WipeStyle::Diagonal => {
                let c = to_pos(w.position, 0.5);
                let rad = w.angle.to_radians() as f32;
                let dir = vec2(-rad.sin(), rad.cos());
                let span = picture.width().hypot(picture.height());
                painter.line_segment([c - dir * span, c + dir * span], line_stroke);
                painter.circle_stroke(c, 5.0, line_stroke);
            }
            WipeStyle::Box => {
                let [x0, y0, x1, y1] = w.box_rect;
                let rect = Rect::from_min_max(to_pos(x0, y0), to_pos(x1, y1));
                painter.rect_stroke(rect, 0.0, line_stroke, egui::StrokeKind::Inside);
            }
            _ => {}
        }
        let hover = ui.input(|i| i.pointer.hover_pos());
        if hover.is_some_and(|p| picture.contains(p)) {
            let icon = match w.style {
                WipeStyle::Horizontal | WipeStyle::Checkerboard | WipeStyle::Mix => {
                    CursorIcon::ResizeHorizontal
                }
                WipeStyle::Vertical | WipeStyle::VenetianBlind => CursorIcon::ResizeVertical,
                WipeStyle::Diagonal | WipeStyle::Box => CursorIcon::Move,
                WipeStyle::Alpha | WipeStyle::Difference => CursorIcon::Default,
            };
            ui.ctx().set_cursor_icon(icon);
        }
        if !resp.dragged_by(egui::PointerButton::Primary) {
            self.box_grab = None;
            return false;
        }
        let Some(pos) = resp.interact_pointer_pos() else {
            return false;
        };
        let u = f64::from(((pos.x - picture.left()) / picture.width().max(1.0)).clamp(0.0, 1.0));
        let v = f64::from(((pos.y - picture.top()) / picture.height().max(1.0)).clamp(0.0, 1.0));
        match self.wipe.style {
            WipeStyle::Horizontal | WipeStyle::Mix | WipeStyle::Checkerboard => {
                self.wipe.position = u;
            }
            WipeStyle::Vertical | WipeStyle::VenetianBlind => {
                self.wipe.position = v;
            }
            WipeStyle::Diagonal => {
                let alt = ui.input(|i| i.modifiers.alt);
                if alt {
                    let c = to_pos(self.wipe.position, 0.5);
                    let d = pos - c;
                    if d.length() > 4.0 {
                        let deg = f64::from(d.y.atan2(d.x).to_degrees());
                        self.wipe.angle = deg.clamp(-180.0, 180.0);
                    }
                } else {
                    self.wipe.position = u;
                }
            }
            WipeStyle::Box => {
                let grab = *self.box_grab.get_or_insert_with(|| {
                    let r = self.wipe.box_rect;
                    let rect = Rect::from_min_max(to_pos(r[0], r[1]), to_pos(r[2], r[3]));
                    let tol = 10.0;
                    if (pos.x - rect.left()).abs() < tol {
                        BoxGrab::Left
                    } else if (pos.x - rect.right()).abs() < tol {
                        BoxGrab::Right
                    } else if (pos.y - rect.top()).abs() < tol {
                        BoxGrab::Top
                    } else if (pos.y - rect.bottom()).abs() < tol {
                        BoxGrab::Bottom
                    } else {
                        BoxGrab::Move(pos, r)
                    }
                });
                let r = &mut self.wipe.box_rect;
                match grab {
                    BoxGrab::Left => r[0] = u.min(r[2] - 0.05).clamp(0.0, 1.0),
                    BoxGrab::Right => r[2] = u.max(r[0] + 0.05).clamp(0.0, 1.0),
                    BoxGrab::Top => r[1] = v.min(r[3] - 0.05).clamp(0.0, 1.0),
                    BoxGrab::Bottom => r[3] = v.max(r[1] + 0.05).clamp(0.0, 1.0),
                    BoxGrab::Move(start, orig) => {
                        let du = f64::from((pos.x - start.x) / picture.width().max(1.0));
                        let dv = f64::from((pos.y - start.y) / picture.height().max(1.0));
                        let w = orig[2] - orig[0];
                        let h = orig[3] - orig[1];
                        let x0 = (orig[0] + du).clamp(0.0, (1.0 - w).max(0.0));
                        let y0 = (orig[1] + dv).clamp(0.0, (1.0 - h).max(0.0));
                        *r = [x0, y0, x0 + w, y0 + h];
                    }
                }
            }
            WipeStyle::Alpha | WipeStyle::Difference => {}
        }
        true
    }

    pub(crate) fn split_screen_view(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        env: &mut SplitEnv<'_>,
    ) -> SplitOut {
        let mut out = SplitOut::default();
        let Some(p) = &env.project else {
            return out;
        };
        let back = ui.allocate_rect(area, Sense::click());
        back.context_menu(|ui| self.split_screen_menu(ui, &env.split_key));
        ui.painter_at(area)
            .rect_filled(area, CornerRadius::ZERO, Color32::from_rgb(12, 12, 13));
        self.take_loaded(ui.ctx());
        let mode = self.split_screen_mode;
        let frame = env.snap.position;
        let active_clip = env.active_clip;
        let active_node = env.active_node;
        let key = SplitKey {
            rev: p.rev,
            mode,
            frame,
            active_clip,
            active_node,
            open_album: self.shown_album(env.snap.project, env.snap.powergrades),
            selected_clips: env.snap.selected_clips.to_vec().into(),
            selected_stills: env.snap.selected_stills.to_vec(),
        };
        let cells = match self.split_cells.get(&key) {
            Some(hit)
                if Arc::ptr_eq(&hit.project, p)
                    && Arc::ptr_eq(&hit.powergrades, env.snap.powergrades) =>
            {
                Arc::clone(&hit.cells)
            }
            _ => {
                let built = Arc::new(self.build_split_cells(
                    &env.snap,
                    env.sheet_id,
                    p,
                    mode,
                    frame,
                    active_clip,
                    active_node,
                ));
                self.split_cells.insert(
                    key,
                    SplitEntry {
                        project: Arc::clone(p),
                        powergrades: Arc::clone(env.snap.powergrades),
                        cells: Arc::clone(&built),
                    },
                );
                built
            }
        };
        if cells.is_empty() {
            ui.painter_at(area).text(
                area.center(),
                Align2::CENTER_CENTER,
                "No Split Screen Items",
                FontId::proportional(14.0),
                theme::colors().text_dim,
            );
            return out;
        }
        let shape = match mode {
            SplitScreenMode::HighlightModes => Some((2, 2)),
            SplitScreenMode::NeighborClips => Some((cells.len(), 1)),
            _ => None,
        };
        let pictures = grid_pictures(area, p, cells.len(), shape);
        let ppp = ui.ctx().pixels_per_point();
        let plan_count = cells
            .iter()
            .filter(|c| matches!(c.source, SplitSource::Frame(..)))
            .count();
        let mut players = env.drawer.map(|d| d.cells(env.cells, ui.ctx()));
        if let Some(players) = &mut players {
            players.engine.keep(plan_count);
        }
        let mut plan_idx = 0usize;
        let mut clicked = None;
        let mut double_clicked = None;
        let mut cell_resps = Vec::with_capacity(cells.len());
        for (i, (cell, picture)) in cells.iter().zip(pictures.iter().copied()).enumerate() {
            let painter = ui.painter_at(picture);
            painter.rect_filled(picture, CornerRadius::ZERO, Color32::BLACK);
            let pixels =
                [picture.width(), picture.height()].map(|x| (x * ppp).round().max(2.0) as u32);
            let texture = match &cell.source {
                SplitSource::Frame(p, at, overlay) => {
                    let slot = plan_idx;
                    plan_idx += 1;
                    let look = CellLook {
                        colors: env.colors,
                        pixels,
                        speed: 0.0,
                    };
                    players.as_mut().and_then(|players| {
                        let frame =
                            players
                                .engine
                                .graded(slot, p, env.sheet_id, (*at, *overlay), look);
                        players.texture(slot, &frame)
                    })
                }
                SplitSource::Still(path) => self
                    .texture(ui.ctx(), env.live, path, pixels[1])
                    .map(|(tex, _)| tex),
            };
            if let Some(tex) = texture {
                painter.image(
                    tex,
                    picture,
                    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            if cell.active && self.split_screen_outline {
                painter.rect_stroke(
                    picture,
                    CornerRadius::ZERO,
                    Stroke::new(2.0, theme::colors().accent),
                    egui::StrokeKind::Inside,
                );
            }
            let pill = Rect::from_min_size(
                pos2(picture.left() + 6.0, picture.bottom() - 22.0),
                vec2((picture.width() - 12.0).min(180.0), 18.0),
            );
            painter.rect_filled(pill, 2.0, Color32::from_black_alpha(170));
            painter.text(
                pill.left_center() + vec2(5.0, 0.0),
                Align2::LEFT_CENTER,
                &cell.label,
                FontId::proportional(11.0),
                Color32::WHITE,
            );
            let r = ui.interact(
                picture,
                ui.scope_id().with(("split-cell", i)),
                Sense::click(),
            );
            if r.double_clicked() {
                double_clicked = Some(cell.action.clone());
            } else if r.clicked() {
                clicked = Some(cell.action.clone());
            }
            cell_resps.push(r);
        }
        for r in cell_resps {
            r.context_menu(|ui| self.split_screen_menu(ui, &env.split_key));
        }
        if let Some(act) = double_clicked {
            if let Some(req) = Self::run_split_action(env.level, act, true) {
                out.send.push(req);
            }
        } else if let Some(act) = clicked
            && let Some(req) = Self::run_split_action(env.level, act, false)
        {
            out.send.push(req);
        }
        ui.add_space(4.0);
        out.draw_footer = true;
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn build_split_cells(
        &self,
        snap: &GallerySnap<'_>,
        sheet_id: &SheetId,
        p: &Arc<Project>,
        mode: SplitScreenMode,
        frame: i64,
        active_clip: Option<ClipId>,
        active_node: u32,
    ) -> Vec<SplitCell> {
        let clip_label = |c: &vidcut_project::model::Clip| -> String {
            c.name
                .clone()
                .or_else(|| p.clip_media(c).map(|m| m.name.clone()))
                .unwrap_or_else(|| c.id.to_string())
        };
        match mode {
            SplitScreenMode::SelectedClips => {
                let mut ids: Vec<ClipId> = snap
                    .selected_clips
                    .iter()
                    .copied()
                    .filter(|&id| p.clip(sheet_id, id).is_some())
                    .take(16)
                    .collect();
                if ids.len() < 2 {
                    ids = p
                        .tracks(sheet_id)
                        .iter()
                        .filter(|t| {
                            t.kind == vidcut_project::model::TrackKind::Video && t.video_enabled
                        })
                        .flat_map(vidcut_project::model::TrackView::every_clip)
                        .filter(|c| c.enabled && lookup::picture::takes_effects(c))
                        .take(16)
                        .map(|c| c.id)
                        .collect();
                }
                ids.into_iter()
                    .filter_map(|id| {
                        let c = p.clip(sheet_id, id)?;
                        let at = if active_clip == Some(id) {
                            frame.clamp(c.start, (c.end() - 1).max(c.start))
                        } else {
                            c.start + (c.duration / 2).max(0)
                        };
                        Some(SplitCell {
                            label: clip_label(&c),
                            active: active_clip == Some(id),
                            source: SplitSource::Frame(Arc::clone(p), at, None),
                            action: SplitAction::Seek(at),
                        })
                    })
                    .collect()
            }
            SplitScreenMode::NeighborClips => {
                let Some(cur) = active_clip else {
                    return Vec::new();
                };
                let all: Vec<vidcut_project::model::Timed<&vidcut_project::model::Clip>> = p
                    .tracks(sheet_id)
                    .iter()
                    .filter(|t| {
                        t.kind == vidcut_project::model::TrackKind::Video && t.video_enabled
                    })
                    .flat_map(vidcut_project::model::TrackView::every_clip)
                    .filter(|c| c.enabled && lookup::picture::takes_effects(c))
                    .collect();
                let Some(pos) = all.iter().position(|c| c.id == cur) else {
                    return Vec::new();
                };
                let pick = [
                    pos.checked_sub(1),
                    Some(pos),
                    (pos + 1 < all.len()).then_some(pos + 1),
                ];
                pick.into_iter()
                    .flatten()
                    .map(|idx| {
                        let c = all[idx];
                        let at = if idx == pos {
                            frame
                        } else {
                            c.start + (c.duration / 2).max(0)
                        };
                        SplitCell {
                            label: clip_label(&c),
                            active: idx == pos,
                            source: SplitSource::Frame(Arc::clone(p), at, None),
                            action: SplitAction::Seek(at),
                        }
                    })
                    .collect()
            }
            SplitScreenMode::CurrentGroup => {
                let Some(cur) = active_clip else {
                    return Vec::new();
                };
                let Some(group) = p.clip(sheet_id, cur).and_then(|c| c.color_group) else {
                    return Vec::new();
                };
                p.tracks(sheet_id)
                    .iter()
                    .filter(|t| {
                        t.kind == vidcut_project::model::TrackKind::Video && t.video_enabled
                    })
                    .flat_map(vidcut_project::model::TrackView::every_clip)
                    .filter(|c| c.enabled && c.color_group == Some(group))
                    .take(16)
                    .map(|c| {
                        let at = if c.id == cur {
                            frame
                        } else {
                            c.start + (c.duration / 2).max(0)
                        };
                        SplitCell {
                            label: clip_label(&c),
                            active: c.id == cur,
                            source: SplitSource::Frame(Arc::clone(p), at, None),
                            action: SplitAction::Seek(at),
                        }
                    })
                    .collect()
            }
            SplitScreenMode::Versions | SplitScreenMode::VersionsAndOriginal => {
                let Some(cur) = active_clip else {
                    return Vec::new();
                };
                version_split_projects(p, sheet_id, mode, cur)
                    .into_iter()
                    .map(|(label, active, vnum, q)| {
                        let action = match vnum {
                            Some(v) => SplitAction::LoadVersion(cur, v),
                            None => SplitAction::None,
                        };
                        SplitCell {
                            label,
                            active,
                            source: SplitSource::Frame(Arc::new(q), frame, None),
                            action,
                        }
                    })
                    .collect()
            }
            SplitScreenMode::SelectedStillImages => {
                let mut out = Vec::new();
                out.push(SplitCell {
                    label: "Current Clip".into(),
                    active: true,
                    source: SplitSource::Frame(Arc::clone(p), frame, None),
                    action: SplitAction::None,
                });
                let picked: Vec<(Still, PathBuf)> = if !snap.selected_stills.is_empty() {
                    snap.selected_stills
                        .iter()
                        .filter_map(|id| Self::find_still(snap, *id))
                        .take(15)
                        .collect()
                } else {
                    self.open_album_stills(snap).into_iter().take(15).collect()
                };
                for (s, path) in picked {
                    let name = match s.label.is_empty() {
                        true => s.id.to_string(),
                        false => s.label.clone(),
                    };
                    out.push(SplitCell {
                        label: name,
                        active: false,
                        source: SplitSource::Still(path),
                        action: SplitAction::ApplyStill(s.id),
                    });
                }
                out
            }
            SplitScreenMode::SelectedStillGrades | SplitScreenMode::SelectedAlbum => {
                let Some(cur) = active_clip else {
                    return Vec::new();
                };
                let stills: Vec<Still> = match mode {
                    SplitScreenMode::SelectedStillGrades if !snap.selected_stills.is_empty() => {
                        snap.selected_stills
                            .iter()
                            .filter_map(|id| Self::find_still(snap, *id).map(|(s, _)| s))
                            .take(16)
                            .collect()
                    }
                    _ => self
                        .open_album_stills(snap)
                        .into_iter()
                        .map(|(s, _)| s)
                        .take(16)
                        .collect(),
                };
                let mut out = Vec::new();
                for s in stills {
                    let mut q = (**p).clone();
                    q.stills = [s.clone()].into();
                    let apply =
                        Request::Color(ColorCommand::GalleryApply(vidcut_commands::GalleryApply {
                            clips: Some(OneOrMany::One(ClipRef::Id(cur))),
                            keyframes: Some(ApplyKeys::None),
                            ..vidcut_commands::GalleryApply::new(s.id)
                        }));
                    let _ = bridge::ask().preview(&mut q, &[apply]);
                    let name = match s.label.is_empty() {
                        true => s.id.to_string(),
                        false => s.label.clone(),
                    };
                    out.push(SplitCell {
                        label: name,
                        active: false,
                        source: SplitSource::Frame(Arc::new(q), frame, None),
                        action: SplitAction::ApplyStill(s.id),
                    });
                }
                out
            }
            SplitScreenMode::HighlightModes => {
                let mut out = Vec::new();
                out.push(SplitCell {
                    label: "Graded".into(),
                    active: true,
                    source: SplitSource::Frame(Arc::clone(p), frame, None),
                    action: SplitAction::None,
                });
                if let Some(cur) = active_clip {
                    out.push(SplitCell {
                        label: "Highlight".into(),
                        active: false,
                        source: SplitSource::Frame(Arc::clone(p), frame, Some((cur, active_node))),
                        action: SplitAction::None,
                    });
                    let mut matte = (**p).clone();
                    if let Ok(Some(mut g)) = lookup::grade::whole(&matte, &matte.open_sheet(), cur)
                    {
                        g.output = Some(GradeLink::key(active_node));
                        let _ = bridge::ask().preview(&mut matte, &[whole_grade(Some(cur), g)]);
                    }
                    out.push(SplitCell {
                        label: "B/W Matte".into(),
                        active: false,
                        source: SplitSource::Frame(Arc::new(matte), frame, None),
                        action: SplitAction::None,
                    });
                    let orig = ungraded_original(p, sheet_id, cur);
                    out.push(SplitCell {
                        label: "Original".into(),
                        active: false,
                        source: SplitSource::Frame(Arc::new(orig), frame, None),
                        action: SplitAction::None,
                    });
                }
                out
            }
        }
    }

    fn run_split_action(level: GradeLevel, action: SplitAction, double: bool) -> Option<Request> {
        match action {
            SplitAction::None => None,
            SplitAction::Seek(at) => Some(Request::Window(WindowCommand::PlayerSeek {
                at: TimeSpec::Frames(at),
                viewer: None,
                fast: false,
            })),
            SplitAction::LoadVersion(clip, version) if double => {
                Some(Request::Color(ColorCommand::GradeVersionLoad {
                    clips: OneOrMany::One(ClipRef::Id(clip)),
                    version,
                    kind: None,
                }))
            }
            SplitAction::ApplyStill(still) if double => {
                let mut cmd = GalleryApply::new(still);
                cmd.grade = level;
                Some(Request::Color(ColorCommand::GalleryApply(cmd)))
            }
            SplitAction::LoadVersion(..) | SplitAction::ApplyStill(_) => None,
        }
    }

    pub(crate) fn split_screen_menu(&mut self, ui: &mut egui::Ui, key: &str) {
        if ui
            .add(egui::Button::selectable(self.split_screen_on, "Split Screen").shortcut_text(key))
            .clicked()
        {
            self.toggle_split_screen();
            ui.close();
        }
        let mut out = self.split_screen_outline;
        if ui.checkbox(&mut out, "Show Outline").clicked() {
            self.set_split_screen(None, None, Some(out));
            ui.close();
        }
        ui.separator();
        for m in SplitScreenMode::ALL {
            if ui.radio(self.split_screen_mode == m, m.label()).clicked() {
                self.set_split_screen(Some(true), Some(m), None);
                ui.close();
            }
        }
    }

    pub(crate) fn wipe_header_menu(&mut self, ui: &mut egui::Ui, snap: &GallerySnap<'_>) {
        let mut on = self.wipe_on;
        if ui.checkbox(&mut on, "Image Wipe").clicked() {
            let _ = self.set_wipe(
                snap,
                WipeSet {
                    on: Some(on),
                    ..Default::default()
                },
            );
            ui.close();
        }
        let mut inv = self.wipe.invert;
        if ui.checkbox(&mut inv, "Invert Wipe").clicked() {
            self.wipe.invert = inv;
            ui.close();
        }
        ui.separator();
        for style in vidcut_project::model::WipeStyle::ALL {
            if ui.radio(self.wipe.style == style, style.label()).clicked() {
                let _ = self.set_wipe(
                    snap,
                    WipeSet {
                        on: Some(true),
                        style: Some(style),
                        ..Default::default()
                    },
                );
                ui.close();
            }
        }
    }

    pub(crate) fn set_split_screen(
        &mut self,
        on: Option<bool>,
        mode: Option<SplitScreenMode>,
        outline: Option<bool>,
    ) {
        if let Some(mode) = mode {
            self.split_screen_mode = mode;
        }
        if let Some(outline) = outline {
            self.split_screen_outline = outline;
        }
        if let Some(on) = on {
            self.split_screen_on = on;
            if on {
                self.wipe_on = false;
            }
        }
    }

    pub(crate) fn invert_wipe(&mut self) {
        self.wipe.invert = !self.wipe.invert;
    }

    pub(crate) fn toggle_split_screen(&mut self) {
        let on = !self.split_screen_on;
        self.set_split_screen(Some(on), None, None);
    }

    pub(crate) fn clear_preview_memory(&mut self) {
        self.preview_memory = None;
    }

    fn album_row(
        &mut self,
        ui: &mut egui::Ui,
        a: &Album,
        shown: Option<AlbumId>,
        act: &mut Option<Act>,
    ) {
        let colors = theme::colors();
        if let Some(r) = (self.renaming.as_mut()).filter(|r| r.album == a.id) {
            if let Some(commit) =
                crate::controls::dialog::focused_line(ui, &mut r.text, &mut r.fresh, ALBUMS_WIDTH)
            {
                *act = Some(match commit {
                    true => Act::Rename(a.id, r.text.clone()),
                    false => Act::StopRename,
                });
            }
            return;
        }
        let on = shown == Some(a.id);
        let item = egui::Button::selectable(on, a.name.as_str()).truncate();
        let r = ui.add_sized([ALBUMS_WIDTH, ui.spacing().interact_size.y], item);
        let hovering = r.dnd_hover_payload::<DraggedStills>().is_some()
            || r.dnd_hover_payload::<DraggedMemory>().is_some();
        if hovering {
            let stroke = Stroke::new(2.0, colors.accent);
            ui.painter()
                .rect_stroke(r.rect, 2.0, stroke, egui::StrokeKind::Inside);
        }
        if let Some(moved) = r.dnd_release_payload::<DraggedStills>() {
            *act = Some(Act::Move(moved.0.clone(), a.id));
        } else if let Some(mem) = r.dnd_release_payload::<DraggedMemory>() {
            *act = Some(Act::MemoryToStill(mem.0, a.id));
        } else if r.double_clicked() {
            *act = Some(Act::StartRename(a.id, a.name.clone()));
        } else if (r.clicked() || r.secondary_clicked()) && !on {
            *act = Some(Act::Open(a.id));
        }
        let sort = self.album_sort;
        let order = self.album_sort_order;
        r.context_menu(|ui| {
            album_context_menu(ui, Some(a.id), (sort, order), act);
        });
    }

    pub(crate) fn split_header_menu(&mut self, ui: &mut egui::Ui) {
        let mut on = self.split_screen_on;
        if ui.checkbox(&mut on, "Split Screen").clicked() {
            self.set_split_screen(Some(on), None, None);
            ui.close();
        }
        let mut out = self.split_screen_outline;
        if ui.checkbox(&mut out, "Show Outline").clicked() {
            self.set_split_screen(None, None, Some(out));
            ui.close();
        }
        ui.separator();
        for m in SplitScreenMode::ALL {
            if ui.radio(self.split_screen_mode == m, m.label()).clicked() {
                self.set_split_screen(Some(true), Some(m), None);
                ui.close();
            }
        }
    }
}

fn ungraded_original(p: &Project, sheet_id: &SheetId, cur: ClipId) -> Project {
    let mut orig = p.clone();
    let size = orig.frame_size();
    let _ = bridge::ask().preview(&mut orig, &[whole_grade(Some(cur), Grade::usual(size))]);
    if let Some((ti, ci)) = orig.find_clip(sheet_id, cur) {
        let mut c = orig.tracks_mut(sheet_id).clip_mut(ti, ci);
        c.color_group = None;
        if let Some(pic) = c.picture.as_deref_mut() {
            pic.pre_clip_grade = None;
        }
    }
    let _ = bridge::ask().preview(&mut orig, &[whole_grade(None, Grade::usual(size))]);
    orig
}

fn whole_grade(clip: Option<ClipId>, grade: Grade) -> Request {
    Request::Color(ColorCommand::GradeApply(vidcut_commands::GradeApply {
        grade: Some(grade),
        level: match clip {
            Some(_) => GradeLevel::Clip,
            None => GradeLevel::Timeline,
        },
        clips: clip.map(|c| OneOrMany::One(ClipRef::Id(c))),
        exact: true,
        ..Default::default()
    }))
}

fn version_split_projects(
    p: &Project,
    sheet_id: &SheetId,
    mode: SplitScreenMode,
    cur: ClipId,
) -> Vec<(String, bool, Option<usize>, Project)> {
    let mut out = Vec::new();
    if mode == SplitScreenMode::VersionsAndOriginal {
        out.push((
            "Original".into(),
            false,
            None,
            ungraded_original(p, sheet_id, cur),
        ));
    }
    let clip_ref = p.clip(sheet_id, cur);
    let (active_ver, names): (usize, Vec<String>) =
        match clip_ref.and_then(|c| c.clip.versions.as_ref()) {
            Some(v) => {
                let remote = clip_ref.into_iter().filter(|_| v.remote);
                let remote = remote.flat_map(|c| lookup::grade_versions::remote(p, c.clip));
                let local = v.local.iter().filter(|_| !v.remote);
                let mut names: Vec<String> = (remote.chain(local).enumerate())
                    .map(|(i, x)| x.shown(i + 1))
                    .collect();
                if names.is_empty() {
                    names.push("Version 1".into());
                }
                (v.current, names)
            }
            None => (1, vec!["Version 1".into()]),
        };
    let cap = if mode == SplitScreenMode::VersionsAndOriginal {
        15
    } else {
        16
    };
    for (i, name) in names.into_iter().take(cap).enumerate() {
        let vnum = i + 1;
        let mut q = p.clone();
        let load = Request::Color(ColorCommand::GradeVersionLoad {
            clips: OneOrMany::One(ClipRef::Id(cur)),
            version: vnum,
            kind: None,
        });
        let _ = bridge::ask().preview(&mut q, &[load]);
        out.push((name, vnum == active_ver, Some(vnum), q));
    }
    out
}

enum SplitSource {
    Frame(Arc<Project>, i64, Option<(ClipId, u32)>),
    Still(PathBuf),
}

#[derive(Clone)]
enum SplitAction {
    None,
    Seek(i64),
    LoadVersion(ClipId, usize),
    ApplyStill(StillId),
}

struct SplitCell {
    label: String,
    active: bool,
    source: SplitSource,
    action: SplitAction,
}

fn album_context_menu(
    ui: &mut egui::Ui,
    album: Option<AlbumId>,
    (sort, order): (AlbumSort, SortOrder),
    act: &mut Option<Act>,
) {
    if ui.button("Add Still Album").clicked() {
        *act = Some(Act::AddAlbum(AlbumKind::Still));
        ui.close();
    }
    if ui.button("Add PowerGrade Album").clicked() {
        *act = Some(Act::AddAlbum(AlbumKind::Powergrade));
        ui.close();
    }
    if let Some(id) = album
        && ui.button("Remove Current Album").clicked()
    {
        *act = Some(Act::Remove(id));
        ui.close();
    }
    ui.separator();
    ui.menu_button("Sort By", |ui| {
        if ui
            .radio(sort == AlbumSort::DateCreated, "Date Created")
            .clicked()
        {
            *act = Some(Act::Sort(AlbumSort::DateCreated));
            ui.close();
        }
        if ui.radio(sort == AlbumSort::Name, "Name").clicked() {
            *act = Some(Act::Sort(AlbumSort::Name));
            ui.close();
        }
        ui.separator();
        if ui
            .radio(order == SortOrder::Ascending, "Ascending")
            .clicked()
        {
            *act = Some(Act::SortOrder(SortOrder::Ascending));
            ui.close();
        }
        if ui
            .radio(order == SortOrder::Descending, "Descending")
            .clicked()
        {
            *act = Some(Act::SortOrder(SortOrder::Descending));
            ui.close();
        }
    });
}

fn label_field(ui: &mut egui::Ui, l: &mut Labeling, act: &mut Option<Act>) {
    if let Some(commit) =
        crate::controls::dialog::focused_line(ui, &mut l.text, &mut l.fresh, PICTURE.x)
    {
        *act = Some(match commit {
            true => Act::Label(l.still, l.text.clone()),
            false => Act::StopLabel,
        });
    }
}

fn gallery_menu(
    ui: &mut egui::Ui,
    s: &Settings,
    shown: Option<AlbumId>,
    act: &mut Option<Act>,
) -> Option<ProjectSet> {
    let mut set = None;
    if ui.button("Import...").clicked() {
        *act = Some(Act::Import(false));
        ui.close();
    }
    if ui.button("Import With Output LUT...").clicked() {
        *act = Some(Act::Import(true));
        ui.close();
    }
    if ui.button("Export...").clicked() {
        *act = Some(Act::Export(Vec::new(), shown, false));
        ui.close();
    }
    if ui.button("Export With Display LUT...").clicked() {
        *act = Some(Act::Export(Vec::new(), shown, true));
        ui.close();
    }
    let mut use_labels = s.use_labels_on_still_export;
    if ui
        .checkbox(&mut use_labels, "Use Labels on Still Export")
        .clicked()
    {
        set = Some(ProjectSet {
            use_labels_on_still_export: Some(use_labels),
            ..Default::default()
        });
        ui.close();
    }
    ui.separator();
    ui.menu_button("Apply Grades Using", |ui| {
        let modes = [
            (ApplyKeys::None, "No Keyframes"),
            (
                ApplyKeys::SourceTimecode,
                "Keyframes Aligning Source Timecode",
            ),
            (ApplyKeys::StartFrames, "Keyframes Aligning Start Frames"),
        ];
        for (keys, name) in modes {
            if ui.radio(s.apply_keys == keys, name).clicked() {
                set = Some(ProjectSet {
                    apply_keys: Some(keys),
                    ..Default::default()
                });
                ui.close();
            }
        }
    });
    ui.menu_button("Preserve Number Of Nodes", |ui| {
        for n in 0..=PRESERVED_NODES {
            if ui.radio(s.preserve_nodes == n, n.to_string()).clicked() {
                set = Some(ProjectSet {
                    preserve_nodes: Some(n),
                    ..Default::default()
                });
                ui.close();
            }
        }
    });
    set
}

fn fit(size: egui::Vec2, into: egui::Vec2) -> egui::Vec2 {
    let aspect = size.x / size.y.max(1.0);
    match aspect > into.x / into.y {
        true => vec2(into.x, into.x / aspect),
        false => vec2(into.y * aspect, into.y),
    }
}

impl Gallery {
    pub(crate) fn state(&self, s: &mut GuiState) {
        s.albums = self.albums;
        s.album_sort = self.album_sort;
        s.album_sort_order = self.album_sort_order;
        s.preview_memory = self.preview_memory.is_some();
        s.wipe_on = self.wipe_on;
        s.wipe = self.wipe;
        s.split_screen_on = self.split_screen_on;
        s.split_screen_mode = self.split_screen_mode;
        s.split_screen_outline = self.split_screen_outline;
        s.memories = self.memories;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use vidcut_project::lookup;
    use vidcut_project::model::{
        GradeNode, GradeVersion, GradeVersions, Media, MediaInfo, VideoInfo,
    };

    fn test_project_with_clip() -> (Project, ClipId) {
        let mut p = Project::new(Settings::default());
        let fps = p.fps();
        let m: Media = serde_json::from_value(json!({
            "id": "m1",
            "path": "clip.mov",
            "name": "clip.mov",
            "size": 1,
            "mtime_ns": 0,
            "info": MediaInfo {
                format: "mov".into(),
                duration: 6.0,
                start_time: 0.0,
                video: Some(VideoInfo {
                    codec: "h264".into(),
                    profile: None,
                    level: None,
                    width: 1920,
                    height: 1080,
                    sar: [1, 1],
                    pix_fmt: "yuv420p".into(),
                    fps,
                    vfr: false,
                    first_pts: 0.0,
                    duration: 6.0,
                    rotation: 0,
                    fields: None,
                    hdr: None,
                    still: false,
                    mastering: None,
                    light: None,
                    hdr10plus: false,
                    alpha: false,
                    dolby_vision: None,
                    raw: None,
                }),
                audio: Vec::new(),
                timecode: None,
            },
        }))
        .unwrap();
        p.media.push(m);
        let clip_id = p.alloc_clip_id();
        let mut c: vidcut_project::model::Timed = serde_json::from_value(json!({
            "id": clip_id,
            "media": "m1",
            "start": 0,
            "duration": 48,
            "source_in": 0,
            "video": true,
            "enabled": true,
        }))
        .unwrap();
        let mut g = Grade::usual(p.frame_size());
        g.nodes
            .push(GradeNode::corrector(None, [0.5, 0.5], p.frame_size()));
        let pic = c.picture.get_or_insert_with(Default::default);
        pic.grade = Some(g.clone());
        c.color_group = Some(p.alloc_color_group_id());
        c.versions = Some(GradeVersions {
            current: 2,
            remote: false,
            local: vec![
                GradeVersion {
                    name: String::new(),
                    grade: Some(g.clone()),
                    render_disabled: false,
                    flat_pass: false,
                },
                GradeVersion {
                    name: "Warm".into(),
                    grade: Some(g.clone()),
                    render_disabled: false,
                    flat_pass: false,
                },
            ],
        });
        p.tracks_mut(&p.open_sheet()).clips_mut(0).push(c);
        let _ = bridge::ask().preview(&mut p, &[whole_grade(None, g)]);
        (p, clip_id)
    }

    #[test]
    fn versions_and_original_bypasses_all_grade_stages_and_labels_unnamed_versions() {
        let (p, c) = test_project_with_clip();
        let cells =
            version_split_projects(&p, &p.open_sheet(), SplitScreenMode::VersionsAndOriginal, c);
        assert_eq!(cells.len(), 3);
        assert_eq!(cells[0].0, "Original");
        assert!(!cells[0].1);
        assert_eq!(cells[0].2, None);
        let orig_clip = cells[0].3.clip(&cells[0].3.open_sheet(), c).unwrap();
        assert!(orig_clip.color_group.is_none());
        assert!(
            lookup::grade::whole(&cells[0].3, &cells[0].3.open_sheet(), c)
                .unwrap()
                .is_none()
        );
        assert!(cells[0].3.timeline_grade().is_none());
        assert_eq!(cells[1].0, "Version 1");
        assert!(!cells[1].1);
        assert_eq!(cells[1].2, Some(1));
        assert_eq!(cells[2].0, "Warm");
        assert!(cells[2].1);
        assert_eq!(cells[2].2, Some(2));
    }

    #[test]
    fn versions_split_caps_at_sixteen_or_fifteen_plus_original() {
        let (mut p, c) = test_project_with_clip();
        let mut clip = p.tracks_mut(&p.open_sheet()).clip_mut(0, 0);
        let list = &mut clip.versions.as_mut().unwrap().local;
        list.clear();
        for i in 1..=18 {
            list.push(GradeVersion {
                name: format!("V{i}"),
                grade: None,
                render_disabled: false,
                flat_pass: false,
            });
        }
        clip.versions.as_mut().unwrap().current = 1;
        drop(clip);
        let plain = version_split_projects(&p, &p.open_sheet(), SplitScreenMode::Versions, c);
        assert_eq!(plain.len(), 16);
        assert_eq!(plain[0].0, "V1");
        assert_eq!(plain[15].0, "V16");
        let with_orig =
            version_split_projects(&p, &p.open_sheet(), SplitScreenMode::VersionsAndOriginal, c);
        assert_eq!(with_orig.len(), 16);
        assert_eq!(with_orig[0].0, "Original");
        assert_eq!(with_orig[15].0, "V15");
    }
}
