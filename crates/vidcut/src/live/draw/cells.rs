use std::sync::Arc;
use std::time::Instant;

use vidcut_av::player::{Config, ManualOutput, Player, Shown};
use vidcut_av::screen::{Drawn, Screen};
use vidcut_plan::render::{Placed, RenderPlan, VideoPiece};
use vidcut_project::model::{Media, Project, TimelineSpace};

use super::{Target, ViewerHandle, Wake};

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

struct Cell {
    player: Player,
    plan: RenderPlan,
    asked: i64,
    shown: bool,
    speed: f64,
}

#[derive(Default)]
struct Canvas {
    screen: Screen,
    generation: u64,
}

#[derive(Clone, PartialEq)]
enum Of {
    Node(String, String),
    Frame(i64),
}

struct Kept {
    project: Arc<Project>,
    of: Of,
    plan: RenderPlan,
}

enum Draws<'a> {
    Picture,
    Placed,
    Graded(Option<(&'a str, u32)>),
}

pub struct Cells {
    viewer: ViewerHandle,
    wake: Wake,
    cells: Vec<Option<Cell>>,
    canvases: Vec<Canvas>,
    kept: Vec<Option<Kept>>,
    part: usize,
    counts: Counts,
}

const LEAST_PART: usize = 4;

impl Cells {
    pub fn new(viewer: &ViewerHandle, wake: Wake) -> Self {
        Self {
            viewer: viewer.clone(),
            wake,
            cells: Vec::new(),
            canvases: Vec::new(),
            kept: Vec::new(),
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
        self.kept.truncate(n);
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

    pub fn media(
        &mut self,
        i: usize,
        p: &Project,
        (m, frame): (&Media, Option<f64>),
        look: CellLook,
    ) -> CellFrame {
        let piece = match frame {
            Some(frame) => vidcut_plan::render::media_frame_at(p, m, frame),
            None => VideoPiece::black(1),
        };
        self.piece(i, p, &piece, look)
    }

    pub fn reference(
        &mut self,
        i: usize,
        p: &Project,
        (m, frame): (&Media, i64),
        look: CellLook,
    ) -> CellFrame {
        let (piece, _) = super::offline_ref_piece(p, m, frame);
        self.piece(i, p, &piece, look)
    }

    pub fn clip(
        &mut self,
        i: usize,
        p: &Project,
        (clip, frame): (&str, i64),
        look: CellLook,
    ) -> Option<CellFrame> {
        let piece = vidcut_plan::render::clip_frame(p, clip, frame).ok()?;
        Some(self.piece(i, p, &piece, look))
    }

    pub fn timeline(&mut self, i: usize, p: &Project, at: i64, look: CellLook) -> CellFrame {
        match vidcut_plan::render::flatten_video_in_colors(p, at, at + 1, look.colors) {
            Ok(plan) => self.draw(i, &plan, at, look, &Draws::Placed),
            Err(_) => CellFrame::default(),
        }
    }

    pub fn node_size(
        &mut self,
        i: usize,
        p: &Arc<Project>,
        (clip, node): (&str, &str),
    ) -> Option<(u32, u32)> {
        let of = Of::Node(clip.to_string(), node.to_string());
        let kept = self.planned(i, p, of, || {
            vidcut_plan::render::node_output(p, clip, node).ok()
        })?;
        Some((kept.plan.width, kept.plan.height))
    }

    pub fn node(&mut self, i: usize, at: i64, look: CellLook) -> CellFrame {
        let Some(kept) = self.kept.get_mut(i).and_then(Option::take) else {
            return CellFrame::default();
        };
        let plan = &kept.plan;
        let frame = plan.range.0 + at.clamp(0, (plan.frames - 1).max(0));
        let shown = self.draw(i, plan, frame, look, &Draws::Placed);
        self.kept[i] = Some(kept);
        shown
    }

    pub fn graded(
        &mut self,
        i: usize,
        p: &Arc<Project>,
        (at, overlay): (i64, Option<(&str, u32)>),
        look: CellLook,
    ) -> CellFrame {
        let planned = self.planned(i, p, Of::Frame(at), || {
            let mut plan = vidcut_plan::render::flatten(p, at, at + 1).ok()?;
            plan.audio.clear();
            plan.strips.clear();
            Some(plan)
        });
        if planned.is_none() {
            return CellFrame::default();
        }
        let Some(kept) = self.kept[i].take() else {
            return CellFrame::default();
        };
        let shown = self.draw(i, &kept.plan, 0, look, &Draws::Graded(overlay));
        self.kept[i] = Some(kept);
        shown
    }

    fn planned(
        &mut self,
        i: usize,
        p: &Arc<Project>,
        of: Of,
        plan: impl FnOnce() -> Option<RenderPlan>,
    ) -> Option<&Kept> {
        if self.kept.len() <= i {
            self.kept.resize_with(i + 1, || None);
        }
        let held = self.kept[i]
            .as_ref()
            .is_some_and(|k| Arc::ptr_eq(&k.project, p) && k.of == of);
        if !held {
            self.kept[i] = plan().map(|plan| Kept {
                project: p.clone(),
                of,
                plan,
            });
        }
        self.kept[i].as_ref()
    }

    fn piece(&mut self, i: usize, p: &Project, piece: &VideoPiece, look: CellLook) -> CellFrame {
        match plan(p, look.colors, piece) {
            Some((plan, frame)) => self.draw(i, &plan, frame, look, &Draws::Picture),
            None => CellFrame::default(),
        }
    }

    fn draw(
        &mut self,
        i: usize,
        plan: &RenderPlan,
        frame: i64,
        look: CellLook,
        draws: &Draws<'_>,
    ) -> CellFrame {
        let Some(shown) = self.present(i, plan, frame, look.speed) else {
            return CellFrame::default();
        };
        CellFrame {
            picture: self.paint(i, &shown, look.pixels, draws),
            exact: shown.exact,
        }
    }

    fn present(&mut self, i: usize, plan: &RenderPlan, frame: i64, speed: f64) -> Option<Shown> {
        let format = |plan: &RenderPlan| (plan.sample_rate, plan.channels);
        if self.cells.len() <= i {
            self.cells.resize_with(i + 1, || None);
        }
        if self.cells[i]
            .as_ref()
            .is_none_or(|c| format(&c.plan) != format(plan))
        {
            let config = Config {
                part: self.part,
                audio_scrubbing: false,
                on_picture: Some(self.wake.clone()),
                hardware: crate::preferences::gpu_decoding().on,
                gpu_pictures: self.viewer.gpu_pictures(),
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
        if c.plan != *plan {
            c.player.set_plan_at(plan.clone(), frame).ok()?;
            c.plan = plan.clone();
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

    fn paint(
        &mut self,
        i: usize,
        shown: &Shown,
        [width, height]: [u32; 2],
        draws: &Draws<'_>,
    ) -> Option<Target> {
        let gpu = self.viewer.gpu.get()?;
        if self.canvases.len() <= i {
            self.canvases.resize_with(i + 1, Canvas::default);
        }
        let canvas = &mut self.canvases[i];
        let marked = match draws {
            Draws::Graded(Some(mark)) => Some(overlaid(&shown.placed, *mark)),
            _ => None,
        };
        let (titles, placed, colors) = match draws {
            Draws::Picture => (&[][..], &[][..], TimelineSpace::Sdr),
            Draws::Placed => (&[][..], &shown.placed[..], TimelineSpace::Sdr),
            Draws::Graded(_) => {
                canvas.screen.set_shown(Some(shown));
                let placed = marked.as_deref().unwrap_or(&shown.placed);
                (&shown.titles[..], placed, shown.colors)
            }
        };
        let picture = Some(&shown.picture);
        let drawn =
            (canvas.screen).draw(gpu, picture, titles, (placed, &[], colors), width, height);
        if drawn == Drawn::Target {
            canvas.generation += 1;
        }
        Some(Target {
            generation: canvas.generation,
            view: canvas.screen.view()?.clone(),
        })
    }
}

impl Drop for Cells {
    fn drop(&mut self) {
        self.close();
    }
}

fn overlaid(placed: &[Vec<Placed>], (clip, node): (&str, u32)) -> Vec<Vec<Placed>> {
    let marked = |p: &Placed| Placed {
        overlay: (p.clip == clip).then_some(node),
        ..p.clone()
    };
    placed
        .iter()
        .map(|chain| chain.iter().map(marked).collect())
        .collect()
}

fn plan(p: &Project, colors: TimelineSpace, piece: &VideoPiece) -> Option<(RenderPlan, i64)> {
    let s = &p.settings;
    let (mut plan, frame) = match piece {
        VideoPiece::Source {
            media,
            source_frame,
            ..
        } => (
            vidcut_plan::render::tape(p, std::slice::from_ref(media))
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
