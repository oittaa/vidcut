use std::ops::Deref;
use std::sync::Arc;

use eframe::egui::{
    self, Color32, FontId, Galley, Id, LayerId, Mesh, Order, Painter, Pos2, Rect, Shape, TextureId,
};
use eframe::egui_wgpu::{RenderState, ScreenDescriptor};
use eframe::wgpu;
use vidcut_core::model::Project;

use super::cues;
use super::geometry::{KEY_GRAB, Row, Rows, Scale};
use super::paint::{self, Assets, Chosen, Look};
use crate::gui::tiles::Tiles;
use crate::live::Selection;
use crate::themes::Theme;

pub struct Same<T>(pub Arc<T>);

impl<T> Clone for Same<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> PartialEq for Same<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> Deref for Same<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

type Waveforms = std::collections::HashMap<String, Arc<vidcut_av::waveform::Waveform>>;
type Titles = std::collections::HashMap<String, TextureId>;
type Ids = std::collections::HashSet<String>;

#[derive(Clone, PartialEq)]
pub struct Scene {
    pub project: Same<Project>,
    pub rows: Rows,
    pub scale: Scale,
    pub looks: Vec<Look>,
    pub compact: bool,
    pub selection: Selection,
    pub linked: bool,
    pub typing: Vec<(String, String)>,
    pub waveforms: Same<Waveforms>,
    pub titles: Same<Titles>,
    pub missing: Same<Ids>,
    pub transcribed: Same<Ids>,
    pub tiles: u64,
    pub keys: Vec<(String, i64)>,
    pub audio_trim: Vec<String>,
    pub sync: bool,
    pub fading: Option<String>,
    pub elastic_view: Option<String>,
    pub hovered_media: Option<String>,
    pub theme: Same<Theme>,
}

impl Scene {
    pub fn assets<'a>(&'a self, tiles: Option<&'a Tiles>, pointer: Option<Pos2>) -> Assets<'a> {
        Assets {
            waveforms: &self.waveforms,
            tiles,
            missing: &self.missing,
            transcribed: &self.transcribed,
            pool: &self.project.media,
            titles: &self.titles,
            keys: &self.keys,
            audio_trim: &self.audio_trim,
            sync: self.sync,
            pointer,
            fading: self.fading.as_deref(),
            elastic_view: self.elastic_view.as_deref(),
            hovered_media: self.hovered_media.as_deref(),
        }
    }

    fn paint(&self, painter: &Painter, tiles: Option<&Tiles>, pointer: Option<Pos2>) {
        let p = &*self.project;
        let assets = self.assets(tiles, pointer);
        let chosen = Chosen {
            clips: &self.selection.clips,
            linked: self.linked,
        };
        let typing: Vec<(&str, &str)> = (self.typing.iter())
            .map(|(id, text)| (id.as_str(), text.as_str()))
            .collect();
        for (row, look) in self.rows.rows.iter().zip(&self.looks) {
            if !row.rect.rect.intersects(painter.clip_rect()) {
                continue;
            }
            let (tr, scale) = (&row.rect, &self.scale);
            if let Some(s) = p.subtitle_track(&row.track) {
                let cues = &self.selection.cues;
                cues::paint_track(
                    painter,
                    tr,
                    scale,
                    s,
                    &p.speakers,
                    cues,
                    self.compact,
                    &typing,
                );
            } else if let Some(t) = p.track(&row.track) {
                let bands = &self.rows.bands;
                paint::track(painter, tr, scale, p, t, chosen, &assets, *look, bands);
            }
        }
    }

    fn pointed(&self, at: Pos2) -> Vec<Rect> {
        let near = |r: &&Row| r.rect.rect.expand(KEY_GRAB).contains(at);
        let p = &*self.project;
        (self.rows.rows.iter().filter(near))
            .filter_map(|row| {
                let t = p.track(&row.track)?;
                let reach = Rect::from_center_size(at, egui::Vec2::splat(2.0 * KEY_GRAB));
                let x = paint::reach(p, t, &self.scale, reach.x_range())?;
                Some(Rect::from_x_y_ranges(x, row.rect.rect.y_range()))
            })
            .collect()
    }
}

struct Picture {
    view: wgpu::TextureView,
    size: [u32; 2],
    id: TextureId,
}

#[derive(Clone, Copy, PartialEq)]
struct Frame {
    area: Rect,
    scale: f32,
}

impl Frame {
    fn of(painter: &Painter) -> Self {
        let scale = painter.ctx().pixels_per_point();
        let clip = painter.clip_rect();
        Self {
            area: Rect::from_min_max(
                (clip.min.to_vec2() * scale).floor().to_pos2() / scale,
                (clip.max.to_vec2() * scale).ceil().to_pos2() / scale,
            ),
            scale,
        }
    }

    fn size(&self) -> [u32; 2] {
        let size = (self.area.size() * self.scale).round();
        [size.x as u32, size.y as u32]
    }
}

struct Drawn {
    scene: Scene,
    frame: Frame,
    glyphs: Arc<Galley>,
    pass: u64,
    kept: bool,
}

#[derive(Default)]
pub struct Drawing {
    render: Option<RenderState>,
    drawn: Option<Drawn>,
    picture: Option<Picture>,
}

impl std::fmt::Debug for Drawing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Drawing").finish_non_exhaustive()
    }
}

fn glyphs(ctx: &egui::Context) -> Arc<Galley> {
    let font = FontId::proportional(11.0);
    ctx.fonts_mut(|f| f.layout_no_wrap("0".into(), font, Color32::WHITE))
}

impl Drawing {
    pub fn new(render: &RenderState) -> Self {
        Self {
            render: Some(render.clone()).filter(|r| !r.target_format.is_srgb()),
            ..Self::default()
        }
    }

    pub fn show(
        &mut self,
        painter: &Painter,
        scene: &Scene,
        tiles: Option<&Tiles>,
        pointer: Option<Pos2>,
    ) {
        profiling::function_scope!();
        let frame = Frame::of(painter);
        let mut drawn = self
            .drawn
            .take()
            .filter(|d| d.frame == frame && d.scene == *scene);
        if let Some(d) = &mut drawn {
            d.kept = d.kept || self.keep(painter, d, tiles);
            if d.kept
                && let Some(picture) = &self.picture
            {
                let mut mesh = Mesh::with_texture(picture.id);
                let whole = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                mesh.add_rect_with_uv(frame.area, whole, Color32::WHITE);
                painter.add(Shape::mesh(mesh));
                for part in pointer.map_or(Vec::new(), |at| d.scene.pointed(at)) {
                    let part = part.intersect(painter.clip_rect());
                    d.scene.paint(&painter.with_clip_rect(part), tiles, pointer);
                }
                self.drawn = drawn;
                return;
            }
        }
        scene.paint(painter, tiles, pointer);
        self.drawn = Some(Drawn {
            scene: scene.clone(),
            frame,
            glyphs: glyphs(painter.ctx()),
            pass: painter.ctx().cumulative_frame_nr(),
            kept: false,
        });
    }

    fn keep(&mut self, painter: &Painter, d: &Drawn, tiles: Option<&Tiles>) -> bool {
        profiling::function_scope!();
        let ctx = painter.ctx();
        let Some(render) = &self.render else {
            return false;
        };
        let size = d.frame.size();
        let most = render.device.limits().max_texture_dimension_2d;
        if tiles.is_some_and(Tiles::waiting)
            || ctx.cumulative_frame_nr() == d.pass
            || size.iter().any(|&side| side == 0 || side > most)
            || !Arc::ptr_eq(&glyphs(ctx), &d.glyphs)
        {
            return false;
        }
        let layer = LayerId::new(Order::Background, Id::unique("timeline drawing"));
        let on = Painter::new(ctx.clone(), layer, painter.clip_rect());
        d.scene.paint(&on, tiles, None);
        let list = ctx.graphics_mut(|g| std::mem::take(g.entry(layer)));
        let shapes = list.all_entries().cloned().collect();
        let font = ctx.fonts(|f| f.font_image_resolution());
        let mut parts = ctx.tessellate(shapes, d.frame.scale);
        let to = -d.frame.area.min.to_vec2();
        for part in &mut parts {
            part.clip_rect = part.clip_rect.translate(to);
            if let egui::epaint::Primitive::Mesh(mesh) = &mut part.primitive {
                mesh.translate(to);
            }
        }
        let mut renderer = render.renderer.write();
        let held = (renderer.texture(&TextureId::default()))
            .and_then(|t| t.texture.as_ref())
            .map(|t| [t.width() as usize, t.height() as usize]);
        if held != Some(font) {
            return false;
        }
        let device = &render.device;
        if self.picture.as_ref().is_none_or(|p| p.size != size) {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("timeline drawing"),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: render.target_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let nearest = wgpu::FilterMode::Nearest;
            let id = match self.picture.take() {
                Some(old) => {
                    renderer.update_egui_texture_from_wgpu_texture(device, &view, nearest, old.id);
                    old.id
                }
                None => renderer.register_native_texture(device, &view, nearest),
            };
            self.picture = Some(Picture { view, size, id });
        }
        let Some(picture) = &self.picture else {
            return false;
        };
        let screen = ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: d.frame.scale,
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        let more = renderer.update_buffers(device, &render.queue, &mut encoder, &parts, &screen);
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("timeline drawing"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &picture.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        renderer.render(&mut pass.forget_lifetime(), &parts, &screen);
        let drawn = more.into_iter().chain([encoder.finish()]);
        render.queue.submit(drawn);
        true
    }
}
