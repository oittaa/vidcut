use std::path::PathBuf;

use super::Answers;
use vidcut_ai::{interpolate, isolate, models, salience, subjects, transcribe, upscale, vittrack};
use vidcut_analysis::mask;
use vidcut_bridge::{AiModels, Model};
use vidcut_project::catalog::{File, Need, WESPEAKER_ONNX};
use vidcut_project::model::{FindModel, Media, Subject, TimelineSpace, Upscaler};

impl AiModels for Answers {
    fn models_dir(&self) -> PathBuf {
        vidcut_storage::models::dir()
    }

    fn missing(&self, model: Model) -> Vec<Need> {
        let dir = vidcut_storage::models::dir();
        match model {
            Model::Finder(subject, model) => subjects::needed(&dir, subject, model),
            Model::Tracker => vittrack::needed(&dir),
            Model::Salience => salience::needed(&dir),
            Model::Mask(size) => mask::needed(&dir, crate::env::mask_size(size)),
            Model::Isolation => isolate::needed(&dir),
            Model::Voices => models::needs(&dir, &WESPEAKER_ONNX),
            Model::Retime(r) => interpolate::needed(&dir, r),
            Model::Upscale(u) => upscale::needed(&dir, u),
        }
    }

    fn missing_for_speech(&self, files: &[&File]) -> Vec<Need> {
        transcribe::needed(&vidcut_storage::models::dir(), files)
    }

    fn has(&self, file: &File) -> bool {
        vidcut_storage::models::has_catalog_file(&vidcut_storage::models::dir(), file)
    }

    fn speech_gpu(&self) -> Option<String> {
        transcribe::gpu_label()
    }

    fn short_of_memory(&self, file: &File) -> Option<String> {
        transcribe::short_of_memory(file)
    }

    fn masks_on_gpu(&self) -> bool {
        mask::gpu_checked(self.prefs.current().gpu.acceleration).is_ok()
    }

    fn find_side(&self, subject: Subject, model: FindModel) -> u32 {
        subjects::side(subject, model)
    }

    fn not_upscaled(
        &self,
        m: &Media,
        upscaler: Upscaler,
        timeline: TimelineSpace,
    ) -> Option<&'static str> {
        vidcut_render::upscale_sizes::unfit(m, upscaler, timeline)
    }
}
