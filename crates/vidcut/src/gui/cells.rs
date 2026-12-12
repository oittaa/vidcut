use std::sync::{Arc, OnceLock};
use std::time::Instant;

use eframe::egui;
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;
use vidcut_av::player::{Config, ManualOutput, Picture, Player, Shown};
use vidcut_core::model::Project;
use vidcut_core::render::{Placed, RenderPlan, VideoPiece};

use vidcut_av::screen::{Drawn, Gpu, Screen};

#[derive(Debug, Clone, Copy, Default)]
pub struct Counts {
    pub asked: u64,
    pub passed_over: u64,
}

struct Cell {
    player: Player,
    plan: RenderPlan,
    asked: i64,
    shown: bool,
    speed: f64,
}

pub struct Cells {
    ctx: egui::Context,
    gpu_pictures: vidcut_av::hw::GpuPictures,
    cells: Vec<Option<Cell>>,
    part: usize,
    counts: Counts,
}

const LEAST_PART: usize = 4;

impl Cells {
    pub fn new(ctx: egui::Context, gpu_pictures: vidcut_av::hw::GpuPictures) -> Self {
        Self {
            ctx,
            gpu_pictures,
            cells: Vec::new(),
            part: LEAST_PART,
            counts: Counts::default(),
        }
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    pub fn close(&mut self) {
        self.keep(0);
    }

    pub fn keep(&mut self, n: usize) {
        let part = n.max(LEAST_PART);
        let kept = if part == self.part { n } else { 0 };
        self.part = part;
        let cells: Vec<Cell> = self
            .cells
            .iter_mut()
            .skip(kept)
            .filter_map(Option::take)
            .collect();
        if cells.is_empty() {
            return;
        }
        let _ = crate::threads::closing(
            "vidcut-two-up-close",
            crate::threads::Work::Interactive,
            move || {
                let started = Instant::now();
                drop(cells);
                vidcut_av::debug!(
                    "gui",
                    "the two-up's players ended in {:.0} ms",
                    started.elapsed().as_secs_f64() * 1000.0
                );
            },
        );
    }

    pub fn show(
        &mut self,
        i: usize,
        p: &Project,
        colors: vidcut_core::model::TimelineSpace,
        piece: &VideoPiece,
        speed: f64,
    ) -> Option<Shown> {
        let (plan, frame) = plan(p, colors, piece)?;
        self.show_plan(i, plan, frame, speed)
    }

    pub fn show_plan(
        &mut self,
        i: usize,
        plan: RenderPlan,
        frame: i64,
        speed: f64,
    ) -> Option<Shown> {
        let format = |plan: &RenderPlan| (plan.sample_rate, plan.channels);
        if self.cells.len() <= i {
            self.cells.resize_with(i + 1, || None);
        }
        if self.cells[i]
            .as_ref()
            .is_none_or(|c| format(&c.plan) != format(&plan))
        {
            let ctx = self.ctx.clone();
            let config = Config {
                part: self.part,
                audio_scrubbing: false,
                on_picture: Some(Arc::new(move || ctx.request_repaint())),
                hardware: crate::preferences::gpu_decoding().on,
                gpu_pictures: self.gpu_pictures.clone(),
                ..Config::default()
            };
            let player = Player::new(plan.clone(), config, Box::new(ManualOutput::new())).ok()?;
            player.follow(frame, 0.0);
            self.counts.asked += 1;
            self.cells[i] = Some(Cell {
                player,
                plan: plan.clone(),
                asked: frame,
                shown: false,
                speed: 0.0,
            });
        }
        let c = self.cells[i].as_mut()?;
        if c.plan != plan {
            c.player.set_plan_at(plan.clone(), frame).ok()?;
            c.plan = plan;
            c.speed = 0.0;
        }
        let speed = match frame - c.asked {
            _ if speed == 0.0 => 0.0,
            0 => c.speed,
            d => speed.abs() * d.signum() as f64,
        };
        if frame != c.asked {
            self.counts.asked += 1;
            if !c.shown {
                self.counts.passed_over += 1;
            }
            c.shown = false;
        }
        if frame != c.asked || speed != c.speed {
            c.player.follow(frame, speed);
            c.asked = frame;
            c.speed = speed;
        }
        let shown = c.player.present(Instant::now());
        c.shown |= shown.as_ref().is_some_and(|s| s.exact);
        shown
    }
}

impl Drop for Cells {
    fn drop(&mut self) {
        self.close();
    }
}

fn plan(
    p: &Project,
    colors: vidcut_core::model::TimelineSpace,
    piece: &VideoPiece,
) -> Option<(RenderPlan, i64)> {
    let s = &p.settings;
    let (mut plan, frame) = match piece {
        VideoPiece::Source {
            media,
            source_frame,
            ..
        } => (
            vidcut_core::render::tape(p, std::slice::from_ref(media))
                .ok()?
                .0,
            *source_frame,
        ),
        _ => (
            RenderPlan {
                output_lut: None,
                timeline_grade: None,
                fields: false,
                fonts: p.fonts(),
                resize_filter: s.resize_filter,
                fps: s.fps,
                width: s.width,
                height: s.height,
                sample_rate: s.sample_rate,
                channels: s.channels,
                frames: 1,
                video: vec![match piece {
                    VideoPiece::Generated { .. } => piece.part(0, 1),
                    _ => VideoPiece::black(1),
                }],
                audio: Vec::new(),
                ducking: Vec::new(),
                strips: Vec::new(),
                buses: Vec::new(),
                bus: 0,
                range: (0, 1),
                lead: 0,
                name: "still".into(),
                colors,
                output_colors: None,
            },
            0,
        ),
    };
    plan.audio.clear();
    plan.strips.clear();
    Some((plan, frame))
}

pub struct Screens {
    render: RenderState,
    gpu: Arc<OnceLock<Gpu>>,
    screens: Vec<Screen>,
    textures: Vec<Option<egui::TextureId>>,
}

impl Screens {
    pub fn new(render: &RenderState, gpu: Arc<OnceLock<Gpu>>) -> Self {
        Self {
            render: render.clone(),
            gpu,
            screens: Vec::new(),
            textures: Vec::new(),
        }
    }

    pub fn gpu_pictures(&self) -> vidcut_av::hw::GpuPictures {
        vidcut_av::screen::gpu_pictures(&self.render.device)
    }

    pub fn draw(
        &mut self,
        i: usize,
        (picture, placed): (&Arc<Picture>, &[Vec<Placed>]),
        size: [u32; 2],
    ) -> Option<egui::TextureId> {
        let gpu = self.gpu.get()?;
        if self.screens.len() <= i {
            self.screens.resize_with(i + 1, Screen::new);
            self.textures.resize(i + 1, None);
        }
        let drawn = self.screens[i].draw(
            gpu,
            Some(picture),
            &[],
            (placed, &[], vidcut_core::model::TimelineSpace::Sdr),
            size[0],
            size[1],
        );
        self.register(i, drawn)
    }

    pub fn draw_shown(
        &mut self,
        i: usize,
        shown: &Shown,
        overlay: Option<(&str, u32)>,
        size: [u32; 2],
    ) -> Option<egui::TextureId> {
        let gpu = self.gpu.get()?;
        if self.screens.len() <= i {
            self.screens.resize_with(i + 1, Screen::new);
            self.textures.resize(i + 1, None);
        }
        self.screens[i].set_output_lut(shown.output_lut.clone());
        self.screens[i].set_timeline_grade(shown.timeline_grade.as_ref());
        self.screens[i].set_frame_size(Some(shown.size));
        self.screens[i].set_resize_filter(shown.resize_filter);
        self.screens[i].set_fonts(&shown.fonts);
        let overlaid = overlay.map(|(clip, node)| {
            shown
                .placed
                .iter()
                .map(|chain| {
                    chain
                        .iter()
                        .map(|p| Placed {
                            overlay: (p.clip == clip).then_some(node),
                            ..p.clone()
                        })
                        .collect()
                })
                .collect::<Vec<Vec<_>>>()
        });
        let placed = overlaid.as_deref().unwrap_or(&shown.placed);
        let drawn = self.screens[i].draw(
            gpu,
            Some(&shown.picture),
            &shown.titles,
            (placed, &[], shown.colors),
            size[0],
            size[1],
        );
        self.register(i, drawn)
    }

    fn register(&mut self, i: usize, drawn: Drawn) -> Option<egui::TextureId> {
        let view = self.screens[i].view()?;
        let filter = wgpu::FilterMode::Nearest;
        let mut renderer = self.render.renderer.write();
        match self.textures[i] {
            Some(t) if drawn == Drawn::Target => {
                renderer.update_egui_texture_from_wgpu_texture(&self.render.device, view, filter, t)
            }
            Some(_) => {}
            None => {
                self.textures[i] =
                    Some(renderer.register_native_texture(&self.render.device, view, filter))
            }
        }
        self.textures[i]
    }
}
