use crate::bridge;
use crate::bridge::Model;
use eframe::egui;
use vidcut_commands::{
    AnyTrackRef, ClipRef, ClipSet, EditCommand, OneOrMany, Request, TimelineCommand, TrackSet,
};
use vidcut_project::catalog::DPDFNET_ONNX;
use vidcut_project::model::{ClipId, SheetId, TrackId};
use vidcut_project::{Project, catalog};

use crate::controls::number::Number;
use crate::frame::workspace::Workspace;
use vidcut_project::lookup;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Isolate {
    Clips(Vec<ClipId>),
    Track(TrackId),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Change {
    Switch(bool),
    Amount(f64),
}

impl Change {
    fn fields(self) -> (Option<bool>, Option<f64>) {
        match self {
            Self::Switch(on) => (Some(on), None),
            Self::Amount(amount) => (None, Some(amount)),
        }
    }
}

pub(crate) fn heard(p: &Project, sheet_id: &SheetId, clip: ClipId) -> Option<Option<f64>> {
    let (ti, ci) = p.find_clip(sheet_id, clip)?;
    let t = p.tracks(sheet_id).at(ti);
    let audio = t.clips.at(ci).clip.audio.as_ref()?;
    Some(
        audio
            .voice_isolation
            .or(t.voice_isolation)
            .filter(|v| v.on)
            .map(|v| v.amount),
    )
}

#[derive(Default)]
pub(super) struct IsolationUi {
    asking: Option<(Isolate, Change)>,
    dragging: Option<(Isolate, f64)>,
}

impl Workspace {
    pub(crate) fn isolate(&mut self, sheet_id: &SheetId, on: Isolate, change: Change) {
        let on = match on {
            Isolate::Clips(clips) => {
                let heard: Vec<ClipId> = self
                    .project()
                    .map(|p| {
                        clips
                            .into_iter()
                            .filter(|&id| p.clip(sheet_id, id).is_some_and(|c| c.audio.is_some()))
                            .collect()
                    })
                    .unwrap_or_default();
                if heard.is_empty() {
                    return;
                }
                Isolate::Clips(heard)
            }
            track => track,
        };
        let (switch, amount) = change.fields();
        if lookup::isolation_runs(switch, amount)
            && !bridge::ask().missing(Model::Isolation).is_empty()
        {
            self.inspector.isolation.asking = Some((on, change));
            return;
        }
        self.send_isolation(&on, change, false);
    }

    fn send_isolation(&self, on: &Isolate, change: Change, download: bool) {
        let (switch, amount) = change.fields();
        match on {
            Isolate::Clips(clips) => {
                let mut cmd = ClipSet::new(OneOrMany::Many(
                    clips.iter().copied().map(ClipRef::Id).collect(),
                ));
                cmd.voice_isolation_on = switch;
                cmd.voice_isolation = amount;
                cmd.download = download;
                self.send_request(Request::Edit(EditCommand::ClipSet(cmd)));
            }
            Isolate::Track(track) => {
                if !self
                    .project()
                    .is_some_and(|p| p.tracks(&p.open_sheet()).by_id(*track).is_some())
                {
                    return;
                }
                let mut cmd = TrackSet::new(AnyTrackRef::Id((*track).into()));
                cmd.voice_isolation_on = switch;
                cmd.voice_isolation = amount;
                cmd.download = download;
                self.send_request(Request::Timeline(TimelineCommand::TrackSet(cmd)));
            }
        }
    }

    pub(crate) fn isolation_controls(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        on: Isolate,
        amount: Option<f64>,
        label: &str,
    ) -> bool {
        let mut checked = amount.is_some();
        let toggled = ui.checkbox(&mut checked, label).clicked();
        if toggled {
            self.isolate(sheet_id, on.clone(), Change::Switch(checked));
        }
        if let Some(stored) = amount {
            if !bridge::ask().missing(Model::Isolation).is_empty() {
                let size = catalog::size(DPDFNET_ONNX.bytes);
                if ui.button(format!("Download Model ({size})")).clicked() {
                    self.isolate(sheet_id, on, Change::Switch(true));
                }
                return toggled;
            }
            let mut value = match &self.inspector.isolation.dragging {
                Some((o, v)) if *o == on => *v,
                _ => stored,
            };
            let r = ui.add(
                Number::new(&mut value)
                    .update_while_editing(false)
                    .range(lookup::ISOLATION)
                    .speed(0.5)
                    .fixed_decimals(0)
                    .prefix("Amount "),
            );
            if r.changed() {
                self.inspector.isolation.dragging = Some((on.clone(), value));
            }
            if (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged()))
                && let Some((o, v)) = self.inspector.isolation.dragging.take()
                && v != stored
            {
                self.isolate(sheet_id, o, Change::Amount(v));
            }
        }
        toggled
    }

    pub(crate) fn isolation_prompt(&mut self, ctx: &egui::Context) {
        let Some((on, change)) = self.inspector.isolation.asking.clone() else {
            return;
        };
        let needs = bridge::ask().missing(Model::Isolation);
        if needs.is_empty() {
            self.inspector.isolation.asking = None;
            self.send_isolation(&on, change, false);
            return;
        }
        match crate::panels::text::speech::ask_download(
            ctx,
            "voice-isolation-download",
            &needs,
            "Download",
        ) {
            Some(true) => {
                self.inspector.isolation.asking = None;
                self.send_isolation(&on, change, true);
            }
            Some(false) => self.inspector.isolation.asking = None,
            None => {}
        }
    }
}
