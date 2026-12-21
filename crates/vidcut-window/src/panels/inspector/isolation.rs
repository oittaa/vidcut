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

impl crate::panels::inspector::Inspector {
    pub(crate) fn isolate(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        on: Isolate,
        change: Change,
    ) -> Option<Request> {
        let on = match on {
            Isolate::Clips(clips) => {
                let heard: Vec<ClipId> = project
                    .map(|p| {
                        clips
                            .into_iter()
                            .filter(|&id| p.clip(sheet_id, id).is_some_and(|c| c.audio.is_some()))
                            .collect()
                    })
                    .unwrap_or_default();
                if heard.is_empty() {
                    return None;
                }
                Isolate::Clips(heard)
            }
            track => track,
        };
        let (switch, amount) = change.fields();
        if lookup::isolation_runs(switch, amount)
            && !bridge::ask().missing(Model::Isolation).is_empty()
        {
            self.isolation.asking = Some((on, change));
            return None;
        }
        isolation_request(project, &on, change, false)
    }

    pub(crate) fn isolation_controls(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        on: Isolate,
        amount: Option<f64>,
        label: &str,
    ) -> (bool, Vec<Request>) {
        let mut send = Vec::new();
        let mut checked = amount.is_some();
        let toggled = ui.checkbox(&mut checked, label).clicked();
        if toggled {
            send.extend(self.isolate(project, sheet_id, on.clone(), Change::Switch(checked)));
        }
        if let Some(stored) = amount {
            if !bridge::ask().missing(Model::Isolation).is_empty() {
                let size = catalog::size(DPDFNET_ONNX.bytes);
                if ui.button(format!("Download Model ({size})")).clicked() {
                    send.extend(self.isolate(project, sheet_id, on, Change::Switch(true)));
                }
                return (toggled, send);
            }
            let mut value = match &self.isolation.dragging {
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
                self.isolation.dragging = Some((on.clone(), value));
            }
            if (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged()))
                && let Some((o, v)) = self.isolation.dragging.take()
                && v != stored
            {
                send.extend(self.isolate(project, sheet_id, o, Change::Amount(v)));
            }
        }
        (toggled, send)
    }

    pub(crate) fn isolation_prompt(
        &mut self,
        project: Option<&Project>,
        ctx: &egui::Context,
    ) -> Option<Request> {
        let (on, change) = self.isolation.asking.clone()?;
        let needs = bridge::ask().missing(Model::Isolation);
        if needs.is_empty() {
            self.isolation.asking = None;
            return isolation_request(project, &on, change, false);
        }
        match crate::controls::ask::ask_download(
            ctx,
            "voice-isolation-download",
            &needs,
            "Download",
        ) {
            Some(true) => {
                self.isolation.asking = None;
                isolation_request(project, &on, change, true)
            }
            Some(false) => {
                self.isolation.asking = None;
                None
            }
            None => None,
        }
    }
}

fn isolation_request(
    project: Option<&Project>,
    on: &Isolate,
    change: Change,
    download: bool,
) -> Option<Request> {
    let (switch, amount) = change.fields();
    match on {
        Isolate::Clips(clips) => {
            let mut cmd = ClipSet::new(OneOrMany::Many(
                clips.iter().copied().map(ClipRef::Id).collect(),
            ));
            cmd.voice_isolation_on = switch;
            cmd.voice_isolation = amount;
            cmd.download = download;
            Some(Request::Edit(EditCommand::ClipSet(cmd)))
        }
        Isolate::Track(track) => {
            if !project.is_some_and(|p| p.tracks(&p.open_sheet()).by_id(*track).is_some()) {
                return None;
            }
            let mut cmd = TrackSet::new(AnyTrackRef::Id((*track).into()));
            cmd.voice_isolation_on = switch;
            cmd.voice_isolation = amount;
            cmd.download = download;
            Some(Request::Timeline(TimelineCommand::TrackSet(cmd)))
        }
    }
}
