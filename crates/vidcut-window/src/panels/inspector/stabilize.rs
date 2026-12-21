use eframe::egui::{self, Align, Layout};
use vidcut_commands::{
    ClipRef, JobKind, OneOrMany, PictureChange, PictureCommand, PictureStabilize, Request,
    StabilizationSet,
};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    ClipId, PictureTool, Project, Stabilization, StabilizeMode, Stabilizing,
};

use crate::controls::dialog;
use crate::controls::number::Number;
use crate::frame::workspace::Workspace;
use crate::panels::inspector::{label, switched_group};
use vidcut_project::lookup;

const NAME: &str = "Stabilization";

#[derive(Debug, Clone)]
pub(super) struct Drag {
    clips: Vec<ClipId>,
    key: &'static str,
    value: f64,
}

fn of(p: &Project, sheet_id: &SheetId, id: ClipId) -> Stabilization {
    let c = p.clip(sheet_id, id);
    let picture = c.and_then(|c| c.clip.picture.as_ref());
    picture
        .and_then(|x| x.stabilization.clone())
        .unwrap_or_default()
}

fn takes(p: &Project, sheet_id: &SheetId, id: ClipId) -> bool {
    p.find_clip(sheet_id, id).is_some_and(|(ti, ci)| {
        let c = p.tracks(sheet_id).at(ti).clips.at(ci);
        lookup::picture::steadies(p, sheet_id, ti, &c).is_ok()
    })
}

fn number(
    ui: &mut egui::Ui,
    (name, key, usual): (&str, &'static str, f64),
    (now, (low, high), on): (f64, (f64, f64), bool),
    clips: &[ClipId],
    drag: &mut Option<Drag>,
) -> Option<f64> {
    label(ui, name, now != usual);
    let mut value = match drag {
        Some(d) if d.clips == clips && d.key == key => d.value,
        _ => now,
    };
    let r = ui.add_enabled(
        on,
        Number::new(&mut value)
            .update_while_editing(false)
            .range(low..=high)
            .speed(0.005)
            .fixed_decimals(3),
    );
    if r.changed() {
        *drag = Some(Drag {
            clips: clips.to_vec(),
            key,
            value,
        });
    }
    let mine = drag
        .as_ref()
        .is_some_and(|d| d.clips == clips && d.key == key);
    let mut put = None;
    if mine
        && (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged()))
        && let Some(d) = drag.take()
        && d.value != now
    {
        put = Some(d.value);
    }
    ui.end_row();
    put
}

fn rows(
    ui: &mut egui::Ui,
    v: Stabilizing,
    clips: &[ClipId],
    drag: &mut Option<Drag>,
    put: &mut StabilizationSet,
) {
    label(ui, "Mode", !v.mode.is_usual());
    dialog::switch(ui, |ui| {
        for m in StabilizeMode::ALL {
            let picked = ui.add(egui::Button::selectable(m == v.mode, m.label()));
            if picked.clicked() && m != v.mode {
                put.mode = Some(m);
            }
        }
    });
    ui.end_row();
    let set_lock: fn(&mut StabilizationSet, bool) = |s, v| s.camera_lock = Some(v);
    let set_zoom: fn(&mut StabilizationSet, bool) = |s, v| s.zoom = Some(v);
    for (name, setter, now, usual) in [
        ("Camera Lock", set_lock, v.camera_lock, false),
        ("Zoom", set_zoom, v.zoom, true),
    ] {
        label(ui, name, now != usual);
        let mut on = now;
        if ui.checkbox(&mut on, "").clicked() {
            setter(put, on);
        }
        ui.end_row();
    }
    let free = !v.camera_lock;
    let set_crop: fn(&mut StabilizationSet, f64) = |s, v| s.cropping_ratio = Some(v);
    let set_smooth: fn(&mut StabilizationSet, f64) = |s, v| s.smooth = Some(v);
    let set_strength: fn(&mut StabilizationSet, f64) = |s, v| s.strength = Some(v);
    for (row, setter, now, range) in [
        (
            (
                "Cropping Ratio",
                "cropping_ratio",
                Stabilizing::USUAL_CROPPING_RATIO,
            ),
            set_crop,
            v.cropping_ratio(),
            Stabilizing::CROPPING_RATIO,
        ),
        (
            ("Smooth", "smooth", Stabilizing::USUAL_SMOOTH),
            set_smooth,
            v.smooth(),
            Stabilizing::SMOOTH,
        ),
        (
            ("Strength", "strength", Stabilizing::USUAL_STRENGTH),
            set_strength,
            v.strength(),
            Stabilizing::STRENGTH,
        ),
    ] {
        if let Some(value) = number(ui, row, (now, range, free), clips, drag) {
            setter(put, value);
        }
    }
}

impl Workspace {
    pub(super) fn stabilization_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        ids: &[ClipId],
    ) {
        let clips: Vec<ClipId> = ids
            .iter()
            .copied()
            .filter(|&id| takes(p, sheet_id, id))
            .collect();
        let Some(first) = clips.first().map(|&id| of(p, sheet_id, id)) else {
            return;
        };
        let running =
            (self.snap.jobs.iter()).any(|j| j.unfinished() && j.kind == JobKind::Stabilize);
        let ready = clips.iter().all(|&id| of(p, sheet_id, id).ready());
        let set = clips.iter().any(|&id| !of(p, sheet_id, id).is_usual());
        let drag = &mut self.inspector.steady;
        let mut put = StabilizationSet::default();
        let mut go = false;
        let header = |ui: &mut egui::Ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled(set, egui::Button::new("Reset")).clicked()
            })
            .inner
        };
        let (flipped, cleared) = switched_group(ui, NAME, Some(!first.off), header, |ui| {
            rows(ui, first.values, &clips, drag, &mut put);
            label(ui, "", false);
            let button = egui::Button::new("Stabilize");
            go = ui.add_enabled(!ready && !running, button).clicked();
            ui.end_row();
        });
        if let Some(on) = flipped {
            put.on = Some(on);
        }
        let refs = || OneOrMany::Many(clips.iter().copied().map(ClipRef::Id).collect());
        if put != StabilizationSet::default() {
            self.send_request(Request::Picture(PictureCommand::PictureSet {
                clips: refs(),
                at: None,
                change: Box::new(PictureChange {
                    stabilization: Some(put),
                    ..PictureChange::default()
                }),
            }));
        }
        if cleared {
            self.send_request(Request::Picture(PictureCommand::PictureClear {
                clips: refs(),
                tool: Some(PictureTool::Stabilization),
            }));
        }
        if go {
            for id in clips.iter().filter(|&&id| !of(p, sheet_id, id).ready()) {
                self.send_request(Request::Picture(PictureCommand::PictureStabilize(
                    PictureStabilize::new(ClipRef::Id(*id)),
                )));
            }
        }
    }
}
