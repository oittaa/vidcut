use std::sync::Arc;

use crate::analysis::{AudioLevels, Detections, Look, VoiceActivity};
use crate::model::{Media, Subject};
use vidcut_base::error::{Error, Result};

pub const STILLS_FOLDER: &str = "stills";

pub trait Sources {
    fn audio_levels(&self, media: &Media, stream: u32) -> Result<Arc<AudioLevels>>;

    fn fine_audio_levels(&self, media: &Media, stream: u32) -> Result<Arc<AudioLevels>> {
        self.audio_levels(media, stream)
    }

    fn smart_switch_envelope(
        &self,
        media: &Media,
        stream: u32,
        better: bool,
    ) -> Result<Arc<crate::analysis::SoundEnvelope>> {
        let _ = better;
        let levels = self.audio_levels(media, stream)?;
        Ok(Arc::new(crate::analysis::SoundEnvelope {
            per_second: levels.per_second,
            start: levels.start,
            rms: levels.peaks.clone(),
        }))
    }

    fn sound_match(
        &self,
        a: &Media,
        b: &Media,
        listen: crate::analysis::Listen,
    ) -> Result<Option<crate::analysis::SoundMatch>>;

    fn voice_activity(
        &self,
        media: &Media,
        stream: u32,
        download: bool,
    ) -> Result<Arc<VoiceActivity>> {
        let _ = (media, stream, download);
        Err(Error::usage("speech is detected by the vidcut program"))
    }

    fn subjects(
        &self,
        media: &Media,
        subject: Subject,
        look: Look,
        download: bool,
    ) -> Result<Arc<Detections>> {
        let _ = (media, subject, look, download);
        Err(Error::usage(
            "the things in a picture are found by the vidcut program",
        ))
    }
}
