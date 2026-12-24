use std::time::{Duration, Instant};

use eframe::egui;
use vidcut_commands::{
    Answer, Request, Response, SoundAnswer, SoundCommand, TrackRef, ViewerMode, ViewerSet,
    VoiceoverRecord, WindowCommand,
};
use vidcut_project::Project;
use vidcut_project::model::{SheetId, TrackId, TrackKind};
use vidcut_project::playback::SoundDevice;

use crate::bridge::Bridge;
use crate::controls::ask::Ask;
use crate::controls::dialog;

const COUNTDOWNS: [(u64, &str); 3] = [(0, "None"), (3, "3 s"), (5, "5 s")];
const NAME: &str = "Voiceover";

#[derive(Debug, Clone)]
struct Choice {
    name: String,
    device: Option<String>,
    track: Option<TrackId>,
    countdown: u64,
    stereo: bool,
    mute: bool,
}

impl Default for Choice {
    fn default() -> Self {
        Self {
            name: NAME.into(),
            device: None,
            track: None,
            countdown: 3,
            stereo: false,
            mute: false,
        }
    }
}

#[derive(Debug, Default)]
enum Take {
    #[default]
    Ready,
    Counts(Instant),
    Records(Ask),
}

#[derive(Debug, Default)]
pub(super) struct VoiceoverUi {
    open: bool,
    choice: Choice,
    listing: Option<Ask>,
    devices: Option<Result<Vec<SoundDevice>, String>>,
    take: Take,
    error: Option<String>,
}

fn listed(result: vidcut_base::Result<Response>) -> Result<Vec<SoundDevice>, String> {
    match result.map_err(|e| e.message)?.result {
        Answer::Sound(SoundAnswer::VoiceoverDevices(devices)) => Ok(devices),
        _ => Err("unexpected answer for voiceover.devices".into()),
    }
}

fn warning(answer: &Answer) -> Option<String> {
    match answer {
        Answer::Sound(SoundAnswer::VoiceoverRecord(a)) => a.warnings.first().cloned(),
        _ => None,
    }
}

impl Choice {
    fn command(&self) -> Request {
        let name = self.name.trim();
        Request::Sound(SoundCommand::VoiceoverRecord(VoiceoverRecord {
            track: self.track.map(TrackRef::Id),
            device: self.device.clone(),
            stereo: self.stereo,
            mute_timeline: self.mute,
            name: (!name.is_empty()).then(|| name.to_string()),
            ..VoiceoverRecord::default()
        }))
    }

    fn rows(
        &mut self,
        ui: &mut egui::Ui,
        devices: Option<&Result<Vec<SoundDevice>, String>>,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        dialog::row(ui, "File Name", |ui| {
            ui.text_edit_singleline(&mut self.name);
        });
        dialog::row(ui, "Audio Input", |ui| match devices {
            None => {
                ui.spinner();
            }
            Some(Err(e)) => {
                dialog::warn(ui, e.clone());
            }
            Some(Ok(devices)) => {
                let usual = match devices.iter().find(|d| d.default) {
                    Some(d) => format!("System Default ({})", d.name),
                    None => "System Default".to_string(),
                };
                let shown = match &self.device {
                    None => usual.clone(),
                    Some(id) => devices
                        .iter()
                        .find(|d| d.id == *id)
                        .map_or_else(|| "Not Connected".to_string(), |d| d.name.clone()),
                };
                egui::ComboBox::from_id_salt("voiceover-input")
                    .selected_text(shown)
                    .truncate()
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.device, None, usual);
                        for d in devices {
                            ui.selectable_value(&mut self.device, Some(d.id.clone()), &d.name);
                        }
                    });
            }
        });
        dialog::row(ui, "Record Track", |ui| {
            let tracks: Vec<(TrackId, String)> = (p.tracks(sheet_id).iter())
                .filter(|t| t.kind == TrackKind::Audio && !t.locked)
                .map(|t| (t.id, super::vca_assign::track_label(t)))
                .collect();
            if !tracks.iter().any(|(id, _)| Some(*id) == self.track) {
                self.track = None;
            }
            let shown = tracks
                .iter()
                .find(|(id, _)| Some(*id) == self.track)
                .map_or("Auto", |(_, name)| name);
            egui::ComboBox::from_id_salt("voiceover-track")
                .selected_text(shown)
                .truncate()
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.track, None, "Auto");
                    for (id, name) in &tracks {
                        ui.selectable_value(&mut self.track, Some(*id), name);
                    }
                });
        });
        dialog::row(ui, "Countdown", |ui| {
            dialog::switch(ui, |ui| {
                for (secs, label) in COUNTDOWNS {
                    ui.selectable_value(&mut self.countdown, secs, label);
                }
            });
        });
        dialog::row(ui, "Stereo", |ui| ui.checkbox(&mut self.stereo, ""));
        dialog::row(ui, "Mute Timeline", |ui| ui.checkbox(&mut self.mute, ""));
    }
}

impl VoiceoverUi {
    pub(super) fn switch_project(&mut self) {
        self.open = false;
        self.choice.track = None;
        if let Take::Counts(_) = self.take {
            self.take = Take::Ready;
        }
    }

    fn open(&mut self, live: &Bridge, ctx: &egui::Context) {
        self.open = true;
        self.error = None;
        self.listing = Some(Ask::send_request(
            live,
            ctx,
            Request::Sound(SoundCommand::VoiceoverDevices {}),
        ));
    }

    fn count(&self) -> Option<u64> {
        let Take::Counts(end) = self.take else {
            return None;
        };
        let left = end.saturating_duration_since(Instant::now());
        (!left.is_zero()).then(|| left.as_secs_f64().ceil() as u64)
    }

    fn ended(&mut self) -> Option<String> {
        let Take::Records(ask) = &self.take else {
            return None;
        };
        let result = ask.take()?;
        self.take = Take::Ready;
        match result {
            Ok(r) => warning(&r.result),
            Err(e) if e.code == vidcut_base::ErrorCode::Cancelled => None,
            Err(e) if self.open => {
                self.error = Some(e.message);
                None
            }
            Err(e) => Some(e.message),
        }
    }

    fn show(
        &mut self,
        live: &Bridge,
        ctx: &egui::Context,
        p: Option<&Project>,
        sheet_id: &SheetId,
        viewer: ViewerMode,
    ) -> (Option<Request>, Option<String>) {
        if let Some(result) = self.listing.as_ref().and_then(Ask::take) {
            self.listing = None;
            self.devices = Some(listed(result));
        }
        let said = self.ended();
        let Some(p) = p.filter(|_| self.open) else {
            return (None, said);
        };
        let mut open = true;
        let mut close = false;
        let mut request = None;
        dialog::window(ctx, "Record Voiceover", &mut open, |ui| {
            ui.add_enabled_ui(matches!(self.take, Take::Ready), |ui| {
                dialog::form(ui, "voiceover-form", |ui| {
                    self.choice.rows(ui, self.devices.as_ref(), p, sheet_id);
                });
            });
            match &self.take {
                Take::Ready => {}
                Take::Counts(_) => match self.count() {
                    Some(count) => {
                        ui.vertical_centered(|ui| ui.heading(count.to_string()));
                        ctx.request_repaint_after(Duration::from_millis(50));
                    }
                    None => {
                        let ask = Ask::send_request(live, ctx, self.choice.command());
                        self.take = Take::Records(ask);
                    }
                },
                Take::Records(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        dialog::note(ui, "Recording…");
                    });
                }
            }
            if let Some(e) = &self.error {
                dialog::warn(ui, e.clone());
            }
            dialog::footer(ui, |ui| match &self.take {
                Take::Ready => {
                    let ready = matches!(&self.devices, Some(Ok(d)) if !d.is_empty());
                    if dialog::main_button(ui, "Record", ready) {
                        self.error = None;
                        let wait = Duration::from_secs(self.choice.countdown);
                        self.take = Take::Counts(Instant::now() + wait);
                        if viewer != ViewerMode::Timeline {
                            request = Some(Request::Window(WindowCommand::ViewerSet(ViewerSet {
                                mode: Some(ViewerMode::Timeline),
                                ..ViewerSet::default()
                            })));
                        }
                        ctx.request_repaint();
                    }
                    close = ui.button("Close").clicked();
                }
                Take::Counts(_) => {
                    if dialog::main_button(ui, "Stop", true) {
                        self.take = Take::Ready;
                    }
                }
                Take::Records(ask) => {
                    if dialog::main_button(ui, "Stop", true) {
                        request = Some(Request::Sound(SoundCommand::VoiceoverStop {}));
                    }
                    if ui.button("Discard").clicked() {
                        ask.stop();
                    }
                }
            });
        });
        if !open || close {
            self.open = false;
            match self.take {
                Take::Ready => {}
                Take::Counts(_) => self.take = Take::Ready,
                Take::Records(_) => {
                    request = Some(Request::Sound(SoundCommand::VoiceoverStop {}));
                }
            }
        }
        (request, said)
    }
}

impl super::SoundUi {
    pub(crate) fn open_voiceover(&mut self, live: &Bridge, ctx: &egui::Context) {
        self.voiceover.open(live, ctx);
    }

    pub(crate) fn voiceover_window(
        &mut self,
        live: &Bridge,
        ctx: &egui::Context,
        p: Option<&Project>,
        sheet_id: &SheetId,
        viewer: ViewerMode,
    ) -> (Option<Request>, Option<String>) {
        self.voiceover.show(live, ctx, p, sheet_id, viewer)
    }

    pub(crate) fn voiceover_count(&self) -> Option<u64> {
        self.voiceover.count()
    }
}
