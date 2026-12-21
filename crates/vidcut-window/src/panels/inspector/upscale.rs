use eframe::egui;
use vidcut_project::model::MediaId;
use vidcut_project::model::SheetId;

use crate::bridge;
pub(crate) use crate::controls::upscale::{needed, with_download_request};
use crate::frame::workspace::Workspace;
use vidcut_commands::{MediaCommand, MediaSet, OneOrMany, Request};
use vidcut_project::lookup;

impl Workspace {
    fn models_of_request(&self, sheet_id: &SheetId, request: &Request) -> bridge::Models {
        let Some(p) = self.project_shared() else {
            return Default::default();
        };
        if let Request::Media(MediaCommand::MediaSet(s)) = request {
            let set = lookup::UpscaleSet {
                on: s.upscale,
                sharpness: None,
                upscaler: s.upscaler,
            };
            let media = s.media.to_vec();
            return (Vec::new(), lookup::ai_upscalers(&p, &media, &set));
        }
        bridge::ask()
            .models_after(&p, sheet_id, request)
            .unwrap_or_default()
    }

    pub(crate) fn send_asking_request(&mut self, sheet_id: &SheetId, request: Request) {
        let (retimes, upscalers) = self.models_of_request(sheet_id, &request);
        let needs = needed(&retimes, &upscalers);
        if needs.is_empty() {
            self.send_request(request);
        } else {
            self.inspector.models_asking = Some((Box::new(request), needs));
        }
    }

    pub(crate) fn models_prompt(&mut self, ctx: &egui::Context) {
        let Some((_, needs)) = &self.inspector.models_asking else {
            return;
        };
        match crate::controls::ask::ask_download(ctx, "models-download", needs, "Download") {
            Some(true) => {
                if let Some((mut request, _)) = self.inspector.models_asking.take() {
                    with_download_request(&mut request);
                    self.send_request(*request);
                }
            }
            Some(false) => self.inspector.models_asking = None,
            None => {}
        }
    }

    pub(crate) fn set_upscale_request(
        &mut self,
        sheet_id: &SheetId,
        media: &[MediaId],
        mut set: MediaSet,
    ) {
        set.media = OneOrMany::Many(media.to_vec());
        self.send_asking_request(sheet_id, Request::Media(MediaCommand::MediaSet(set)));
    }
}
