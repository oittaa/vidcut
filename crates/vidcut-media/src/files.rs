use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use vidcut_project::fingerprint::{Origin, content_origin, hex, media_origin};
use vidcut_project::folder::{Folder, sort_by_name};
use vidcut_project::luts::{Lut, LutList, is_lut};
use vidcut_project::model::{ColorSpace, ImageSequence, Media};

use crate::{Error, Result};

const WHOLE: u64 = 10 * 1024 * 1024;
const PIECE: u64 = 1024 * 1024;
const LOOPS: &str = "the same folder as one above it";

pub struct LutFile {
    pub stamp: String,
    pub bytes: Vec<u8>,
}

pub fn read_lut(path: &Path) -> Result<LutFile> {
    let stamp = lut_stamp(path);
    let bytes =
        std::fs::read(path).map_err(|e| Error::Invalid(format!("{}: {e}", path.display())))?;
    Ok(LutFile { stamp, bytes })
}

pub fn read_font(path: &Path) -> std::result::Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn read_fonts(files: &[vidcut_project::model::ProjectFont], max_bytes: usize) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut total = 0usize;
    for file in files {
        let Ok(bytes) = read_font(&file.path) else {
            continue;
        };
        if total.saturating_add(bytes.len()) > max_bytes {
            continue;
        }
        total += bytes.len();
        out.push(bytes);
    }
    out
}

pub fn stamp(path: &Path) -> Option<(u64, i64)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos().min(i64::MAX as u128) as i64);
    Some((meta.len(), mtime_ns))
}

fn stamp_of(path: &Path) -> Option<(u64, SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

pub fn lut_stamp(path: &Path) -> String {
    let (size, time) = stamp_of(path).unzip();
    format!("{}|{size:?}|{time:?}", path.display())
}

pub fn lut_stamps<'a>(paths: impl IntoIterator<Item = &'a Path>) -> BTreeMap<PathBuf, String> {
    paths
        .into_iter()
        .map(|f| (f.to_path_buf(), lut_stamp(f)))
        .collect()
}

pub fn fingerprint_file(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    let mut hash = Sha256::new();
    if size <= WHOLE {
        let mut buf = Vec::with_capacity(size as usize);
        f.read_to_end(&mut buf)?;
        hash.update(&buf);
    } else {
        let mut buf = vec![0; PIECE as usize];
        for at in [0, size / 2 - PIECE / 2, size - PIECE] {
            f.seek(SeekFrom::Start(at))?;
            f.read_exact(&mut buf)?;
            hash.update(&buf);
        }
    }
    Ok(hex(&hash.finalize()))
}

pub fn fingerprint_pictures(first: &Path, middle: &Path, last: &Path) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    for picture in [first, middle, last] {
        hash.update(fingerprint_file(picture)?.as_bytes());
    }
    Ok(hex(&hash.finalize()))
}

pub fn proxy_origin(media: &Media) -> Origin {
    let content = media.fingerprint.clone().or_else(|| match &media.sequence {
        Some(s) => {
            let file = |k| media.sequence_file(k);
            let last = s.count.saturating_sub(1);
            fingerprint_pictures(&file(0)?, &file(s.count / 2)?, &file(last)?).ok()
        }
        None => fingerprint_file(&media.path).ok(),
    });
    let origin = match content {
        Some(content) => content_origin(&content, media.size, media.mtime_ns),
        None => media_origin(media),
    };
    match media.color_space {
        ColorSpace::Tagged => origin,
        s => Origin {
            name: format!("{}-{}", origin.name, s.key()).into(),
            text: format!("{} {}", origin.text, s.key()).into(),
        },
    }
}

#[cfg(unix)]
type DirId = (u64, u64);

#[cfg(not(unix))]
type DirId = PathBuf;

#[cfg(unix)]
fn dir_id(path: &Path) -> Option<DirId> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn dir_id(path: &Path) -> Option<DirId> {
    vidcut_system::dirs::canonical(path).ok()
}

fn hidden(e: &std::fs::DirEntry) -> bool {
    e.file_name().to_string_lossy().starts_with('.')
}

pub fn read_folder(dir: &Path) -> vidcut_base::error::Result<Folder> {
    let path = vidcut_system::dirs::canonical(dir)
        .map_err(|e| vidcut_base::error::Error::media(format!("{}: {e}", dir.display())))?;
    if !path.is_dir() {
        return Err(vidcut_base::error::Error::usage(format!(
            "{} is not a folder; add files with media.add",
            dir.display()
        )));
    }
    let folder = read_in(path, &mut Vec::new());
    match &folder.error {
        Some(e) => Err(vidcut_base::error::Error::media(format!(
            "{}: {e}",
            dir.display()
        ))),
        None => Ok(folder),
    }
}

fn read_in(path: PathBuf, above: &mut Vec<DirId>) -> Folder {
    let id = dir_id(&path);
    if id.as_ref().is_some_and(|id| above.contains(id)) {
        return Folder {
            path,
            error: Some(LOOPS.into()),
            ..Folder::default()
        };
    }
    let entries = match std::fs::read_dir(&path) {
        Ok(entries) => entries,
        Err(e) => {
            return Folder {
                path,
                error: Some(e.to_string()),
                ..Folder::default()
            };
        }
    };
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    for e in entries.flatten() {
        if hidden(&e) {
            continue;
        }
        let Ok(kind) = e.file_type() else {
            continue;
        };
        if kind.is_dir() {
            dirs.push(e.path());
        } else if e.path().is_file() {
            files.push(e.path());
        }
    }
    sort_by_name(&mut files);
    sort_by_name(&mut dirs);
    let held = id.is_some();
    above.extend(id);
    let folders = dirs.into_iter().map(|d| read_in(d, above)).collect();
    if held {
        above.pop();
    }
    Folder {
        path,
        files,
        folders,
        error: None,
    }
}

pub fn find_sequence(path: &Path) -> vidcut_base::error::Result<ImageSequence> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let names: HashSet<String> = std::fs::read_dir(dir)
        .map_err(|e| vidcut_base::error::Error::media(format!("{}: {e}", dir.display())))?
        .flatten()
        .filter(|e| !hidden(e) && e.path().is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    vidcut_project::sequence::find_among(path, &names)
}

pub fn read_luts(default_folder: &Path, folders: &[PathBuf]) -> LutList {
    let folder = default_folder.to_path_buf();
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for root in std::iter::once(&folder).chain(folders) {
        walk_luts(root, &mut Vec::new(), &mut seen, &mut found);
    }
    found.sort_by(|a: &(String, Lut), b| a.0.cmp(&b.0));
    LutList {
        folder,
        folders: folders.to_vec(),
        luts: found.into_iter().map(|(_, lut)| lut).collect(),
    }
}

fn walk_luts(
    dir: &Path,
    menu: &mut Vec<String>,
    seen: &mut HashSet<PathBuf>,
    found: &mut Vec<(String, Lut)>,
) {
    let Ok(real) = vidcut_system::dirs::canonical(dir) else {
        return;
    };
    if !seen.insert(real) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let file = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            menu.push(file);
            walk_luts(&path, menu, seen, found);
            menu.pop();
        } else if is_lut(&path) && path.is_file() {
            let key = menu
                .iter()
                .map(String::as_str)
                .chain([file.as_str()])
                .collect::<Vec<_>>()
                .join("/");
            let name = path
                .file_stem()
                .map_or(String::new(), |s| s.to_string_lossy().into_owned());
            let menu = menu.clone();
            found.push((key, Lut { name, menu, path }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_files_and_folders_are_left_out() {
        let dir = tempfile::Builder::new()
            .prefix("vidcut-folder-")
            .tempdir()
            .unwrap();
        for name in ["b.mp4", "a.mp4", ".DS_Store", ".cache/x.mp4", "Day 1/c.mp4"] {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
        let folder = read_folder(dir.path()).unwrap();
        let names = |f: &Folder| -> Vec<String> {
            f.files
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(names(&folder), ["a.mp4", "b.mp4"]);
        assert_eq!(folder.folders.len(), 1);
        assert_eq!(folder.folders[0].name(), "Day 1");
        assert_eq!(names(&folder.folders[0]), ["c.mp4"]);
    }

    #[test]
    fn padding_shows_in_the_neighbours() {
        let dir = tempfile::Builder::new()
            .prefix("vidcut-seq-")
            .tempdir()
            .unwrap();
        for n in ["c_099999.exr", "c_100000.exr", "c_100001.exr"] {
            std::fs::write(dir.path().join(n), b"").unwrap();
        }
        let s = find_sequence(&dir.path().join("c_100000.exr")).unwrap();
        assert_eq!(
            (s.pattern.as_str(), s.first, s.count),
            ("c_%06d.exr", 99_999, 3)
        );
    }
}
