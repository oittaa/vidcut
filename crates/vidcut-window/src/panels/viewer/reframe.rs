use crate::bridge::Model;
use eframe::egui::{self, CursorIcon, Pos2, Rect, Stroke, Vec2, vec2};
use vidcut_commands::{ClipRef, JobKind, OneOrMany, PictureCommand, PictureReframe, Request};
use vidcut_project::model::SheetId;
use vidcut_project::model::{ClipId, FindModel, Project, Subject};
use vidcut_project::motion::Reframed;
use vidcut_project::speech::{ReframeBox, ReframeMode};
use vidcut_project::time::TimeSpec;

use crate::controls::dialog;
use crate::controls::number::Number;
use crate::controls::section::{label, switched_group};
use crate::controls::theme;
use crate::panels::viewer::placing::{Overlay, overlay_button};
use vidcut_project::lookup;

pub(super) const NAME: &str = "Smart Reframe";
const SUBJECTS: [(Option<Subject>, &str); 5] = [
    (None, "Auto"),
    (Some(Subject::Person), "Person"),
    (Some(Subject::Face), "Face"),
    (Some(Subject::Vehicle), "Vehicle"),
    (Some(Subject::Text), "Text"),
];
const AREA: ReframeBox = ReframeBox {
    center: [0.5, 0.5],
    size: [0.3, 0.75],
};
const LEAST: f64 = 0.02;
const GRAB: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Hold {
    Move,
    Corner(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Held {
    hold: Hold,
    from: [f64; 2],
    start: ReframeBox,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Reframing {
    mode: ReframeMode,
    subject: Option<Subject>,
    smooth: f64,
    point: bool,
    area: ReframeBox,
    held: Option<Held>,
}

impl Default for Reframing {
    fn default() -> Self {
        Self {
            mode: ReframeMode::Auto,
            subject: None,
            smooth: Reframed::USUAL_SMOOTH,
            point: false,
            area: AREA,
            held: None,
        }
    }
}

impl Reframing {
    fn request(&self, clips: &[ClipId], at: i64) -> Request {
        let pointed = self.pointed(clips.len());
        let clips = OneOrMany::Many(clips.iter().copied().map(ClipRef::Id).collect());
        let mut params = PictureReframe::new(clips);
        params.mode = self.mode;
        if pointed {
            params.reference = Some(self.area);
            params.at = Some(TimeSpec::Frames(at));
        } else {
            params.subject = self.subject;
        }
        if self.smooth != Reframed::USUAL_SMOOTH {
            params.smooth = Some(self.smooth);
        }
        Request::Picture(PictureCommand::PictureReframe(params))
    }

    fn pointed(&self, clips: usize) -> bool {
        self.point && clips == 1
    }
}

fn takes(p: &Project, sheet_id: &SheetId, id: ClipId) -> bool {
    lookup::picture::reframable(p, sheet_id, id).is_ok()
}

fn corners(b: &ReframeBox) -> [[f64; 2]; 4] {
    let [x0, y0] = [0, 1].map(|i| b.center[i] - b.size[i] / 2.0);
    let [x1, y1] = [0, 1].map(|i| b.center[i] + b.size[i] / 2.0);
    [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

fn moved(h: &Held, now: [f64; 2]) -> ReframeBox {
    let b = h.start;
    match h.hold {
        Hold::Move => ReframeBox {
            center: [0, 1].map(|i| {
                let half = b.size[i] / 2.0;
                (b.center[i] + now[i] - h.from[i]).clamp(half, 1.0 - half)
            }),
            size: b.size,
        },
        Hold::Corner(_) => ReframeBox {
            center: b.center,
            size: [0, 1].map(|i| {
                let room = b.center[i].min(1.0 - b.center[i]);
                (2.0 * (now[i] - b.center[i]).abs())
                    .min(2.0 * room)
                    .max(LEAST)
            }),
        },
    }
}

fn rows(ui: &mut egui::Ui, r: &mut Reframing, clips: usize) -> bool {
    let one = clips == 1;
    label(ui, "Object of Interest", r.pointed(clips));
    let aim = ui
        .horizontal(|ui| {
            ui.add_enabled_ui(one, |ui| {
                dialog::switch(ui, |ui| {
                    for (on, text) in [(false, "Auto"), (true, "Reference Point")] {
                        let lit = on == r.pointed(clips);
                        if ui.add(egui::Button::selectable(lit, text)).clicked() {
                            r.point = on;
                        }
                    }
                });
            });
            let target = egui::Button::new(egui_phosphor::regular::TARGET);
            ui.add_enabled(r.pointed(clips), target)
                .on_hover_text("Smart Reframe Viewer Mode")
                .clicked()
        })
        .inner;
    ui.end_row();
    label(ui, "Mode", r.mode != ReframeMode::Auto);
    dialog::switch(ui, |ui| {
        for m in ReframeMode::ALL {
            if ui
                .add(egui::Button::selectable(m == r.mode, m.label()))
                .clicked()
            {
                r.mode = m;
            }
        }
    });
    ui.end_row();
    if !r.pointed(clips) {
        label(ui, "Subject", r.subject.is_some());
        let shown = SUBJECTS.iter().find(|(s, _)| *s == r.subject);
        egui::ComboBox::from_id_salt("reframe-subject")
            .selected_text(shown.map_or("", |(_, l)| *l))
            .show_ui(ui, |ui| {
                for (s, l) in SUBJECTS {
                    ui.selectable_value(&mut r.subject, s, l);
                }
            });
        ui.end_row();
    }
    label(ui, "Smooth", r.smooth != Reframed::USUAL_SMOOTH);
    ui.add(
        Number::new(&mut r.smooth)
            .range(Reframed::SMOOTH.0..=Reframed::SMOOTH.1)
            .speed(0.01)
            .fixed_decimals(2)
            .suffix(" s"),
    );
    ui.end_row();
    aim
}

pub(crate) struct ReframeOut {
    pub(crate) show_tool: bool,
    pub(crate) ask: Option<(Request, Model)>,
}

impl crate::panels::viewer::ViewerUi {
    pub(crate) fn reframe_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        ids: &[ClipId],
        jobs: &[crate::bridge::JobInfo],
        at: i64,
    ) -> ReframeOut {
        let mut out = ReframeOut {
            show_tool: false,
            ask: None,
        };
        let clips: Vec<ClipId> = ids
            .iter()
            .copied()
            .filter(|&id| takes(p, sheet_id, id))
            .collect();
        if clips.is_empty() {
            return out;
        }
        let running = jobs
            .iter()
            .any(|j| j.unfinished() && j.kind == JobKind::Reframe);
        let mut r = self.reframing;
        let (mut go, mut aim) = (false, false);
        switched_group(
            ui,
            NAME,
            None,
            |_| (),
            |ui| {
                aim = rows(ui, &mut r, clips.len());
                label(ui, "", false);
                go = ui
                    .add_enabled(!running, egui::Button::new("Reframe"))
                    .clicked();
                ui.end_row();
            },
        );
        self.reframing = r;
        out.show_tool = aim;
        if go {
            let ask = r.request(&clips, at);
            let wanted = match (r.pointed(clips.len()), r.subject) {
                (true, _) => Model::Tracker,
                (false, Some(subject)) => Model::Finder(subject, FindModel::Fast),
                (false, None) => Model::Salience,
            };
            out.ask = Some((ask, wanted));
        }
        out
    }

    pub(crate) fn reframe_tool_button(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        clip: Option<ClipId>,
    ) -> bool {
        let lit = self.reframe_shown();
        let dim = self.picture_grab.hidden() == Some(Overlay::Reframe);
        let found = project.is_some_and(|p| clip.is_some_and(|id| takes(p, sheet_id, id)));
        if overlay_button(ui, NAME, (lit, dim), found).clicked() {
            match lit {
                true => {
                    self.picture_grab.reframe = false;
                    return false;
                }
                false => return true,
            }
        }
        false
    }

    pub(crate) fn show_reframe_tool_overlay(&mut self) {
        self.picture_grab.show(Overlay::Reframe);
    }

    pub(crate) fn reframe_shown(&self) -> bool {
        let g = &self.picture_grab;
        g.reframe && g.tool.is_none() && !g.color
    }

    pub(crate) fn reframe_controls(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: Rect,
    ) -> bool {
        if !self.reframe_shown() {
            self.reframing.held = None;
            return false;
        }
        let sized = picture.width() > 0.0 && picture.height() > 0.0;
        if !sized {
            self.reframing.held = None;
            return true;
        }
        let back = |p: Pos2| {
            [
                f64::from((p.x - picture.min.x) / picture.width()),
                f64::from((p.y - picture.min.y) / picture.height()),
            ]
        };
        let at = |[x, y]: [f64; 2]| {
            picture.min + vec2(x as f32 * picture.width(), y as f32 * picture.height())
        };
        let grip = |b: &ReframeBox, p: Pos2| {
            let all = corners(b);
            match all.iter().position(|c| at(*c).distance(p) <= GRAB * 1.6) {
                Some(k) => Some(Hold::Corner(k)),
                None => {
                    let ([x, y], [x0, y0], [x1, y1]) = (back(p), all[0], all[2]);
                    (x >= x0 && x <= x1 && y >= y0 && y <= y1).then_some(Hold::Move)
                }
            }
        };
        let r = &mut self.reframing;
        let pointer = ui.input(|i| i.pointer.hover_pos());
        if resp.drag_started()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
            && let Some(hold) = grip(&r.area, press)
        {
            r.held = Some(Held {
                hold,
                from: back(press),
                start: r.area,
            });
        }
        if resp.dragged()
            && let (Some(h), Some(p)) = (r.held, pointer)
        {
            r.area = moved(&h, back(p));
        }
        if resp.drag_stopped() {
            r.held = None;
        }
        let hover = pointer
            .filter(|_| resp.hovered())
            .and_then(|p| grip(&r.area, p));
        let cursor = match r.held.map(|h| h.hold).or(hover) {
            Some(Hold::Move) => Some(CursorIcon::Move),
            Some(Hold::Corner(k)) if k % 2 == 0 => Some(CursorIcon::ResizeNwSe),
            Some(Hold::Corner(_)) => Some(CursorIcon::ResizeNeSw),
            None => None,
        };
        if let Some(c) = cursor {
            ui.ctx().set_cursor_icon(c);
        }
        let painter = ui.painter_at(picture);
        let accent = theme::colors().accent;
        let points = corners(&r.area).map(at);
        for i in 0..4 {
            painter.line_segment([points[i], points[(i + 1) % 4]], Stroke::new(1.5, accent));
        }
        for c in points {
            painter.rect_filled(
                Rect::from_center_size(c, Vec2::splat(GRAB * 1.4)),
                1.0,
                accent,
            );
        }
        painter.circle_filled(at(r.area.center), GRAB * 0.5, accent);
        true
    }
}
