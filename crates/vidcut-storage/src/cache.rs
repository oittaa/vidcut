use std::path::{Path, PathBuf};
use std::time::SystemTime;

use vidcut_project::fingerprint::Origin;
use vidcut_project::model::Proxy;
use vidcut_settings::preferences::PlaybackFiles;

use crate::disk_cache::{self, Kind};

pub use crate::disk_cache::{
    Disk, KEEP_FREE_PERCENT, Limit, Policy, REBUILD_EVERY, Usage, rebuild, set_policy, start,
    start_background, usage,
};

pub fn disk_free(path: &Path) -> Option<u64> {
    Disk::of(path).map(|d| d.free)
}

pub fn root() -> PathBuf {
    vidcut_system::dirs::cache()
}

pub fn is_in_cache(dir: &Path) -> bool {
    dir.starts_with(vidcut_system::dirs::cache())
}

const PROXIES_FOLDER: &str = "proxies";
const RENDER_CACHE_FOLDER: &str = "render-cache";

pub fn proxies_dir(files: &PlaybackFiles, project_dir: Option<&Path>) -> PathBuf {
    let base = project_dir.map_or_else(vidcut_system::dirs::cache, Path::to_path_buf);
    base.join(&files.folder).join(PROXIES_FOLDER)
}

pub fn stills_dir(files: &PlaybackFiles, project_dir: Option<&Path>) -> PathBuf {
    let base = project_dir.map_or_else(vidcut_system::dirs::cache, Path::to_path_buf);
    base.join(&files.folder).join("stills")
}

pub fn copy_still(from_dir: &Path, to_dir: &Path, name: &str) -> std::io::Result<()> {
    let src = from_dir.join(name);
    let dst = to_dir.join(name);
    if dst.is_file() || !src.is_file() {
        return Ok(());
    }
    std::fs::create_dir_all(to_dir)
        .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", to_dir.display())))?;
    let bytes = std::fs::read(&src)
        .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", src.display())))?;
    vidcut_system::temp::write(&dst, &bytes)
        .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", dst.display())))
}

pub fn render_cache_dir(files: &PlaybackFiles, project_dir: Option<&Path>) -> PathBuf {
    let base = project_dir.map_or_else(vidcut_system::dirs::cache, Path::to_path_buf);
    match files.render_cache.as_os_str().is_empty() {
        true => base.join(&files.folder).join(RENDER_CACHE_FOLDER),
        false => base.join(&files.render_cache),
    }
}

pub fn proxy_path(dir: &Path, file: &str) -> PathBuf {
    dir.join(file)
}

pub fn proxy_file_path(dir: &Path, proxy: &Proxy) -> PathBuf {
    proxy_path(dir, &proxy.file)
}

pub fn use_proxy(dir: &Path, proxy: &Proxy) -> Option<PathBuf> {
    let path = proxy_file_path(dir, proxy);
    if path.is_file() {
        disk_cache::used(&path);
        Some(path)
    } else {
        None
    }
}

pub fn touch_proxy(dir: &Path, proxy: &Proxy) {
    disk_cache::used(&proxy_file_path(dir, proxy));
}

pub fn reuse_proxy(path: &Path) {
    disk_cache::used(path);
}

pub fn remove_proxy(dir: &Path, file: &str) -> std::io::Result<()> {
    let path = proxy_path(dir, file);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(std::io::Error::new(
            e.kind(),
            format!("{}: {e}", path.display()),
        )),
    }
}

pub fn prepare_proxy(dir: &Path, file: &str) -> std::io::Result<Option<PathBuf>> {
    let path = proxy_path(dir, file);
    if disk_cache::room(&path) == Some(0) {
        return Ok(None);
    }
    std::fs::create_dir_all(dir)
        .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", dir.display())))?;
    Ok(Some(path))
}

pub fn finish_proxy(
    dir: &Path,
    planned: &Path,
    actual_file: &str,
) -> std::io::Result<Option<PathBuf>> {
    let mut path = planned.to_path_buf();
    let actual = proxy_path(dir, actual_file);
    if path != actual {
        std::fs::rename(&path, &actual)
            .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", actual.display())))?;
        path = actual;
    }
    if disk_cache::added(&path) {
        Ok(Some(path))
    } else {
        Ok(None)
    }
}

pub fn ensure_decoder_test<E: From<std::io::Error>>(
    file_name: &str,
    make: impl FnOnce(&Path) -> Result<(), E>,
) -> Result<PathBuf, E> {
    let dir = Kind::DecoderTests.dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(file_name);
    if !path.exists() {
        let (tmp, file) = vidcut_system::temp::file(&path)?;
        drop(file);
        make(tmp.path())?;
        match tmp.keep(&path) {
            Ok(()) => {}
            Err(_) if path.exists() => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(path)
}

pub fn decoder_test_added(path: &Path) {
    disk_cache::added(path);
}

pub fn touch_render_video(path: &Path) {
    disk_cache::used(path);
}

pub fn scan_render_videos(dir: &Path, is_video: &dyn Fn(&Path) -> bool) -> Vec<(PathBuf, String)> {
    let mut disk = Vec::new();
    if let Ok(listing) = std::fs::read_dir(dir) {
        for e in listing.flatten() {
            let path = e.path();
            if path.is_file()
                && is_video(&path)
                && let Some(name) = path.file_name().and_then(|s| s.to_str())
            {
                let name = name.to_string();
                disk.push((path, name));
            }
        }
    }
    disk
}

pub fn remove_render_file(path: &Path) {
    let _ = std::fs::remove_file(path);
}

pub fn clear_render_dir_files(dir: &Path, is_video: &dyn Fn(&Path) -> bool) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(listing) = std::fs::read_dir(dir) {
        for e in listing.flatten() {
            let path = e.path();
            if path.is_file()
                && is_video(&path)
                && let Some(name) = path.file_name().and_then(|s| s.to_str())
            {
                let _ = std::fs::remove_file(&path);
                names.push(name.to_string());
            }
        }
    }
    names
}

pub fn file_bytes(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().map(|m| m.len())
}

pub struct PreparedVideo {
    dest: PathBuf,
    file_name: String,
    part: vidcut_system::temp::Temp,
}

impl PreparedVideo {
    pub fn dest(&self) -> &Path {
        &self.dest
    }

    pub fn part(&self) -> &Path {
        self.part.path()
    }

    pub fn commit(
        self,
        keys: &[[u8; 16]],
        made: &vidcut_project::render_cache::MadeRecord,
    ) -> Result<(), String> {
        crate::cache_db::CacheDb::render_cache_put_video(&self.file_name, keys, made)
            .map_err(|e| format!("writing the metadata of {}: {e}", self.dest.display()))?;
        if let Err(e) = self.part.keep(&self.dest) {
            let _ = crate::cache_db::CacheDb::render_cache_remove_video(&self.file_name);
            return Err(format!("replacing {}: {e}", self.dest.display()));
        }
        if !disk_cache::added(&self.dest) {
            let _ = crate::cache_db::CacheDb::render_cache_remove_video(&self.file_name);
            return Err("the disk cache has no room for the render cache".into());
        }
        Ok(())
    }
}

pub fn prepare_render_video(dir: &Path, file_name: &str) -> Result<PreparedVideo, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    let dest = dir.join(file_name);
    let (part, file) = vidcut_system::temp::file(&dest)
        .map_err(|e| format!("creating {}: {e}", dest.display()))?;
    drop(file);
    Ok(PreparedVideo {
        dest,
        file_name: file_name.to_string(),
        part,
    })
}

pub fn measure_render_dir(
    dir: &Path,
    is_cache_file: &dyn Fn(&Path) -> bool,
    is_cache_video: &dyn Fn(&Path) -> bool,
) -> (usize, u64) {
    let (mut files, mut bytes) = (0, 0);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if let Some(m) = e.metadata().ok().filter(|m| m.is_file())
            && is_cache_file(&path)
        {
            files += usize::from(is_cache_video(&path));
            bytes += m.len();
        }
    }
    (files, bytes)
}

pub fn empty_render_dir(
    dir: &Path,
    is_cache_file: &dyn Fn(&Path) -> bool,
    is_cache_video: &dyn Fn(&Path) -> bool,
) -> (usize, Vec<String>) {
    let mut n = 0;
    let mut names = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_file()
            && is_cache_file(&path)
            && std::fs::remove_file(&path).is_ok()
            && is_cache_video(&path)
        {
            n += 1;
            if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                names.push(name.to_string());
            }
        }
    }
    (n, names)
}

pub mod thumbs {
    use super::*;

    pub fn read(origin: &Origin, variant: &str) -> Option<Vec<u8>> {
        disk_cache::read(&Kind::Thumbs.file(&origin.name, variant))
    }

    pub fn write(origin: &Origin, variant: &str, bytes: &[u8]) -> std::io::Result<()> {
        disk_cache::write(&Kind::Thumbs.file(&origin.name, variant), bytes)
    }

    pub fn has(origin: &Origin, variant: &str) -> bool {
        let path = Kind::Thumbs.file(&origin.name, variant);
        let there = path.is_file();
        if there {
            disk_cache::used(&path);
        }
        there
    }

    pub fn clear() -> std::io::Result<()> {
        let dir = Kind::Thumbs.dir();
        match std::fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(std::io::Error::new(
                e.kind(),
                format!("{}: {e}", dir.display()),
            )),
            _ => Ok(()),
        }
    }
}

pub mod waveforms {
    use super::*;

    pub fn read(origin: &Origin, key: &str) -> Option<Vec<u8>> {
        disk_cache::read(&Kind::Waveforms.file(&origin.name, key))
    }

    pub fn write(origin: &Origin, key: &str, bytes: &[u8]) -> std::io::Result<()> {
        disk_cache::write(&Kind::Waveforms.file(&origin.name, key), bytes)
    }
}

pub mod analysis {
    use super::*;

    pub struct Entry {
        pub name: String,
        pub modified: Option<SystemTime>,
    }

    pub fn read(origin: &Origin, ext: &str) -> Option<Vec<u8>> {
        disk_cache::read(&Kind::Analysis.file(&origin.name, ext))
    }

    pub fn write(origin: &Origin, ext: &str, bytes: &[u8]) -> std::io::Result<()> {
        disk_cache::write(&Kind::Analysis.file(&origin.name, ext), bytes)
    }

    pub fn read_named(name: &str) -> Option<Vec<u8>> {
        disk_cache::read(&Kind::Analysis.dir().join(name))
    }

    pub fn write_named(name: &str, bytes: &[u8]) -> std::io::Result<()> {
        disk_cache::write(&Kind::Analysis.dir().join(name), bytes)
    }

    pub fn list_matching(prefix: &str) -> Vec<Entry> {
        let Ok(dir) = std::fs::read_dir(Kind::Analysis.dir()) else {
            return Vec::new();
        };
        dir.flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                if !name.starts_with(prefix) {
                    return None;
                }
                let modified = e.metadata().ok().and_then(|m| m.modified().ok());
                Some(Entry { name, modified })
            })
            .collect()
    }

    pub fn remove(origin: &Origin, ext: &str) -> std::io::Result<()> {
        let path = Kind::Analysis.file(&origin.name, ext);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(std::io::Error::new(
                e.kind(),
                format!("{}: {e}", path.display()),
            )),
        }
    }
}

pub mod masks {
    use super::*;

    pub fn read(name: &str) -> Option<Vec<u8>> {
        disk_cache::read(&Kind::Masks.file(name, "map"))
    }

    pub fn write(name: &str, bytes: &[u8]) -> std::io::Result<()> {
        disk_cache::write(&Kind::Masks.file(name, "map"), bytes)
    }

    pub fn has(name: &str) -> bool {
        Kind::Masks.file(name, "map").is_file()
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use vidcut_settings::preferences::PlaybackFiles;

    use super::proxies_dir;

    #[test]
    fn a_relative_proxy_folder_is_in_the_project_folder() {
        let files = PlaybackFiles::default();
        assert_eq!(
            proxies_dir(&files, Some(Path::new("/films/talk"))),
            PathBuf::from("/films/talk/proxies")
        );
    }

    #[test]
    fn an_absolute_proxy_folder_is_shared() {
        let files = PlaybackFiles {
            folder: PathBuf::from("/local/vidcut"),
            ..PlaybackFiles::default()
        };
        assert_eq!(
            proxies_dir(&files, Some(Path::new("/nas/talk"))),
            PathBuf::from("/local/vidcut/proxies")
        );
    }
}
