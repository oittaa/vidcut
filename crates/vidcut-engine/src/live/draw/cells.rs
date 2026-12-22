use std::sync::Arc;
use std::time::Instant;
use vidcut_bridge::{CellFrame, CellLook, Counts, Target, Wake};
use vidcut_project::model::SheetId;

use vidcut_plan::render::{Placed, RenderPlan, VideoPiece};
use vidcut_play::player::{Config, ManualOutput, Player};
use vidcut_project::model::{ClipId, Media, Project, TimelineSpace};
use vidcut_render::screen::{Drawn, Screen, Shown};

use super::ViewerHandle;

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
    Node(ClipId, String),
    Frame(i64),
}

struct Kept {
    project: Arc<Project>,
    sheet: SheetId,
    of: Of,
    plan: RenderPlan,
}

enum Draws {
    Picture,
    Placed,
    Graded(Option<(ClipId, u32)>),
}

pub(crate) struct Cells {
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
    pub(crate) fn new(viewer: &ViewerHandle, wake: Wake) -> Self {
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

    fn planned(
        &mut self,
        i: usize,
        (p, sheet_id): (&Arc<Project>, &SheetId),
        of: Of,
        plan: impl FnOnce() -> Option<RenderPlan>,
    ) -> Option<&Kept> {
        if self.kept.len() <= i {
            self.kept.resize_with(i + 1, || None);
        }
        let held = self.kept[i]
            .as_ref()
            .is_some_and(|k| Arc::ptr_eq(&k.project, p) && k.sheet == *sheet_id && k.of == of);
        if !held {
            self.kept[i] = plan().map(|plan| Kept {
                project: p.clone(),
                sheet: *sheet_id,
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
        draws: &Draws,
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
                hardware: self.viewer.gpu_decoding().on,
                gpu_pictures: self.viewer.gpu_pictures(),
                caches: self.viewer.caches(),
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
        draws: &Draws,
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
        canvas
            .screen
            .set_gpu_decoding(self.viewer.gpu_decoding().on);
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

impl vidcut_bridge::Cells for Cells {
    fn counts(&self) -> Counts {
        self.counts
    }

    fn keep(&mut self, n: usize) {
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
        let _ = vidcut_system::threads::closing(
            "vidcut-two-up-close",
            vidcut_system::threads::Work::Interactive,
            move || {
                let started = Instant::now();
                drop(cells);
                vidcut_log::debug!(
                    "the two-up's players ended in {:.0} ms",
                    started.elapsed().as_secs_f64() * 1000.0
                );
            },
        );
    }

    fn media(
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

    fn reference(
        &mut self,
        i: usize,
        p: &Project,
        (m, frame): (&Media, i64),
        look: CellLook,
    ) -> CellFrame {
        let (piece, _) = super::offline_ref_piece(p, m, frame);
        self.piece(i, p, &piece, look)
    }

    fn clip(
        &mut self,
        i: usize,
        p: &Project,
        sheet_id: &SheetId,
        (clip, frame): (ClipId, i64),
        look: CellLook,
    ) -> Option<CellFrame> {
        let piece = vidcut_plan::render::clip_frame(p, sheet_id, clip, frame).ok()?;
        Some(self.piece(i, p, &piece, look))
    }

    fn timeline(
        &mut self,
        i: usize,
        p: &Project,
        sheet_id: &SheetId,
        at: i64,
        look: CellLook,
    ) -> CellFrame {
        match vidcut_plan::render::flatten_video_in_colors(p, sheet_id, at, at + 1, look.colors) {
            Ok(mut plan) => {
                plan.fonts = crate::present_fonts(p);
                self.draw(i, &plan, at, look, &Draws::Placed)
            }
            Err(_) => CellFrame::default(),
        }
    }

    fn node_size(
        &mut self,
        i: usize,
        p: &Arc<Project>,
        sheet_id: &SheetId,
        (clip, node): (ClipId, &str),
    ) -> Option<(u32, u32)> {
        let of = Of::Node(clip, node.to_string());
        let kept = self.planned(i, (p, sheet_id), of, || {
            let mut plan = vidcut_plan::render::node_output(p, sheet_id, clip, node).ok()?;
            plan.fonts = crate::present_fonts(p);
            Some(plan)
        })?;
        Some((kept.plan.width, kept.plan.height))
    }

    fn node(&mut self, i: usize, at: i64, look: CellLook) -> CellFrame {
        let Some(kept) = self.kept.get_mut(i).and_then(Option::take) else {
            return CellFrame::default();
        };
        let plan = &kept.plan;
        let frame = plan.range.0 + at.clamp(0, (plan.frames - 1).max(0));
        let shown = self.draw(i, plan, frame, look, &Draws::Placed);
        self.kept[i] = Some(kept);
        shown
    }

    fn graded(
        &mut self,
        i: usize,
        p: &Arc<Project>,
        sheet_id: &SheetId,
        (at, overlay): (i64, Option<(ClipId, u32)>),
        look: CellLook,
    ) -> CellFrame {
        let planned = self.planned(i, (p, sheet_id), Of::Frame(at), || {
            let mut plan = vidcut_plan::render::flatten_video(p, sheet_id, at, at + 1).ok()?;
            plan.fonts = crate::present_fonts(p);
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
}

impl Drop for Cells {
    fn drop(&mut self) {
        vidcut_bridge::Cells::keep(self, 0);
    }
}

fn overlaid(placed: &[Vec<Placed>], (clip, node): (ClipId, u32)) -> Vec<Vec<Placed>> {
    let marked = |p: &Placed| Placed {
        overlay: (p.clip == Some(clip)).then_some(node),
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
        } => {
            let mut plan = vidcut_plan::render::tape(p, std::slice::from_ref(media.as_ref()?))
                .ok()?
                .0;
            plan.fonts = crate::present_fonts(p);
            (plan, *source_frame)
        }
        _ => (
            RenderPlan {
                output_lut: None,
                timeline_grade: None,
                fields: false,
                fonts: crate::present_fonts(p),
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
