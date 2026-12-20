use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use vidcut_project::catalog::{File as CatalogFile, Runtime, TRANSCRIBE_CPP};

pub fn dir() -> PathBuf {
    vidcut_system::dirs::models()
}

pub fn file_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(name)
}

pub fn has_file(dir: &Path, name: &str, bytes: u64) -> bool {
    std::fs::metadata(file_path(dir, name)).is_ok_and(|m| m.len() == bytes)
}

pub fn has_catalog_file(dir: &Path, f: &CatalogFile) -> bool {
    has_file(dir, f.name, f.bytes)
}

pub fn runtime_home(dir: &Path, version: &str) -> PathBuf {
    dir.join(format!("transcribe-{version}"))
}

pub fn runtime_library(dir: &Path, version: &str, library: &str) -> PathBuf {
    runtime_home(dir, version).join(library)
}

pub fn has_runtime(dir: &Path, version: &str, library: &str) -> bool {
    runtime_library(dir, version, library).is_file()
}

pub fn has_current_runtime(dir: &Path, r: &Runtime) -> bool {
    has_runtime(dir, TRANSCRIBE_CPP, r.library)
}

fn runtime_version(v: &str) -> Option<Vec<u64>> {
    v.split('.').map(|n| n.parse().ok()).collect()
}

fn older_runtimes(dir: &Path, current: &str) -> Vec<PathBuf> {
    let now = runtime_version(current);
    let older = |name: &str| {
        let v = name.strip_prefix("transcribe-").and_then(runtime_version);
        v.is_some_and(|v| now.as_ref().is_some_and(|now| v < *now))
    };
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .filter(|e| e.file_name().to_str().is_some_and(older))
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect()
}

pub struct Download {
    _lock: File,
    target: PathBuf,
    part: PathBuf,
    already_present: bool,
}

impl Download {
    pub fn target(&self) -> &Path {
        &self.target
    }

    pub fn part(&self) -> &Path {
        &self.part
    }

    pub fn already_present(&self) -> bool {
        self.already_present
    }

    pub fn open_writer(&self, append: bool) -> io::Result<File> {
        OpenOptions::new()
            .create(true)
            .append(append)
            .write(true)
            .truncate(!append)
            .open(&self.part)
    }

    pub fn discard_part(&self) {
        let _ = std::fs::remove_file(&self.part);
    }

    pub fn finish(self) -> io::Result<PathBuf> {
        std::fs::rename(&self.part, &self.target)?;
        Ok(self.target)
    }
}

pub fn begin_download(dir: &Path, name: &str) -> io::Result<Download> {
    let target = file_path(dir, name);
    let had = target.is_file();
    let lock = vidcut_system::temp::lock(&target)?;
    let already_present = !had && target.is_file();
    let part = file_path(dir, &format!("{name}.part"));
    Ok(Download {
        _lock: lock,
        target,
        part,
        already_present,
    })
}

pub fn unpack_runtime(dir: &Path, archive: &Path, version: &str, library: &str) -> io::Result<()> {
    let home = runtime_home(dir, version);
    let _held = vidcut_system::temp::lock(&home)?;
    if has_runtime(dir, version, library) {
        return Ok(());
    }
    let part = vidcut_system::temp::dir(&home)?;
    let gz = flate2::read::GzDecoder::new(File::open(archive)?);
    tar::Archive::new(gz).unpack(part.path())?;
    let inner = std::iter::once(part.path().to_path_buf())
        .chain(
            std::fs::read_dir(part.path())?
                .filter_map(|e| e.ok())
                .map(|e| e.path()),
        )
        .find(|d| d.join(library).is_file())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: no {library} in it", archive.display()),
            )
        })?;
    let _ = std::fs::remove_dir_all(&home);
    if inner == part.path() {
        part.keep(&home)?;
    } else {
        std::fs::rename(&inner, &home)?;
    }
    let _ = std::fs::remove_file(archive);
    for old in older_runtimes(dir, version) {
        let _ = std::fs::remove_dir_all(&old);
        let mut lock = old.into_os_string();
        lock.push(".lock");
        let _ = std::fs::remove_file(lock);
    }
    Ok(())
}

pub fn upload_dir() -> io::Result<PathBuf> {
    let dir = vidcut_system::dirs::cache().join("uploads");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub struct UploadFile(PathBuf);

impl UploadFile {
    pub fn new(dir: &Path, name: &str) -> Self {
        Self(dir.join(name))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for UploadFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::{runtime_home, unpack_runtime};

    #[test]
    fn an_existing_library_is_not_unpacked_again() {
        let Some(runtime) = vidcut_project::catalog::RUNTIME else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let home = runtime_home(dir.path(), vidcut_project::catalog::TRANSCRIBE_CPP);
        std::fs::create_dir_all(&home).unwrap();
        let library = home.join(runtime.library);
        std::fs::write(&library, b"kept").unwrap();
        unpack_runtime(
            dir.path(),
            &dir.path().join("missing.tar.gz"),
            vidcut_project::catalog::TRANSCRIBE_CPP,
            runtime.library,
        )
        .unwrap();
        assert_eq!(std::fs::read(&library).unwrap(), b"kept");
    }
}
