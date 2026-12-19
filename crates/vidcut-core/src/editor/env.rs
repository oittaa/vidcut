use std::path::{Path, PathBuf};

use vidcut_base::error::{Error, Result};
use vidcut_project::model::{ImageSequence, Media, MediaInfo, PowerGrades, PowerGradesDelta};

use super::*;

pub(super) struct HeldPowerGrades<'a> {
    env: &'a dyn Env,
    pub now: PowerGrades,
    _lock: Option<std::fs::File>,
}

impl<'a> HeldPowerGrades<'a> {
    pub(crate) fn take(env: &'a dyn Env) -> Result<Self> {
        let lock = env.lock_powergrades()?;
        Ok(Self {
            env,
            now: env.load_powergrades()?,
            _lock: lock,
        })
    }

    pub(crate) fn save(mut self, deltas: &[(PowerGradesDelta, bool)]) -> Result<()> {
        for (delta, forward) in deltas {
            delta.apply(&mut self.now, *forward);
        }
        self.env.save_powergrades(&self.now)
    }

    pub(crate) fn into_pending(mut self, delta: PowerGradesDelta) -> PgPending {
        PgPending {
            lock: self._lock.take(),
            now: self.now,
            delta,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProbedMedia {
    pub path: PathBuf,
    pub size: u64,
    pub mtime_ns: i64,
    pub info: MediaInfo,
    pub sequence: Option<ImageSequence>,
    pub fingerprint: Option<String>,
    pub subtitles: Option<vidcut_project::model::SubtitleFile>,
    pub font: Option<vidcut_project::model::FontFile>,
    pub tags: vidcut_project::model::MediaTags,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeneratedProxy {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub made_with: Option<String>,
    pub copies: Option<vidcut_project::export::Copied>,
}

pub trait Env {
    fn proxy_present(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn load_powergrades(&self) -> Result<PowerGrades> {
        Err(Error::usage("PowerGrades are kept by the vidcut program"))
    }

    fn save_powergrades(&self, pg: &PowerGrades) -> Result<()> {
        let _ = pg;
        Err(Error::usage("PowerGrades are kept by the vidcut program"))
    }

    fn lock_powergrades(&self) -> Result<Option<std::fs::File>> {
        Err(Error::usage("PowerGrades are kept by the vidcut program"))
    }

    fn generate_proxy(
        &self,
        media: &Media,
        longest: u32,
        codec: Option<&str>,
        dir: &Path,
        dry_run: bool,
    ) -> Result<GeneratedProxy>;

    fn remove_proxy_file(&self, path: &Path) -> Result<()> {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Error::media(format!("{}: {e}", path.display()))),
        }
    }
}
