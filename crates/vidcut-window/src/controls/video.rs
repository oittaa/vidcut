use std::sync::Arc;

use eframe::egui::{self, TextureId};
use eframe::egui_wgpu::RenderState;
use eframe::wgpu::FilterMode::{self, Linear, Nearest};
use vidcut_project::scopes::CurveHistogramBins;
use vidcut_settings::preferences::Scope;

use crate::bridge::{self, Card, CellFrame, Shots, Target, Wanted};

pub(crate) fn wake(ctx: &egui::Context) -> bridge::Wake {
    let ctx = ctx.clone();
    Arc::new(move || ctx.request_repaint())
}

pub(crate) fn repaint_in(ctx: &egui::Context, wait: std::time::Duration) {
    ctx.request_repaint_after(wait);
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Picture {
    pub(crate) texture: Option<egui::TextureId>,
    pub(crate) has_frame: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ScopePictures {
    pub(crate) textures: Vec<(vidcut_settings::preferences::Scope, egui::TextureId)>,
    pub(crate) colors: vidcut_project::model::TimelineSpace,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct NodeShots {
    pub(crate) texture: Option<egui::TextureId>,
    pub(crate) cells: Vec<(u32, egui::Rect, egui::Vec2)>,
}

#[derive(Default)]
struct Shown(Option<(u64, TextureId)>);

impl Shown {
    fn show(&mut self, render: &RenderState, target: &Target, filter: FilterMode) -> TextureId {
        let mut renderer = render.renderer.write();
        let (device, view) = (&render.device, &target.view);
        let id = match self.0 {
            Some((generation, id)) => {
                if generation != target.generation {
                    renderer.update_egui_texture_from_wgpu_texture(device, view, filter, id);
                }
                id
            }
            None => renderer.register_native_texture(device, view, filter),
        };
        self.0 = Some((target.generation, id));
        id
    }

    fn free(&mut self, render: &RenderState) {
        if let Some((_, id)) = self.0.take() {
            render.renderer.write().free_texture(&id);
        }
    }
}

pub(crate) fn card(render: &RenderState) -> Card {
    Card {
        device: render.device.clone(),
        queue: render.queue.clone(),
        adapter: render.adapter.get_info(),
    }
}

pub(crate) struct Viewer {
    pub engine: Arc<dyn bridge::Viewer>,
    render: RenderState,
    picture: Shown,
    other: Shown,
    scopes: Vec<(Scope, Shown)>,
    shots: Shown,
}

pub(crate) struct Pictures {
    pub picture: Picture,
    pub other: Option<TextureId>,
    pub scopes: ScopePictures,
    pub shots: NodeShots,
    pub curve_hist: Option<CurveHistogramBins>,
}

impl Viewer {
    pub(crate) fn new(render: &RenderState, engine: Arc<dyn bridge::Viewer>) -> Self {
        Self {
            engine,
            render: render.clone(),
            picture: Shown::default(),
            other: Shown::default(),
            scopes: Vec::new(),
            shots: Shown::default(),
        }
    }

    pub(crate) fn draw(&mut self, wanted: Wanted) -> Pictures {
        let two = wanted.other.is_some();
        let drawn = self.engine.draw(wanted);
        let render = &self.render;
        if let Some(target) = &drawn.picture {
            self.picture.show(render, target, Nearest);
        }
        let other = match drawn.other.filter(|_| two) {
            Some(target) => Some(self.other.show(render, &target, Nearest)),
            None => {
                self.other.free(render);
                None
            }
        };
        for (scope, shown) in &mut self.scopes {
            if !drawn.scopes.iter().any(|(s, _)| s == scope) {
                shown.free(render);
            }
        }
        self.scopes.retain(|(_, shown)| shown.0.is_some());
        let textures = (drawn.scopes.iter())
            .map(|(scope, target)| {
                let at = (self.scopes.iter().position(|(s, _)| s == scope)).unwrap_or_else(|| {
                    self.scopes.push((*scope, Shown::default()));
                    self.scopes.len() - 1
                });
                (*scope, self.scopes[at].1.show(render, target, Nearest))
            })
            .collect();
        let shots = match drawn.shots {
            Some(shots) => node_shots(self.shots.show(render, &shots.target, Linear), shots),
            None => {
                self.shots.free(render);
                NodeShots::default()
            }
        };
        Pictures {
            picture: Picture {
                texture: self.picture.0.map(|(_, id)| id),
                has_frame: drawn.has_frame,
            },
            other,
            scopes: ScopePictures {
                textures,
                colors: drawn.colors,
            },
            shots,
            curve_hist: drawn.curve_hist,
        }
    }
}

fn node_shots(texture: TextureId, shots: Shots) -> NodeShots {
    let (w, h) = (shots.size.0 as f32, shots.size.1 as f32);
    let cells = (shots.cells.into_iter())
        .map(|(node, at)| {
            let [x, y, cw, ch] = at.map(|v| v as f32);
            let uv = egui::Rect::from_min_max(
                egui::pos2(x / w, y / h),
                egui::pos2((x + cw) / w, (y + ch) / h),
            );
            (node, uv, egui::vec2(cw, ch))
        })
        .collect();
    NodeShots {
        texture: Some(texture),
        cells,
    }
}

pub(crate) struct Drawer {
    pub render: RenderState,
    pub viewer: Arc<dyn bridge::Viewer>,
}

pub(crate) struct Cells {
    pub engine: Box<dyn bridge::Cells>,
    render: RenderState,
    shown: Vec<Shown>,
}

impl Drawer {
    pub(crate) fn cells<'a>(
        &self,
        held: &'a mut Option<Cells>,
        ctx: &egui::Context,
    ) -> &'a mut Cells {
        held.get_or_insert_with(|| Cells {
            engine: self.viewer.cells(wake(ctx)),
            render: self.render.clone(),
            shown: Vec::new(),
        })
    }
}

impl Cells {
    pub(crate) fn texture(&mut self, i: usize, frame: &CellFrame) -> Option<TextureId> {
        let target = frame.picture.as_ref()?;
        if self.shown.len() <= i {
            self.shown.resize_with(i + 1, Shown::default);
        }
        Some(self.shown[i].show(&self.render, target, Nearest))
    }
}
