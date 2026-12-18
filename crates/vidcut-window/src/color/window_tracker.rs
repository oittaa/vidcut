use eframe::egui::{self, RichText, Ui};
use egui_phosphor::regular as icon;
use vidcut_commands::{
    ClipRef, ColorCommand, ExportCommand, GradeWindowTrackRun, Request, WindowCommand,
};
use vidcut_project::model::SheetId;
use vidcut_project::model::{Grade, TrackWay, WindowFind, WindowShape};
use vidcut_project::time::TimeSpec;

use super::tracker_graph::{Boxed, COLORS};
use crate::workspace::Workspace;
use vidcut_project::lookup::grade::GradeOf;
use vidcut_settings::shortcuts::Action;

const WINDOW_TRACK: &str = "window_track";
const FINDS: [&str; 5] = ["Pan", "Tilt", "Zoom", "Rotate", "Perspective 3D"];

pub(super) struct TrackerPalette {
    pub(super) finds: [bool; 5],
    pub(super) frame_mode: bool,
    pub(super) tall: f32,
    pub(super) wide: f32,
    pub(super) boxed: Option<Boxed>,
    pub(super) from: Option<[f64; 2]>,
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
    pub(super) fn chosen(&self) -> Vec<WindowFind> {
        (WindowFind::ALL.iter().zip(self.finds))
            .filter(|(_, on)| *on)
            .map(|(f, _)| *f)
            .collect()
    }
}

pub(super) const TRACK_KEYS: [(Action, TrackGo, &str); 5] = [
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
pub(super) enum TrackGo {
    Forward,
    Reverse,
    Both,
    OneForward,
    OneReverse,
    Stop,
}

fn trackable(grade: &Grade, n: u32, i: usize) -> bool {
    let d = grade.node(n);
    let w = d.and_then(|d| d.windows.get(i));
    !d.is_some_and(|d| d.locked)
        && w.is_some_and(|w| w.on && !matches!(w.shape, WindowShape::Gradient { .. }))
}

impl Workspace {
    fn window_tracks_running(&self) -> Vec<String> {
        let jobs = self.snap.jobs.iter();
        let tracks = jobs.filter(|j| j.unfinished() && j.kind == WINDOW_TRACK);
        tracks.map(|j| j.id.clone()).collect()
    }

    pub(super) fn tracker_body(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut Ui,
        grade: &Grade,
        (of, n, frame): (&GradeOf, u32, i64),
    ) {
        if !matches!(of, GradeOf::Clip(..)) {
            ui.label("Clip Grades Only");
            return;
        }
        let running = !self.window_tracks_running().is_empty();
        let tracker = &mut self.color.tracker;
        let can =
            !running && tracker.finds.contains(&true) && trackable(grade, n, self.color.window);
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
            for ((on, name), color) in tracker.finds.iter_mut().zip(FINDS).zip(COLORS) {
                ui.checkbox(on, RichText::new(name).color(color));
            }
            ui.separator();
            crate::dialog::switch(ui, |ui| {
                for (frame, text) in [(false, "Clip"), (true, "Frame")] {
                    let on = tracker.frame_mode == frame;
                    if ui.selectable_label(on, text).clicked() {
                        tracker.frame_mode = frame;
                    }
                }
            });
        });
        self.tracker_graph(sheet_id, ui, grade, (of, n, frame));
        if let Some(g) = go {
            self.window_track_go(sheet_id, g);
        }
    }

    pub(super) fn tracker_menu(&mut self, sheet_id: &SheetId, ui: &mut Ui) {
        for (action, go, text) in TRACK_KEYS {
            let key = self.snap.bindings.first(action).unwrap_or_default();
            if ui.add(egui::Button::new(text).shortcut_text(key)).clicked() {
                self.window_track_go(sheet_id, go);
                ui.close();
            }
        }
    }

    pub(super) fn window_track_go(&mut self, sheet_id: &SheetId, go: TrackGo) {
        if go == TrackGo::Stop {
            for id in self.window_tracks_running() {
                self.send_request(Request::Export(ExportCommand::JobsCancel { job: id }));
            }
            return;
        }
        if !self.window_tracks_running().is_empty() {
            return;
        }
        let Some((of, _, stored)) = self.grade_shown(sheet_id) else {
            return;
        };
        let Some(n) = self.color.current_grade_node(&stored) else {
            return;
        };
        let GradeOf::Clip(id, layer) = &of else {
            return;
        };
        let i = self.color.window;
        if !trackable(&stored, n, i) {
            self.say("Turn On a Window of the Current Node First");
            return;
        }
        let finds = self.color.tracker.chosen();
        if finds.is_empty() {
            self.say("Choose What the Track Finds");
            return;
        }
        let Some((start, end)) = self
            .project()
            .and_then(|p| p.clip(sheet_id, *id))
            .map(|c| (c.start, c.end() - 1))
        else {
            return;
        };
        let at = self.snap.timeline.position.clamp(start, end);
        let (way, length, then) = match go {
            TrackGo::Forward => (TrackWay::Forward, None, end),
            TrackGo::Reverse => (TrackWay::Backward, None, start),
            TrackGo::Both => (TrackWay::Both, None, at),
            TrackGo::OneForward => (TrackWay::Forward, Some(1), (at + 1).min(end)),
            TrackGo::OneReverse | TrackGo::Stop => {
                (TrackWay::Backward, Some(1), (at - 1).max(start))
            }
        };
        let mut cmd = GradeWindowTrackRun::new(n, i);
        cmd.clip = Some(ClipRef::Id(*id));
        cmd.layer = (*layer > 1).then_some(*layer);
        cmd.at = Some(TimeSpec::Frames(at));
        cmd.way = way;
        cmd.length = length;
        cmd.finds = Some(finds);
        self.send_request(Request::Color(ColorCommand::GradeWindowTrackRun(cmd)));
        self.send_request(Request::Window(WindowCommand::PlayerSeek {
            at: TimeSpec::Frames(then),
            viewer: None,
            fast: false,
        }));
    }
}
