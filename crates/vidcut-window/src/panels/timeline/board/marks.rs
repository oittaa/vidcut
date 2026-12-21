use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use eframe::egui::{
    self, Color32, Context, FontId, Galley, ImageData, Pos2, Rect, TextureId, Vec2,
};
use eframe::wgpu;
use vidcut_base::lru::Lru;

use super::gpu::{Gpu, Store};
use crate::bridge::Picture;
use crate::controls::text::elide;

const MOST: usize = 8192;
const LETTERS: usize = 1 << 18;
const COLORED: u16 = 1 << 15;

#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(in crate::panels::timeline) struct Mark {
    clip: [f32; 4],
    area: [f32; 4],
    at: [f32; 2],
    ink: [u8; 4],
    round: f32,
    fill: [u8; 4],
    first: u32,
    pub(in crate::panels::timeline) letters: u32,
    picture: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(in crate::panels::timeline) struct Letter {
    at: [i16; 2],
    size: [u16; 2],
    from: [u16; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::panels::timeline) struct Font {
    size: u32,
    mono: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::panels::timeline) struct Run {
    first: u32,
    letters: u32,
    pub(in crate::panels::timeline) size: Vec2,
}

#[derive(Debug)]
pub(in crate::panels::timeline) struct Text {
    font: Font,
    lead: String,
    words: String,
    length: usize,
    runs: RefCell<Vec<(usize, Run)>>,
}

pub(in crate::panels::timeline) struct Texts {
    known: HashMap<Font, Lru<String, Rc<Text>, MOST>>,
    letters: Vec<Letter>,
    sent: usize,
    pub(in crate::panels::timeline) store: Store<Letter>,
    ppp: f32,
    pub(in crate::panels::timeline) edition: u64,
}

#[derive(Clone)]
pub(in crate::panels::timeline) struct Frame {
    gpu: Gpu,
    pub(in crate::panels::timeline) layout: wgpu::BindGroupLayout,
    smooth: wgpu::Sampler,
}

pub(in crate::panels::timeline) struct Sheet {
    frame: Frame,
    held: Option<(wgpu::Texture, wgpu::BindGroup)>,
    size: [usize; 2],
    laid: Option<Arc<Galley>>,
}

fn px(r: Rect, ppp: f32) -> [f32; 4] {
    [r.left(), r.top(), r.right(), r.bottom()].map(|v| v * ppp)
}

impl Mark {
    pub(in crate::panels::timeline) fn new(own: Rect, ppp: f32) -> Self {
        Self {
            clip: px(own, ppp).map(f32::round),
            ..Self::zeroed()
        }
    }

    pub(in crate::panels::timeline) fn filled(
        self,
        area: Rect,
        round: f32,
        fill: Color32,
        ppp: f32,
    ) -> Self {
        Self {
            area: px(area, ppp),
            round: round * ppp,
            fill: fill.to_array(),
            ..self
        }
    }

    pub(in crate::panels::timeline) fn shows(
        self,
        picture: &Picture,
        area: Rect,
        tint: Color32,
        ppp: f32,
    ) -> Self {
        let [w, h] = picture.size.map(u32::from);
        Self {
            area: px(area, ppp),
            at: picture.from.map(f32::from),
            ink: tint.to_array(),
            first: w | h << 16,
            picture: 1,
            ..self
        }
    }

    pub(in crate::panels::timeline) fn reads(
        self,
        run: Run,
        at: Pos2,
        ink: Color32,
        ppp: f32,
    ) -> Self {
        Self {
            at: [at.x, at.y].map(|v| (v * ppp).round()),
            ink: ink.to_array(),
            first: run.first,
            letters: run.letters,
            ..self
        }
    }
}

impl Font {
    pub(in crate::panels::timeline) const fn plain(size: f32) -> Self {
        Self {
            size: size.to_bits(),
            mono: false,
        }
    }

    pub(in crate::panels::timeline) const fn mono(size: f32) -> Self {
        Self {
            mono: true,
            ..Self::plain(size)
        }
    }

    fn id(self) -> FontId {
        let size = f32::from_bits(self.size);
        match self.mono {
            true => FontId::monospace(size),
            false => FontId::proportional(size),
        }
    }
}

impl Texts {
    pub(in crate::panels::timeline) fn new(gpu: &Gpu) -> Self {
        Self {
            known: HashMap::new(),
            letters: Vec::new(),
            sent: 0,
            store: Store::new(gpu, "timeline letters"),
            ppp: 0.0,
            edition: 0,
        }
    }

    pub(in crate::panels::timeline) fn begin(&mut self, ppp: f32, cleared: bool) {
        if cleared || self.ppp != ppp || self.letters.len() > LETTERS {
            self.known.clear();
            self.letters.clear();
            self.sent = 0;
            self.ppp = ppp;
            self.edition += 1;
        }
    }

    pub(in crate::panels::timeline) fn of(&mut self, font: Font, words: &str) -> Rc<Text> {
        self.held(font, words, || (String::new(), words.to_string()))
    }

    pub(in crate::panels::timeline) fn led(
        &mut self,
        font: Font,
        lead: String,
        words: String,
    ) -> Rc<Text> {
        let key = format!("{lead}{words}");
        self.held(font, &key, || (lead, words))
    }

    pub(in crate::panels::timeline) fn held(
        &mut self,
        font: Font,
        key: &str,
        make: impl FnOnce() -> (String, String),
    ) -> Rc<Text> {
        let known = self.known.entry(font).or_default();
        if let Some(text) = known.get(key) {
            return text.clone();
        }
        let (lead, words) = make();
        let text = Rc::new(Text {
            font,
            length: words.chars().count(),
            lead,
            words,
            runs: RefCell::default(),
        });
        known.insert(key.to_string(), text.clone());
        text
    }

    pub(in crate::panels::timeline) fn cut(
        &mut self,
        ctx: &Context,
        text: &Text,
        most: usize,
    ) -> Run {
        let at = most.min(text.length);
        let mut runs = text.runs.borrow_mut();
        if let Some((_, run)) = runs.iter().find(|(most, _)| *most == at) {
            return *run;
        }
        let run = self.lay(ctx, text, at);
        runs.push((at, run));
        run
    }

    fn lay(&mut self, ctx: &Context, text: &Text, most: usize) -> Run {
        profiling::function_scope!();
        let words = format!("{}{}", text.lead, elide(&text.words, most));
        let font = text.font.id();
        let galley = ctx.fonts_mut(|f| f.layout_no_wrap(words, font, Color32::WHITE));
        let first = self.letters.len() as u32;
        for row in &galley.rows {
            let vertices = &row.visuals.mesh.vertices;
            for letter in row.glyphs.iter().filter(|g| !g.uv_rect.is_nothing()) {
                let four = letter.first_vertex as usize;
                let at = row.pos + vertices[four].pos.to_vec2();
                let from = letter.uv_rect.min;
                let [w, h] = [0, 1].map(|k| letter.uv_rect.max[k] - from[k]);
                let colored = if letter.is_color { COLORED } else { 0 };
                self.letters.push(Letter {
                    at: [at.x, at.y].map(|v| (v * self.ppp).round() as i16),
                    size: [w | colored, h],
                    from,
                });
            }
        }
        Run {
            first,
            letters: self.letters.len() as u32 - first,
            size: galley.size(),
        }
    }

    pub(in crate::panels::timeline) fn send(&mut self, gpu: &Gpu) {
        if self.sent < self.letters.len() {
            (self.store).write(gpu, &self.letters, self.sent..self.letters.len());
            self.sent = self.letters.len();
        }
    }
}

impl Frame {
    pub(in crate::panels::timeline) fn new(gpu: &Gpu) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let shape = wgpu::BindGroupLayoutDescriptor {
            label: Some("timeline sheet"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        };
        let smooth = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("timeline sheet"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            gpu: gpu.clone(),
            layout: gpu.device.create_bind_group_layout(&shape),
            smooth,
        }
    }

    pub(in crate::panels::timeline) fn bound(&self, view: &wgpu::TextureView) -> wgpu::BindGroup {
        (self.gpu.device).create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("timeline sheet"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.smooth),
                },
            ],
        })
    }
}

impl Sheet {
    pub(in crate::panels::timeline) fn new(frame: Frame) -> Self {
        Self {
            frame,
            held: None,
            size: [0; 2],
            laid: None,
        }
    }

    pub(in crate::panels::timeline) fn begin(&mut self, ctx: &Context) -> bool {
        let (laid, size) = ctx.fonts_mut(|f| {
            let laid = f.layout_no_wrap("A".into(), FontId::default(), Color32::WHITE);
            (laid, f.font_image_resolution())
        });
        let held = |was: &Arc<Galley>| Arc::ptr_eq(was, &laid);
        let cleared = !self.laid.as_ref().is_some_and(held);
        self.laid = Some(laid);
        if self.size != size || self.held.is_none() {
            self.make(size);
            let image = ctx.fonts(|f| f.image());
            self.write([0; 2], &image);
        }
        cleared
    }

    pub(in crate::panels::timeline) fn bound(&self) -> Option<wgpu::BindGroup> {
        self.held.as_ref().map(|(_, bound)| bound.clone())
    }

    fn make(&mut self, size: [usize; 2]) {
        let texture = self
            .frame
            .gpu
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("timeline sheet"),
                size: wgpu::Extent3d {
                    width: size[0] as u32,
                    height: size[1] as u32,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
        let bound = self.frame.bound(&texture.create_view(&Default::default()));
        self.size = size;
        self.held = Some((texture, bound));
    }

    fn write(&self, at: [usize; 2], image: &egui::ColorImage) {
        let Some((texture, _)) = &self.held else {
            return;
        };
        let [w, h] = image.resolution();
        if w == 0 || h == 0 || at[0] + w > self.size[0] || at[1] + h > self.size[1] {
            return;
        }
        self.frame.gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d {
                    x: at[0] as u32,
                    y: at[1] as u32,
                    z: 0,
                },
                ..texture.as_image_copy()
            },
            bytemuck::cast_slice(image.pixels()),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * w as u32),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: w as u32,
                height: h as u32,
                depth_or_array_layers: 1,
            },
        );
    }
}

impl egui::Plugin for Sheet {
    fn debug_name(&self) -> &'static str {
        "timeline letters"
    }

    fn output_hook(&mut self, _: &Context, output: &mut egui::FullOutput) {
        let changes = output.textures_delta.set.get(&TextureId::default());
        for change in changes.into_iter().flatten() {
            let ImageData::Color(image) = &change.image;
            match change.pos {
                Some(at) => self.write(at, image),
                None if image.resolution() == self.size => self.write([0; 2], image),
                None => {}
            }
        }
    }
}
