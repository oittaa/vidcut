mod gpu;
mod items;
mod marks;
mod scene;
mod waves;

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use vidcut_project::model::SheetId;
use vidcut_settings::themes::Theme;

use bytemuck::{Pod, Zeroable};
use eframe::egui::layers::ShapeIdx;
use eframe::egui::{self, Color32, Painter, Rect, Shape, TextureId};
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, RenderState};
use eframe::wgpu;
use vidcut_commands::WaveformStyle;
use vidcut_project::model::{Clips, MediaId, Order, RowNo, TrackKind, TrackView};

use super::details::Detail;
use super::geometry::{Scale, TrackRect};
use super::paint::Look;
use crate::bridge::Picture;
use crate::controls::theme;
use crate::controls::tiles;
use gpu::{Gpu, Sheets};
use items::List;
use marks::{Frame, Mark, Sheet};
use scene::{KINDS, NONE, Scene};
use waves::Waves;

pub(super) use items::{Item, Keyed, Lane, Of};
pub(super) use marks::{Font, Run, Text, Texts};
pub(super) use scene::{Kind, Place, Shown};
use vidcut_project::lookup::CLIP_COLORS;

const PICTURES: u32 = 1;
const WAVES: u32 = 1 << 1;
const CENTERED: u32 = 1 << 2;
const FULL: u32 = 1 << 3;
const BORDERS: u32 = 1 << 4;
const FADES: u32 = 1 << 5;
const VOLUME: u32 = 1 << 6;
const MUTED_TRACK: u32 = 1 << 7;
const HIDDEN_TRACK: u32 = 1 << 8;
const MERGED: u32 = 1 << 9;
const CUT: u32 = 1 << 10;
const OUTLINES: u32 = 1 << 11;
const LINKED: u32 = 1 << 12;
const TRIMS: u32 = 1 << 13;
const PAIRED: u32 = 1 << 14;

pub(super) const COMPACT: u32 = 1;
pub(super) const SPEEDS: u32 = 1 << 1;
pub(super) const ELASTIC: u32 = 1 << 2;
pub(super) const VOLUMES: u32 = 1 << 3;
const ITEM_TRIMS: u32 = 1 << 4;
const ITEM_MARGIN: f64 = 12.0;
const HATCH: f64 = 5.0;

const TINTS: usize = 32;
const SLOT: usize = 256;
const SLOTS: usize = 64;
const MARKS: usize = 4096;

const _: () = assert!(KINDS + CLIP_COLORS.len() <= TINTS);

#[derive(Debug, Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct RowUniform {
    area: [f32; 4],
    screen: [f32; 2],
    audio_top: f32,
    ppp: f32,
    base: i32,
    base_x: f32,
    ppf: f32,
    zoom: f32,
    flags: u32,
    lanes: u32,
    hovered: u32,
    corner: f32,
}

#[derive(Debug, Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Slot {
    row: RowUniform,
    spare: [u32; 48],
}

const _: () = assert!(size_of::<Slot>() == SLOT);

#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
struct Tint {
    picture: [u8; 4],
    sound: [u8; 4],
    bands: [[u8; 4]; 3],
    spare: [u32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
struct Style {
    offline: [u8; 4],
    disabled: [u8; 4],
    wave: [u8; 4],
    lane_line: [u8; 4],
    accent: [u8; 4],
    hover: [u8; 4],
    banded: u32,
    spare: u32,
    tints: [Tint; TINTS],
}

struct Shared {
    gpu: Gpu,
    clips: wgpu::RenderPipeline,
    items: wgpu::RenderPipeline,
    written: wgpu::RenderPipeline,
    layouts: [wgpu::BindGroupLayout; 4],
    style: wgpu::Buffer,
    styled: Option<Style>,
    rows: Sheets<Slot>,
    marks: Sheets<Mark>,
    letters: Option<wgpu::BindGroup>,
    texts: Texts,
    frame: Frame,
    pages: HashMap<TextureId, wgpu::BindGroup>,
    waves: Waves,
    batch: Option<Batch>,
    pass: Option<u64>,
    used: u64,
}

#[derive(Default)]
pub(crate) struct Board {
    shared: Option<Shared>,
    scenes: Vec<(usize, Scene)>,
    theme: Option<Rc<Theme>>,
}

impl std::fmt::Debug for Board {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Board").finish_non_exhaustive()
    }
}

pub(super) struct Stage<'a> {
    shared: &'a mut Shared,
    scene: &'a mut Scene,
    linked: bool,
    paired: bool,
    trims: bool,
}

struct Draw {
    pipeline: wgpu::RenderPipeline,
    groups: [wgpu::BindGroup; 3],
    slot: u32,
    corners: u32,
    shown: Range<u32>,
}

struct Batch {
    painter: Painter,
    at: ShapeIdx,
    draws: Vec<([u32; 4], Draw)>,
}

struct Drawn(Vec<([u32; 4], Draw)>);

impl Batch {
    fn new(painter: &Painter) -> Self {
        let screen = painter.ctx().viewport_rect();
        let painter = painter.with_clip_rect(screen);
        Self {
            at: painter.add(Shape::Noop),
            painter,
            draws: Vec::new(),
        }
    }

    fn joins(&self, painter: &Painter) -> bool {
        let layer = painter.layer_id();
        let last = |g: &egui::layers::GraphicLayers| {
            (g.get(layer)).is_some_and(|l| l.next_idx() == ShapeIdx(self.at.0 + 1))
        };
        self.painter.layer_id() == layer && painter.ctx().graphics(last)
    }

    fn end(self) {
        let screen = self.painter.clip_rect();
        let drawn = egui_wgpu::Callback::new_paint_callback(screen, Drawn(self.draws));
        self.painter.set(self.at, drawn);
    }
}

fn scissor(painter: &Painter) -> [u32; 4] {
    let ppp = painter.ctx().pixels_per_point();
    let inside = painter.clip_rect().intersect(painter.ctx().viewport_rect());
    let [x, y] = [inside.min.x, inside.min.y].map(|v| (v * ppp).round() as u32);
    let [right, low] = [inside.max.x, inside.max.y].map(|v| (v * ppp).round() as u32);
    [x, y, right.saturating_sub(x), low.saturating_sub(y)]
}

impl CallbackTrait for Drawn {
    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _: &CallbackResources,
    ) {
        let [w, h] = info.screen_size_px;
        pass.set_viewport(0.0, 0.0, w as f32, h as f32, 0.0, 1.0);
        let mut last: Option<&([u32; 4], Draw)> = None;
        for now in &self.0 {
            let (area, draw) = now;
            let was = last.map(|(_, draw)| draw);
            if last.is_none_or(|(was, _)| was != area) {
                let [x, y] = [area[0].min(w), area[1].min(h)];
                pass.set_scissor_rect(x, y, area[2].min(w - x), area[3].min(h - y));
            }
            if was.is_none_or(|d| d.pipeline != draw.pipeline) {
                pass.set_pipeline(&draw.pipeline);
            }
            if was.is_none_or(|d| (&d.groups[0], d.slot) != (&draw.groups[0], draw.slot)) {
                pass.set_bind_group(0, &draw.groups[0], &[draw.slot * SLOT as u32]);
            }
            for at in 1..3 {
                if was.is_none_or(|d| d.groups[at] != draw.groups[at]) {
                    pass.set_bind_group(at as u32, &draw.groups[at], &[]);
                }
            }
            pass.draw(0..draw.corners, draw.shown.clone());
            last = Some(now);
        }
    }
}

fn layout(gpu: &Gpu, label: &str, uniforms: &[(u64, bool)], stores: u32) -> wgpu::BindGroupLayout {
    let uniforms = uniforms
        .iter()
        .map(|&(size, moves)| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: moves,
            min_binding_size: std::num::NonZeroU64::new(size),
        });
    let stores = (0..stores).map(|_| wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only: true },
        has_dynamic_offset: false,
        min_binding_size: None,
    });
    let entries: Vec<wgpu::BindGroupLayoutEntry> = (uniforms.chain(stores).enumerate())
        .map(|(at, ty)| wgpu::BindGroupLayoutEntry {
            binding: at as u32,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty,
            count: None,
        })
        .collect();
    (gpu.device).create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &entries,
    })
}

fn group(
    gpu: &Gpu,
    layout: &wgpu::BindGroupLayout,
    held: &[wgpu::BindingResource<'_>],
) -> wgpu::BindGroup {
    let entries: Vec<wgpu::BindGroupEntry<'_>> = (held.iter().enumerate())
        .map(|(at, resource)| wgpu::BindGroupEntry {
            binding: at as u32,
            resource: resource.clone(),
        })
        .collect();
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("timeline"),
        layout,
        entries: &entries,
    })
}

fn uniform(gpu: &Gpu, size: u64) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("timeline rows"),
        size,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Style {
    fn of(style: WaveformStyle) -> Self {
        let c = theme::colors();
        let dim = |t: Color32| {
            let dim = |v: u8| (f32::from(v) * 0.8) as u8;
            Color32::from_rgb(dim(t.r()), dim(t.g()), dim(t.b()))
        };
        let tint = |picture: Color32, sound: Color32| Tint {
            picture: picture.to_array(),
            sound: sound.to_array(),
            bands: (theme::waveform_bands(style, sound))
                .map_or([[0; 4]; 3], |b| b.map(|c| c.to_array())),
            spare: [0; 3],
        };
        let kinds = [c.clip, c.adjustment, c.generator, c.compound];
        let named = CLIP_COLORS.iter().map(|(_, [r, g, b])| {
            let color = Color32::from_rgb(*r, *g, *b);
            (color, dim(color))
        });
        let mut tints = [tint(c.clip, c.audio); TINTS];
        for (at, (picture, sound)) in
            (kinds.into_iter().map(|k| (k, c.audio)).chain(named)).enumerate()
        {
            tints[at] = tint(picture, sound);
        }
        Self {
            offline: c.offline.to_array(),
            disabled: c.clip_disabled.to_array(),
            wave: c.waveform.to_array(),
            lane_line: theme::LANE_LINE.to_array(),
            accent: c.accent.to_array(),
            hover: c.accent.gamma_multiply(0.85).to_array(),
            banded: u32::from(theme::waveform_bands(style, c.audio).is_some()),
            spare: 0,
            tints,
        }
    }
}

impl Shared {
    fn new(render: &RenderState) -> Self {
        let gpu = Gpu::of(render);
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("timeline"),
                source: wgpu::ShaderSource::Wgsl(
                    concat!(
                        include_str!("board.wgsl"),
                        include_str!("items.wgsl"),
                        include_str!("marks.wgsl")
                    )
                    .into(),
                ),
            });
        let layouts = [
            layout(
                &gpu,
                "timeline rows",
                &[
                    (size_of::<RowUniform>() as u64, true),
                    (size_of::<Style>() as u64, false),
                ],
                2,
            ),
            layout(&gpu, "timeline clips", &[], 4),
            layout(&gpu, "timeline places", &[], 1),
            layout(&gpu, "timeline marks", &[], 2),
        ];
        let frame = Frame::new(&gpu);
        let joined = |held: [&wgpu::BindGroupLayout; 3]| {
            (gpu.device).create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("timeline"),
                bind_group_layouts: &held.map(Some),
                ..Default::default()
            })
        };
        let placed = joined([&layouts[0], &layouts[1], &layouts[2]]);
        let written = joined([&layouts[0], &frame.layout, &layouts[3]]);
        let blend = |src, dst| wgpu::BlendComponent {
            src_factor: src,
            dst_factor: dst,
            operation: wgpu::BlendOperation::Add,
        };
        use wgpu::BlendFactor::{One, OneMinusDstAlpha, OneMinusSrcAlpha};
        let srgb = f64::from(u8::from(render.target_format.is_srgb()));
        let pipeline = |layout: &wgpu::PipelineLayout, vertex: &str, fragment: &str| {
            let made = wgpu::RenderPipelineDescriptor {
                label: Some("timeline"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &[("SRGB", srgb)],
                        ..Default::default()
                    },
                    targets: &[Some(wgpu::ColorTargetState {
                        format: render.target_format,
                        blend: Some(wgpu::BlendState {
                            color: blend(One, OneMinusSrcAlpha),
                            alpha: blend(OneMinusDstAlpha, One),
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            };
            gpu.device.create_render_pipeline(&made)
        };
        Self {
            style: uniform(&gpu, size_of::<Style>() as u64),
            waves: Waves::new(&gpu),
            clips: pipeline(&placed, "vs", "fs"),
            items: pipeline(&placed, "vs_item", "fs_item"),
            written: pipeline(&written, "vs_mark", "fs_mark"),
            rows: Sheets::new("timeline rows", wgpu::BufferUsages::UNIFORM, SLOTS),
            marks: Sheets::new("timeline marks", wgpu::BufferUsages::STORAGE, MARKS),
            letters: None,
            texts: Texts::new(&gpu),
            frame,
            pages: HashMap::new(),
            gpu,
            layouts,
            styled: None,
            batch: None,
            pass: None,
            used: 0,
        }
    }

    fn begin(&mut self, ctx: &egui::Context, style: WaveformStyle) {
        let pass = ctx.cumulative_pass_nr();
        if self.pass != Some(pass) {
            self.pass = Some(pass);
            self.rows.begin();
            self.marks.begin();
            self.used += 1;
            self.waves.begin();
            self.write_letters(ctx);
        }
        let style = Style::of(style);
        if self.styled != Some(style) {
            (self.gpu.queue).write_buffer(&self.style, 0, bytemuck::bytes_of(&style));
            self.styled = Some(style);
        }
    }

    fn write_letters(&mut self, ctx: &egui::Context) {
        let begun = |sheet: &mut Sheet| (sheet.begin(ctx), sheet.bound());
        let held = ctx.with_plugin(begun).or_else(|| {
            ctx.add_plugin(Sheet::new(self.frame.clone()));
            ctx.with_plugin(begun)
        });
        if let Some((cleared, letters)) = held {
            self.letters = letters;
            self.texts.begin(ctx.pixels_per_point(), cleared);
        }
    }

    fn write_row(&mut self, row: RowUniform) -> (wgpu::BindGroup, u32) {
        let spare = [0; 48];
        let (sheet, slot) = self.rows.add(&self.gpu, &[Slot { row, spare }]);
        let made = [self.waves.spots.made(), self.waves.words.made()];
        let sheet = &mut self.rows.sheets[sheet];
        if sheet.bound.as_ref().is_none_or(|(at, _)| *at != made) {
            let one = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &sheet.buffer,
                offset: 0,
                size: std::num::NonZeroU64::new(size_of::<RowUniform>() as u64),
            });
            let held = [
                one,
                self.style.as_entire_binding(),
                self.waves.spots.binding(),
                self.waves.words.binding(),
            ];
            sheet.bound = Some((made, group(&self.gpu, &self.layouts[0], &held)));
        }
        let (_, bound) = sheet.bound.as_ref().expect("bound above");
        (bound.clone(), slot as u32)
    }

    fn write_pictures(&mut self, painter: &Painter, mut pictures: Vec<(TextureId, Mark)>) {
        pictures.sort_by_key(|x| x.0);
        for paged in pictures.chunk_by(|a, b| a.0 == b.0) {
            let Some(page) = self.pages.get(&paged[0].0).cloned() else {
                painter.ctx().request_repaint();
                continue;
            };
            let marks: Vec<Mark> = paged.iter().map(|x| x.1).collect();
            self.write_marks(painter, &page, &marks);
        }
    }

    fn write_marks(&mut self, painter: &Painter, sheet_of: &wgpu::BindGroup, marks: &[Mark]) {
        if marks.is_empty() {
            return;
        }
        self.texts.send(&self.gpu);
        let (rows, slot) = self.write_row(RowUniform::plain(painter));
        let made = self.texts.store.made();
        let mut left = marks;
        while !left.is_empty() {
            let (now, later) = left.split_at(self.marks.room().min(left.len()));
            let (sheet, first) = self.marks.add(&self.gpu, now);
            let sheet = &mut self.marks.sheets[sheet];
            if sheet.bound.as_ref().is_none_or(|(at, _)| at[0] != made) {
                let held = [sheet.buffer.as_entire_binding(), self.texts.store.binding()];
                sheet.bound = Some(([made, 0], group(&self.gpu, &self.layouts[3], &held)));
            }
            let (_, written) = sheet.bound.as_ref().expect("bound above");
            let most = now.iter().map(|m| m.letters).max().unwrap_or(0);
            let draw = Draw {
                pipeline: self.written.clone(),
                groups: [rows.clone(), sheet_of.clone(), written.clone()],
                slot,
                corners: 6 * (most + 1),
                shown: first as u32..(first + now.len()) as u32,
            };
            self.draw(painter, draw);
            left = later;
        }
    }

    fn draw(&mut self, painter: &Painter, draw: Draw) {
        if !self.batch.as_ref().is_some_and(|b| b.joins(painter)) {
            self.end_batch();
        }
        let batch = self.batch.get_or_insert_with(|| Batch::new(painter));
        batch.draws.push((scissor(painter), draw));
    }

    fn end_batch(&mut self) {
        if let Some(batch) = self.batch.take() {
            batch.end();
        }
    }

    fn send(&mut self) {
        self.end_batch();
        self.rows.send(&self.gpu);
        self.marks.send(&self.gpu);
    }

    fn clips_of(&self, scene: &mut Scene) -> wgpu::BindGroup {
        let stores = [
            (scene.look_store.made(), scene.look_store.binding()),
            (scene.mark_store.made(), scene.mark_store.binding()),
            (scene.voice_store.made(), scene.voice_store.binding()),
            (scene.path_store.made(), scene.path_store.binding()),
        ];
        let made = stores.each_ref().map(|(made, _)| *made);
        if let Some((at, bound)) = &scene.bound
            && *at == made
        {
            return bound.clone();
        }
        let held = stores.map(|(_, binding)| binding);
        let bound = group(&self.gpu, &self.layouts[1], &held);
        scene.bound = Some((made, bound.clone()));
        bound
    }
}

impl Board {
    pub(crate) fn on(render: &RenderState) -> Self {
        Self {
            shared: Some(Shared::new(render)),
            ..Self::default()
        }
    }

    pub(crate) fn add_page(&mut self, id: TextureId, page: &wgpu::TextureView) {
        if let Some(shared) = &mut self.shared {
            shared.pages.insert(id, shared.frame.bound(page));
        }
    }

    pub(crate) fn drop_page(&mut self, id: TextureId) {
        if let Some(shared) = &mut self.shared {
            shared.pages.remove(&id);
        }
    }
}

impl crate::controls::tiles::TilePages for Board {
    fn add_page(&mut self, id: TextureId, page: &wgpu::TextureView) {
        Self::add_page(self, id, page);
    }

    fn drop_page(&mut self, id: TextureId) {
        Self::drop_page(self, id);
    }
}

impl Board {
    pub(super) fn stage(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        key: usize,
        shown: &Shown<'_>,
        linked: bool,
        style: WaveformStyle,
    ) -> Option<Stage<'_>> {
        profiling::scope!("timeline_stage");
        let shared = self.shared.as_mut()?;
        shared.begin(ctx, style);
        let used = shared.used;
        let theme = theme::current();
        if !(self.theme.as_ref()).is_some_and(|t| Rc::ptr_eq(t, &theme)) {
            self.scenes.iter_mut().for_each(|(_, s)| s.lists.clear());
            self.theme = Some(theme);
        }
        self.scenes.retain(|(_, scene)| scene.used + 600 > used);
        let at = match self.scenes.iter().position(|(k, _)| *k == key) {
            Some(at) => at,
            None => {
                self.scenes.push((key, Scene::new(&shared.gpu)));
                self.scenes.len() - 1
            }
        };
        let scene = &mut self.scenes[at].1;
        if scene.used != used {
            scene.used = used;
            scene.prune();
        }
        scene.show(sheet_id, &shared.gpu, &shared.waves, shown);
        scene.reads(shared.texts.edition);
        Some(Stage {
            shared,
            scene,
            linked,
            paired: shown.paired,
            trims: shown.trims.is_some_and(|t| !t.is_empty()),
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Spread<'a> {
    pub(super) painter: &'a Painter,
    pub(super) tr: &'a TrackRect,
    pub(super) scale: &'a Scale,
    pub(super) look: &'a Look,
    pub(super) trims: bool,
    pub(super) hovered: Option<MediaId>,
}

#[derive(Clone, Copy)]
pub(super) struct Spot<'a> {
    pub(super) painter: &'a Painter,
    pub(super) tr: &'a TrackRect,
    pub(super) scale: &'a Scale,
    pub(super) trims: bool,
    pub(super) flags: u32,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct How {
    pub(super) merged: bool,
    pub(super) linked: bool,
}

pub(super) struct Pen<'a> {
    pub(super) texts: &'a mut Texts,
    pictures: Vec<(TextureId, Mark)>,
    marks: Vec<Mark>,
    ctx: &'a egui::Context,
    pub(super) ppp: f32,
}

impl Pen<'_> {
    pub(super) fn whole(&mut self, text: &Text) -> Run {
        self.cut(text, usize::MAX)
    }

    pub(super) fn cut(&mut self, text: &Text, most: usize) -> Run {
        self.texts.cut(self.ctx, text, most)
    }

    pub(super) fn picture(&mut self, own: Rect, area: Rect, picture: &Picture, tint: Color32) {
        let mark = Mark::new(own, self.ppp).shows(picture, area, tint, self.ppp);
        self.pictures.push((tiles::texture(picture), mark));
    }

    pub(super) fn fill(&mut self, own: Rect, area: Rect, round: f32, fill: Color32) {
        let mark = Mark::new(own, self.ppp);
        (self.marks).push(mark.filled(area, round, fill, self.ppp));
    }

    pub(super) fn write(&mut self, own: Rect, run: Run, at: egui::Pos2, ink: Color32) {
        let mark = Mark::new(own, self.ppp);
        self.marks.push(mark.reads(run, at, ink, self.ppp));
    }

    pub(super) fn tag(
        &mut self,
        own: Rect,
        (area, round, fill): (Rect, f32, Color32),
        (run, at, ink): (Run, egui::Pos2, Color32),
    ) {
        let mark = Mark::new(own, self.ppp).filled(area, round, fill, self.ppp);
        self.marks.push(mark.reads(run, at, ink, self.ppp));
    }
}

impl Drop for Stage<'_> {
    fn drop(&mut self) {
        self.shared.send();
    }
}

impl Stage<'_> {
    pub(super) fn detail(
        &mut self,
        no: usize,
        make: impl FnOnce(&mut Texts) -> Detail,
    ) -> Rc<Detail> {
        self.scene.detail(no, || make(&mut self.shared.texts))
    }

    pub(super) fn written(&mut self, painter: &Painter, draw: impl FnOnce(&mut Pen<'_>)) {
        let ctx = painter.ctx();
        let mut pen = Pen {
            texts: &mut self.shared.texts,
            pictures: Vec::new(),
            marks: Vec::new(),
            ctx,
            ppp: ctx.pixels_per_point(),
        };
        draw(&mut pen);
        let (pictures, marks) = (pen.pictures, pen.marks);
        self.shared.write_pictures(painter, pictures);
        if let Some(letters) = self.shared.letters.clone() {
            self.shared.write_marks(painter, &letters, &marks);
        }
    }

    pub(super) fn clips(&mut self, at: Spread<'_>, t: TrackView<'_>, row: Clips<'_>, how: How) {
        let order = row.order();
        self.scene.row(&self.shared.gpu, t, order, Kind::Clips);
        self.draw(at, t, (order.row(), Kind::Clips), how, false);
    }

    pub(super) fn outlines(&mut self, at: Spread<'_>, t: TrackView<'_>, row: Clips<'_>, how: How) {
        if self.scene.any_marked() || at.hovered.is_some() {
            self.draw(at, t, (row.order().row(), Kind::Clips), how, true);
        }
    }

    pub(super) fn clips_in(&self, row: Clips<'_>, span: (i64, i64)) -> &[Place] {
        self.places(row, Kind::Clips, span)
    }

    pub(super) fn sounds(
        &mut self,
        at: Spread<'_>,
        t: TrackView<'_>,
        of: TrackView<'_>,
        kind: Kind,
    ) {
        let order = of.clips.order();
        self.scene.row(&self.shared.gpu, of, order, kind);
        self.draw(at, t, (order.row(), kind), How::default(), false);
    }

    pub(super) fn parts(&mut self, at: Spread<'_>, t: TrackView<'_>) {
        let order = t.clips.order();
        self.scene.row(&self.shared.gpu, t, order, Kind::Parts);
        self.draw(at, t, (order.row(), Kind::Parts), How::default(), false);
    }

    pub(super) fn parts_in(&self, t: TrackView<'_>, span: (i64, i64)) -> &[[Place; 2]] {
        self.places(t.clips, Kind::Parts, span).as_chunks().0
    }

    pub(super) fn part_outlines(&mut self, at: Spread<'_>, t: TrackView<'_>) {
        if self.scene.any_marked() || at.hovered.is_some() {
            let key = (t.clips.order().row(), Kind::Parts);
            self.draw(at, t, key, How::default(), true);
        }
    }

    pub(super) fn sounds_in(&self, of: TrackView<'_>, kind: Kind, span: (i64, i64)) -> &[Place] {
        self.places(of.clips, kind, span)
    }

    fn places(&self, of: Clips<'_>, kind: Kind, span: (i64, i64)) -> &[Place] {
        let row = self.scene.rows.get(&(of.order().row(), kind));
        row.map_or(&[], |row| &row.places[range(row, kind, span)])
    }

    fn draw(
        &mut self,
        at: Spread<'_>,
        t: TrackView<'_>,
        key: (RowNo, Kind),
        how: How,
        outlines: bool,
    ) {
        profiling::function_scope!();
        let (shared, scene) = (&mut *self.shared, &mut *self.scene);
        let clip = at.painter.clip_rect();
        if !clip.is_positive() || !at.tr.rect.is_positive() {
            return;
        }
        let (a, b) = at.scale.visible(clip.left(), clip.right());
        let Some(row) = scene.rows.get(&key) else {
            return;
        };
        let shown = range(row, key.1, (a - 1, b + 1));
        if shown.is_empty() {
            return;
        }
        let look = at.look;
        let pictures = matches!(key.1, Kind::Clips | Kind::Parts);
        let trims = at.trims && self.trims;
        let waves = look.waveforms || trims;
        if waves && !outlines {
            scene.hear(
                &shared.gpu,
                &mut shared.waves,
                key,
                shown.clone(),
                look.lanes,
            );
            if shared.waves.unsettled() {
                at.painter.ctx().request_repaint();
            }
        }
        scene.send(&shared.gpu);
        let flags = [
            (pictures, PICTURES),
            (look.waveforms, WAVES),
            (look.wave.centered, CENTERED),
            (look.wave.full, FULL),
            (look.wave.borders, BORDERS),
            (look.fades, FADES),
            (look.volume, VOLUME),
            (pictures && t.muted, MUTED_TRACK),
            (pictures && !t.video_enabled, HIDDEN_TRACK),
            (how.merged, MERGED),
            (key.1 == Kind::Parts, CUT),
            (outlines, OUTLINES),
            (how.linked && self.linked, LINKED),
            (trims, TRIMS),
            (self.paired && t.kind == TrackKind::Video, PAIRED),
        ];
        let uniform = RowUniform {
            zoom: look.wave.zoom,
            flags: flags.iter().filter(|f| f.0).fold(0, |all, f| all | f.1),
            lanes: match look.lanes {
                true => t.format.channels().max(1) as u32,
                false => 0,
            },
            hovered: at.hovered.map_or(NONE, |id| scene.media_no(id)),
            ..RowUniform::of(at.painter, at.tr, at.scale, a)
        };
        let (rows, slot) = shared.write_row(uniform);
        let clips = shared.clips_of(scene);
        let gpu = &shared.gpu;
        let row = scene.rows.get_mut(&key).expect("found above");
        let made = row.store.made();
        if row.bound.as_ref().is_none_or(|(at, _)| *at != made) {
            let places = group(gpu, &shared.layouts[2], &[row.store.binding()]);
            row.bound = Some((made, places));
        }
        let (_, places) = row.bound.as_ref().expect("bound above");
        let part = match key.1 {
            Kind::Parts => shown.start / 2..shown.end / 2,
            _ => shown,
        };
        let draw = Draw {
            pipeline: shared.clips.clone(),
            groups: [rows, clips, places.clone()],
            slot,
            corners: 6,
            shown: part.start as u32..part.end as u32,
        };
        shared.draw(at.painter, draw);
    }

    pub(super) fn version(&self) -> u64 {
        self.scene.version
    }

    pub(super) fn edition(&self, row: &Order) -> u64 {
        self.scene.edition(row.row())
    }

    pub(super) fn items<S: 'static>(
        &mut self,
        at: Spot<'_>,
        of: Of,
        same: impl FnOnce(&S) -> bool,
        make: impl FnOnce() -> (S, Vec<Item>),
    ) -> &S {
        self.keep(&of, same, make);
        self.draw_items(at, &of);
        self.scene.lists[&of].from().expect("kept above")
    }

    fn keep<S: 'static>(
        &mut self,
        of: &Of,
        same: impl FnOnce(&S) -> bool,
        make: impl FnOnce() -> (S, Vec<Item>),
    ) {
        let (gpu, scene) = (&self.shared.gpu, &mut *self.scene);
        let used = scene.used;
        let list = scene.lists.entry(*of);
        let list = list.or_insert_with(|| List::new(gpu));
        list.used = used;
        if !list.from().is_some_and(same) {
            profiling::scope!("timeline_items");
            let (from, items) = make();
            list.fill(gpu, from, items);
        }
    }

    fn draw_items(&mut self, at: Spot<'_>, of: &Of) {
        let (shared, scene) = (&mut *self.shared, &mut *self.scene);
        let clip = at.painter.clip_rect();
        if !clip.is_positive() || !at.tr.rect.is_positive() {
            return;
        }
        let list = &scene.lists[of];
        let (a, b) = at.scale.visible(clip.left(), clip.right());
        let margin = (ITEM_MARGIN / at.scale.ppf).ceil() as i64 + 1;
        let shown = list.range((a.saturating_sub(margin), b.saturating_add(margin)));
        if shown.is_empty() {
            return;
        }
        let trims = if at.trims && self.trims {
            ITEM_TRIMS
        } else {
            0
        };
        let uniform = RowUniform {
            zoom: at.scale.origin.rem_euclid(HATCH) as f32,
            flags: at.flags | trims,
            ..RowUniform::of(at.painter, at.tr, at.scale, a)
        };
        let (rows, slot) = shared.write_row(uniform);
        let clips = shared.clips_of(scene);
        let list = scene.lists.get_mut(of).expect("kept above");
        let made = list.store.made();
        if list.bound.as_ref().is_none_or(|(at, _)| *at != made) {
            let held = [list.store.binding()];
            let bound = group(&shared.gpu, &shared.layouts[2], &held);
            list.bound = Some((made, bound));
        }
        let (_, items) = list.bound.as_ref().expect("bound above");
        let draw = Draw {
            pipeline: shared.items.clone(),
            groups: [rows, clips, items.clone()],
            slot,
            corners: 6,
            shown: shown.start as u32..shown.end as u32,
        };
        shared.draw(at.painter, draw);
    }
}

impl RowUniform {
    fn plain(painter: &Painter) -> Self {
        let ctx = painter.ctx();
        let ppp = ctx.pixels_per_point();
        let screen = ctx.input(|i| i.viewport_rect().size()) * ppp;
        Self {
            screen: [screen.x.round(), screen.y.round()],
            ppp,
            ..Self::zeroed()
        }
    }

    fn of(painter: &Painter, tr: &TrackRect, scale: &Scale, first: i64) -> Self {
        let ctx = painter.ctx();
        let ppp = ctx.pixels_per_point();
        let screen = ctx.input(|i| i.viewport_rect().size()) * ppp;
        let r = tr.rect;
        let base = first.clamp(i64::from(i32::MIN / 2), i64::from(i32::MAX / 2));
        Self {
            area: [r.left(), r.top(), r.right(), r.bottom()].map(|v| v * ppp),
            screen: [screen.x.round(), screen.y.round()],
            audio_top: tr.audio_top * ppp,
            ppp,
            base: base as i32,
            base_x: ((scale.origin + base as f64 * scale.ppf) * f64::from(ppp)) as f32,
            ppf: (scale.ppf * f64::from(ppp)) as f32,
            zoom: 1.0,
            flags: 0,
            lanes: 0,
            hovered: NONE,
            corner: match f32::from(theme::clip_corners().nw) {
                0.0 => 0.0,
                r => (r + 0.4) * ppp,
            },
        }
    }
}

fn range(row: &scene::Row, kind: Kind, (a, b): (i64, i64)) -> Range<usize> {
    let places = &row.places;
    if kind == Kind::Parts {
        let parts = places.as_chunks::<2>().0;
        let first = parts.partition_point(|[_, part]| i64::from(part.end) <= a);
        let last = parts.partition_point(|[_, part]| i64::from(part.start) < b);
        return first * 2..last.max(first) * 2;
    }
    let reach = match kind {
        Kind::Sounds => i64::from(row.longest),
        _ => 0,
    };
    let first = match kind {
        Kind::Sounds => places.partition_point(|x| i64::from(x.start) + reach <= a),
        _ => places.partition_point(|x| i64::from(x.end) <= a),
    };
    let last = places.partition_point(|x| i64::from(x.start) < b);
    first..last.max(first)
}
