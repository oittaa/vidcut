use eframe::egui;
use vidcut_project::model::MediaId;
use vidcut_project::model::SheetId;

use crate::bridge;
pub(crate) use crate::controls::upscale::{needed, with_download_request};
use vidcut_commands::{MediaCommand, MediaSet, OneOrMany, Request};
use vidcut_project::lookup;

fn models_of_request(
    project: Option<&vidcut_project::Project>,
    sheet_id: &SheetId,
    request: &Request,
) -> bridge::Models {
    let Some(p) = project else {
        return Default::default();
    };
    if let Request::Media(MediaCommand::MediaSet(s)) = request {
        let set = lookup::UpscaleSet {
            on: s.upscale,
            sharpness: None,
            upscaler: s.upscaler,
        };
        let media = s.media.to_vec();
        return (Vec::new(), lookup::ai_upscalers(p, &media, &set));
    }
    bridge::ask()
        .models_after(p, sheet_id, request)
        .unwrap_or_default()
}

impl crate::panels::inspector::Inspector {
    pub(crate) fn send_asking_request(
        &mut self,
        project: Option<&vidcut_project::Project>,
        sheet_id: &SheetId,
        request: Request,
    ) -> Option<Request> {
        let (retimes, upscalers) = models_of_request(project, sheet_id, &request);
        let needs = needed(&retimes, &upscalers);
        if needs.is_empty() {
            return Some(request);
        }
        self.models_asking = Some((Box::new(request), needs));
        None
    }

    pub(crate) fn models_prompt(&mut self, ctx: &egui::Context) -> Option<Request> {
        let (_, needs) = self.models_asking.as_ref()?;
        match crate::controls::ask::ask_download(ctx, "models-download", needs, "Download") {
            Some(true) => {
                let (mut request, _) = self.models_asking.take()?;
                with_download_request(&mut request);
                Some(*request)
            }
            Some(false) => {
                self.models_asking = None;
                None
            }
            None => None,
        }
    }

    pub(crate) fn set_upscale_request(
        &mut self,
        project: Option<&vidcut_project::Project>,
        sheet_id: &SheetId,
        media: &[MediaId],
        mut set: MediaSet,
    ) -> Option<Request> {
        set.media = OneOrMany::Many(media.to_vec());
        self.send_asking_request(
            project,
            sheet_id,
            Request::Media(MediaCommand::MediaSet(set)),
        )
    }
}
