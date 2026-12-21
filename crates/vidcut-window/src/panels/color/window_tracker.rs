use eframe::egui::{self, RichText, Ui};
use egui_phosphor::regular as icon;
use vidcut_commands::{
    ClipRef, ColorCommand, ExportCommand, GradeWindowTrackRun, JobId, Request, WindowCommand,
};
use vidcut_project::model::SheetId;
use vidcut_project::model::{Grade, TrackWay, WindowFind};
use vidcut_project::time::TimeSpec;

use super::tracker_graph::{Boxed, COLORS};
use vidcut_project::lookup::grade::GradeOf;
use vidcut_settings::shortcuts::Action;

const FINDS: [&str; 5] = ["Pan", "Tilt", "Zoom", "Rotate", "Perspective 3D"];

pub(crate) struct TrackerPalette {
    pub(crate) finds: [bool; 5],
    pub(crate) frame_mode: bool,
    pub(crate) tall: f32,
    pub(crate) wide: f32,
    pub(crate) boxed: Option<Boxed>,
    pub(crate) from: Option<[f64; 2]>,
}

impl Default for TrackerPalette {
    fn default() -> Self {
        Self {
            finds: [true; 5],
            frame_mode: false,
            tall: 1.0,
            wide: 1.0,
            boxed: None,
            from: None,
        }
    }
}

impl TrackerPalette {
    pub(crate) fn chosen(&self) -> Vec<WindowFind> {
        (WindowFind::ALL.iter().zip(self.finds))
            .filter(|(_, on)| *on)
            .map(|(f, _)| *f)
            .collect()
    }
}

pub(crate) const TRACK_KEYS: [(Action, TrackGo, &str); 5] = [
    (Action::TrackForward, TrackGo::Forward, "Track Forward"),
    (Action::TrackReverse, TrackGo::Reverse, "Track Reverse"),
    (Action::TrackStop, TrackGo::Stop, "Track Stop"),
    (
        Action::TrackOneForward,
        TrackGo::OneForward,
        "One Frame Forward",
    ),
    (
        Action::TrackOneReverse,
        TrackGo::OneReverse,
        "One Frame Reverse",
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackGo {
    Forward,
    Reverse,
    Both,
    OneForward,
    OneReverse,
    Stop,
}

use vidcut_project::lookup::grade_windows::trackable;

pub(crate) struct TrackerBodyOut {
    pub(crate) go: Option<TrackGo>,
    pub(crate) seek: Option<Request>,
}

impl TrackerPalette {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn body(
        &mut self,
        ui: &mut Ui,
        project: Option<&vidcut_project::model::Project>,
        sheet_id: &SheetId,
        grade: &Grade,
        window_index: usize,
        running: bool,
        (of, n, frame): (&GradeOf, u32, i64),
    ) -> TrackerBodyOut {
        if !matches!(of, GradeOf::Clip(..)) {
            ui.label("Clip Grades Only");
            return TrackerBodyOut {
                go: None,
                seek: None,
            };
        }
        let can = !running && self.finds.contains(&true) && trackable(grade, n, window_index);
        let mut go = None;
        ui.horizontal(|ui| {
            for (face, name, act, on) in [
                (
                    icon::CARET_LEFT,
                    "Track One Frame Reverse",
                    TrackGo::OneReverse,
                    can,
                ),
                (
                    icon::CARET_LINE_LEFT,
                    "Track Reverse",
                    TrackGo::Reverse,
                    can,
                ),
                (icon::PAUSE, "Pause", TrackGo::Stop, running),
                (
                    icon::CARET_LINE_RIGHT,
                    "Track Forward",
                    TrackGo::Forward,
                    can,
                ),
                (
                    icon::ARROWS_LEFT_RIGHT,
                    "Track Forward and Back",
                    TrackGo::Both,
                    can,
                ),
                (
                    icon::CARET_RIGHT,
                    "Track One Frame Forward",
                    TrackGo::OneForward,
                    can,
                ),
            ] {
                let b = egui::Button::new(face).frame(false);
                if ui.add_enabled(on, b).on_hover_text(name).clicked() {
                    go = Some(act);
                }
            }
            ui.separator();
            for ((on, name), color) in self.finds.iter_mut().zip(FINDS).zip(COLORS) {
                ui.checkbox(on, RichText::new(name).color(color));
            }
            ui.separator();
            crate::controls::dialog::switch(ui, |ui| {
                for (frame, text) in [(false, "Clip"), (true, "Frame")] {
                    let on = self.frame_mode == frame;
                    if ui.selectable_label(on, text).clicked() {
                        self.frame_mode = frame;
                    }
                }
            });
        });
        let seek = self.graph(ui, project, sheet_id, grade, window_index, (of, n, frame));
        TrackerBodyOut { go, seek }
    }

    pub(crate) fn menu(
        ui: &mut Ui,
        bindings: &vidcut_settings::shortcuts::Bindings,
    ) -> Option<TrackGo> {
        for (action, go, text) in TRACK_KEYS {
            let key = bindings.first(action).unwrap_or_default();
            if ui.add(egui::Button::new(text).shortcut_text(key)).clicked() {
                ui.close();
                return Some(go);
            }
        }
        None
    }

    pub(crate) fn track_go_requests(
        &self,
        go: TrackGo,
        running_jobs: &[JobId],
        clip_span: Option<(i64, i64)>,
        position: i64,
        (of, n, window_index, stored): (&GradeOf, u32, usize, &Grade),
    ) -> Result<Vec<Request>, Option<&'static str>> {
        if go == TrackGo::Stop {
            return Ok(running_jobs
                .iter()
                .map(|&job| Request::Export(ExportCommand::JobsCancel { job }))
                .collect());
        }
        if !running_jobs.is_empty() {
            return Err(None);
        }
        let GradeOf::Clip(id, layer) = of else {
            return Err(None);
        };
        if !trackable(stored, n, window_index) {
            return Err(Some("Turn On a Window of the Current Node First"));
        }
        let finds = self.chosen();
        if finds.is_empty() {
            return Err(Some("Choose What the Track Finds"));
        }
        let Some((start, end)) = clip_span else {
            return Err(None);
        };
        let at = position.clamp(start, end);
        let (way, length, then) = match go {
            TrackGo::Forward => (TrackWay::Forward, None, end),
            TrackGo::Reverse => (TrackWay::Backward, None, start),
            TrackGo::Both => (TrackWay::Both, None, at),
            TrackGo::OneForward => (TrackWay::Forward, Some(1), (at + 1).min(end)),
            TrackGo::OneReverse | TrackGo::Stop => {
                (TrackWay::Backward, Some(1), (at - 1).max(start))
            }
        };
        let mut cmd = GradeWindowTrackRun::new(n, window_index);
        cmd.clip = Some(ClipRef::Id(*id));
        cmd.layer = (*layer > 1).then_some(*layer);
        cmd.at = Some(TimeSpec::Frames(at));
        cmd.way = way;
        cmd.length = length;
        cmd.finds = Some(finds);
        Ok(vec![
            Request::Color(ColorCommand::GradeWindowTrackRun(cmd)),
            Request::Window(WindowCommand::PlayerSeek {
                at: TimeSpec::Frames(then),
                viewer: None,
                fast: false,
            }),
        ])
    }
}
