mod gpu;
mod scene;
mod waves;

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use eframe::egui::{self, Color32, Painter, Rect};
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, RenderState};
use eframe::wgpu;
use vidcut_core::model::{Clips, RowNo, TrackKind, TrackView};
use vidcut_core::ops::CLIP_COLORS;
use vidcut_core::request::WaveformStyle;

use super::geometry::{Scale, TrackRect};
use super::paint::Look;
use crate::gui::theme;
use gpu::Gpu;
use scene::{KINDS, NONE, Scene};
use waves::Waves;

pub use scene::{Kind, Place, Shown};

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

const TINTS: usize = 32;
const SLOT: u64 = 256;
const SLOTS: u64 = 64;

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

struct Sheet {
    buffer: wgpu::Buffer,
    bound: Option<([u64; 2], wgpu::BindGroup)>,
}

struct Shared {
    gpu: Gpu,
    pipeline: wgpu::RenderPipeline,
    layouts: [wgpu::BindGroupLayout; 3],
    style: wgpu::Buffer,
    styled: Option<Style>,
    sheets: Vec<Sheet>,
    waves: Waves,
    slots: u64,
    pass: Option<u64>,
    used: u64,
}

#[derive(Default)]
pub struct Board {
    shared: Option<Shared>,
    scenes: Vec<(usize, Scene)>,
}

impl std::fmt::Debug for Board {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Board").finish_non_exhaustive()
    }
}

pub struct Stage<'a> {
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
    clips: Range<u32>,
}

impl CallbackTrait for Draw {
    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _: &CallbackResources,
    ) {
        let [w, h] = info.screen_size_px;
        pass.set_viewport(0.0, 0.0, w as f32, h as f32, 0.0, 1.0);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.groups[0], &[self.slot * SLOT as u32]);
        pass.set_bind_group(1, &self.groups[1], &[]);
        pass.set_bind_group(2, &self.groups[2], &[]);
        pass.draw(0..6, self.clips.clone());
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
                source: wgpu::ShaderSource::Wgsl(include_str!("board.wgsl").into()),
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
        ];
        let held = layouts.each_ref().map(Some);
        let pipeline_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("timeline"),
                bind_group_layouts: &held,
                ..Default::default()
            });
        let blend = |src, dst| wgpu::BlendComponent {
            src_factor: src,
            dst_factor: dst,
            operation: wgpu::BlendOperation::Add,
        };
        use wgpu::BlendFactor::{One, OneMinusDstAlpha, OneMinusSrcAlpha};
        let srgb = f64::from(u8::from(render.target_format.is_srgb()));
        let pipeline = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("timeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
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
            });
        Self {
            style: uniform(&gpu, size_of::<Style>() as u64),
            waves: Waves::new(&gpu),
            gpu,
            pipeline,
            layouts,
            styled: None,
            sheets: Vec::new(),
            slots: 0,
            pass: None,
            used: 0,
        }
    }

    fn begin(&mut self, ctx: &egui::Context, style: WaveformStyle) {
        let pass = ctx.cumulative_pass_nr();
        if self.pass != Some(pass) {
            self.pass = Some(pass);
            self.slots = 0;
            self.used += 1;
            self.waves.begin();
        }
        let style = Style::of(style);
        if self.styled != Some(style) {
            (self.gpu.queue).write_buffer(&self.style, 0, bytemuck::bytes_of(&style));
            self.styled = Some(style);
        }
    }

    fn write_row(&mut self, row: &RowUniform) -> (wgpu::BindGroup, u32) {
        let (sheet, slot) = ((self.slots / SLOTS) as usize, self.slots % SLOTS);
        self.slots += 1;
        if sheet == self.sheets.len() {
            self.sheets.push(Sheet {
                buffer: uniform(&self.gpu, SLOT * SLOTS),
                bound: None,
            });
        }
        let made = [self.waves.spots.made(), self.waves.words.made()];
        let sheet = &mut self.sheets[sheet];
        (self.gpu.queue).write_buffer(&sheet.buffer, slot * SLOT, bytemuck::bytes_of(row));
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
}

impl Board {
    pub fn on(render: &RenderState) -> Self {
        Self {
            shared: Some(Shared::new(render)),
            scenes: Vec::new(),
        }
    }

    pub fn stage(
        &mut self,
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
        scene.show(&shared.gpu, &shared.waves, shown);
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
pub struct Spread<'a> {
    pub painter: &'a Painter,
    pub tr: &'a TrackRect,
    pub scale: &'a Scale,
    pub look: &'a Look,
    pub trims: bool,
    pub hovered: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct How {
    pub merged: bool,
    pub linked: bool,
}

impl Stage<'_> {
    pub fn clips(&mut self, at: Spread<'_>, t: TrackView<'_>, row: Clips<'_>, how: How) {
        let order = row.order();
        self.scene.row(&self.shared.gpu, t, order, Kind::Clips);
        self.draw(at, t, (order.row(), Kind::Clips), how, false);
    }

    pub fn outlines(&mut self, at: Spread<'_>, t: TrackView<'_>, row: Clips<'_>, how: How) {
        if self.scene.any_marked() || at.hovered.is_some() {
            self.draw(at, t, (row.order().row(), Kind::Clips), how, true);
        }
    }

    pub fn clips_in(&self, row: Clips<'_>, span: (i64, i64)) -> &[Place] {
        self.places(row, Kind::Clips, span)
    }

    pub fn sounds(&mut self, at: Spread<'_>, t: TrackView<'_>, of: TrackView<'_>, kind: Kind) {
        let order = of.clips.order();
        self.scene.row(&self.shared.gpu, of, order, kind);
        self.draw(at, t, (order.row(), kind), How::default(), false);
    }

    pub fn parts(&mut self, at: Spread<'_>, t: TrackView<'_>) {
        let order = t.clips.order();
        self.scene.row(&self.shared.gpu, t, order, Kind::Parts);
        self.draw(at, t, (order.row(), Kind::Parts), How::default(), false);
    }

    pub fn parts_in(&self, t: TrackView<'_>, span: (i64, i64)) -> &[[Place; 2]] {
        self.places(t.clips, Kind::Parts, span).as_chunks().0
    }

    pub fn part_outlines(&mut self, at: Spread<'_>, t: TrackView<'_>) {
        if self.scene.any_marked() || at.hovered.is_some() {
            let key = (t.clips.order().row(), Kind::Parts);
            self.draw(at, t, key, How::default(), true);
        }
    }

    pub fn sounds_in(&self, of: TrackView<'_>, kind: Kind, span: (i64, i64)) -> &[Place] {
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
        let ctx = at.painter.ctx();
        let ppp = ctx.pixels_per_point();
        let screen = ctx.input(|i| i.viewport_rect().size()) * ppp;
        let r = at.tr.rect;
        let corner = f32::from(theme::clip_corners().nw);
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
        let base = a.clamp(i64::from(i32::MIN / 2), i64::from(i32::MAX / 2));
        let uniform = RowUniform {
            area: [r.left(), r.top(), r.right(), r.bottom()].map(|v| v * ppp),
            screen: [screen.x.round(), screen.y.round()],
            audio_top: at.tr.audio_top * ppp,
            ppp,
            base: base as i32,
            base_x: ((at.scale.origin + base as f64 * at.scale.ppf) * f64::from(ppp)) as f32,
            ppf: (at.scale.ppf * f64::from(ppp)) as f32,
            zoom: look.wave.zoom,
            flags: flags.iter().filter(|f| f.0).fold(0, |all, f| all | f.1),
            lanes: match look.lanes {
                true => t.format.channels().max(1) as u32,
                false => 0,
            },
            hovered: at.hovered.map_or(NONE, |id| scene.media_no(id)),
            corner: match corner {
                0.0 => 0.0,
                r => (r + 0.4) * ppp,
            },
        };
        let (rows, slot) = shared.write_row(&uniform);
        let gpu = &shared.gpu;
        let made = [
            scene.look_store.made(),
            scene.mark_store.made(),
            scene.voice_store.made(),
            scene.path_store.made(),
        ];
        if scene.bound.as_ref().is_none_or(|(at, _)| *at != made) {
            let held = [
                scene.look_store.binding(),
                scene.mark_store.binding(),
                scene.voice_store.binding(),
                scene.path_store.binding(),
            ];
            scene.bound = Some((made, group(gpu, &shared.layouts[1], &held)));
        }
        let (_, clips) = scene.bound.as_ref().expect("bound above");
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
            pipeline: shared.pipeline.clone(),
            groups: [rows, clips.clone(), places.clone()],
            slot,
            clips: part.start as u32..part.end as u32,
        };
        let area = Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::ZERO + screen / ppp);
        (at.painter).add(egui_wgpu::Callback::new_paint_callback(area, draw));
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
