use vidcut_av::{interpolate, isolate, mask, salience, subjects, tracking, transcribe, upscale};
use vidcut_project::catalog::{File, Need, WESPEAKER_ONNX, needs};
use vidcut_project::masks;
use vidcut_project::model::{FindModel, Media, Retime, Subject, TimelineSpace, Upscaler};

use crate::paths::models_dir;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Model {
    Finder(Subject, FindModel),
    Tracker,
    Salience,
    Mask(masks::Size),
    Isolation,
    Voices,
    Retime(Retime),
    Upscale(Upscaler),
}

pub fn missing(model: Model) -> Vec<Need> {
    let dir = models_dir();
    match model {
        Model::Finder(subject, model) => subjects::needed(&dir, subject, model),
        Model::Tracker => tracking::needed(&dir),
        Model::Salience => salience::needed(&dir),
        Model::Mask(size) => mask::needed(&dir, crate::env::mask_size(size)),
        Model::Isolation => isolate::needed(&dir),
        Model::Voices => needs(&dir, &WESPEAKER_ONNX),
        Model::Retime(r) => interpolate::needed(&dir, r),
        Model::Upscale(u) => upscale::needed(&dir, u),
    }
}

pub fn missing_for_speech(files: &[&File]) -> Vec<Need> {
    transcribe::needed(&models_dir(), files)
}

pub fn has(file: &File) -> bool {
    file.present(&models_dir())
}

pub fn speech_gpu() -> Option<String> {
    transcribe::gpu_label()
}

pub fn short_of_memory(file: &File) -> Option<String> {
    transcribe::short_of_memory(file)
}

pub fn masks_on_gpu() -> bool {
    mask::gpu_checked(crate::preferences::gpu_acceleration()).is_ok()
}

pub fn find_side(subject: Subject, model: FindModel) -> u32 {
    subjects::side(subject, model)
}

pub fn not_upscaled(
    m: &Media,
    upscaler: Upscaler,
    timeline: TimelineSpace,
) -> Option<&'static str> {
    upscale::unfit(m, upscaler, timeline)
}
