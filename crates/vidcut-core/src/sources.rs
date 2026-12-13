use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::analysis::{AudioLevels, Detections, Look, VoiceActivity};
use crate::error::{Error, ErrorCode, Result};
use crate::model::{Media, Subject};

pub trait Sources {
    fn read_file(&self, path: &Path) -> Result<Vec<u8>> {
        std::fs::read(path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Error::not_found(format!("{}: {e}", path.display())),
            _ => Error::usage(format!("{}: {e}", path.display())),
        })
    }

    fn write_file(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error::new(ErrorCode::Export, format!("{}: {e}", parent.display())))?;
        }
        crate::temp::write(path, bytes)
            .map_err(|e| Error::new(ErrorCode::Export, format!("{}: {e}", path.display())))
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn present(&self, m: &Media) -> bool {
        !crate::dirs::from_another_system(&m.path) && m.path.is_file()
    }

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

    fn looks(&self, kind: crate::looks::LookKind) -> crate::looks::Listing {
        let _ = kind;
        crate::looks::Listing::default()
    }

    fn proxy_dir(&self) -> PathBuf;

    fn stills_dir(&self) -> PathBuf {
        self.proxy_dir()
            .with_file_name(crate::preferences::STILLS_FOLDER)
    }

    fn powergrades_dir(&self) -> PathBuf {
        self.proxy_dir().with_file_name("powergrades")
    }

    fn export_still_image(
        &self,
        src_exr: &Path,
        format: crate::model::StillFormat,
        display_lut: Option<&Path>,
        out: &Path,
    ) -> Result<()> {
        let _ = (src_exr, format, display_lut, out);
        Err(Error::usage(
            "exporting still images runs in the vidcut program",
        ))
    }

    fn import_still_image(
        &self,
        src_image: Option<&Path>,
        output_lut: Option<&Path>,
        dest_dir: &Path,
    ) -> Result<String> {
        let _ = (src_image, output_lut, dest_dir);
        Err(Error::usage(
            "importing still images runs in the vidcut program",
        ))
    }
}
