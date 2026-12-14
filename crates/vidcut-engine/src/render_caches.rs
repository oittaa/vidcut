use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vidcut_plan::render_cache::{is_cache_file, is_cache_video};
use vidcut_project::preferences::PlaybackFiles;
use vidcut_project::{Error, Result};

fn known_file() -> PathBuf {
    vidcut_project::dirs::state().join("projects.json")
}

fn stored() -> Vec<PathBuf> {
    std::fs::read_to_string(known_file())
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<PathBuf>>(&t).ok())
        .unwrap_or_default()
}

fn known() -> Vec<PathBuf> {
    stored().into_iter().filter(|p| p.is_file()).collect()
}

pub(crate) fn known_projects() -> Vec<PathBuf> {
    known()
}

pub(crate) fn remember(project: &Path) {
    let path = canonical(project);
    if stored().contains(&path) {
        return;
    }
    let file = known_file();
    let written = vidcut_project::temp::lock(&file).and_then(|_held| {
        let mut all = stored();
        if !all.contains(&path) {
            all.push(path);
        }
        vidcut_project::temp::write(&file, json!(all).to_string().as_bytes())
    });
    if let Err(e) = written {
        eprintln!("vidcut: {}: {e}", file.display());
    }
}

struct Folder {
    dir: PathBuf,
    projects: Vec<PathBuf>,
    files: usize,
    bytes: u64,
}

fn folder(files: &PlaybackFiles, project: &Path) -> PathBuf {
    files.render_cache_in(project.parent().unwrap_or(Path::new("")))
}

fn canonical(project: &Path) -> PathBuf {
    vidcut_project::dirs::canonical(project).unwrap_or(project.to_path_buf())
}

pub(crate) fn sharing(projects: &[PathBuf]) -> Result<impl Fn(&Path) -> bool> {
    let files = crate::preferences::load()?.playback_files;
    let wanted: BTreeSet<PathBuf> = projects
        .iter()
        .map(|p| folder(&files, &canonical(p)))
        .collect();
    Ok(move |project: &Path| wanted.contains(&folder(&files, project)))
}

fn folders(projects: &[PathBuf]) -> Result<Vec<Folder>> {
    let files = crate::preferences::load()?.playback_files;
    let mut by_dir: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for p in projects {
        by_dir.entry(folder(&files, p)).or_default().push(p.clone());
    }
    Ok(by_dir
        .into_iter()
        .map(|(dir, projects)| {
            let (files, bytes) = measure(&dir);
            Folder {
                dir,
                projects,
                files,
                bytes,
            }
        })
        .collect())
}

fn measure(dir: &Path) -> (usize, u64) {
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

pub(crate) fn videos(dir: &Path) -> usize {
    measure(dir).0
}

pub(crate) fn empty(dir: &Path) -> usize {
    let mut n = 0;
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_file() && is_cache_file(&path) && std::fs::remove_file(&path).is_ok() {
            n += usize::from(is_cache_video(&path));
        }
    }
    n
}

fn project_json(path: &Path) -> Value {
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    let location = match crate::system::network(path) {
        true => "network",
        false => "local",
    };
    json!({
        "path": path,
        "name": name,
        "library": path.parent(),
        "location": location,
    })
}

pub(crate) fn list() -> Result<Value> {
    let rows: Vec<Value> = folders(&known())?
        .iter()
        .map(|f| {
            json!({
                "folder": f.dir,
                "projects": f.projects.iter().map(|p| project_json(p)).collect::<Vec<_>>(),
                "files": f.files,
                "bytes": f.bytes,
            })
        })
        .collect();
    Ok(json!({ "rows": rows }))
}

pub(crate) fn clear(
    projects: &[PathBuf],
    dry_run: bool,
    mut open: impl FnMut(&Path) -> Option<usize>,
) -> Result<Value> {
    if let Some(p) = projects.iter().find(|p| !p.is_file()) {
        return Err(Error::not_found(format!(
            "{}: no such project file",
            p.display()
        )));
    }
    let projects: Vec<PathBuf> = projects.iter().map(|p| canonical(p)).collect();
    let cleared: Vec<Value> = folders(&projects)?
        .into_iter()
        .map(|f| {
            let files = match dry_run {
                true => f.files,
                false => open(&f.dir).unwrap_or_else(|| empty(&f.dir)),
            };
            json!({
                "folder": f.dir,
                "projects": f.projects,
                "files": files,
                "bytes": f.bytes,
            })
        })
        .collect();
    Ok(json!({ "cleared": cleared }))
}

#[cfg(test)]
mod tests {
    use super::{empty, measure};

    #[test]
    fn empty_leaves_a_project_file_and_a_proxy() {
        let dir = tempfile::tempdir().unwrap();
        let cache = "0123456789abcdef0123456789abcdef";
        let video = dir.path().join(format!("{cache}.mkv"));
        std::fs::write(&video, b"v").unwrap();
        std::fs::write(dir.path().join(format!("{cache}.keys")), b"k").unwrap();
        std::fs::write(dir.path().join(format!("{cache}.made")), b"m").unwrap();
        std::fs::write(dir.path().join("drops.marks"), b"d").unwrap();
        let notes = dir.path().join("notes.txt");
        let proxy = dir.path().join("clip.mkv");
        let part = dir
            .path()
            .join(format!(".{cache}.mkv.0123456789abcdef.part.mkv"));
        std::fs::write(&notes, b"keep").unwrap();
        std::fs::write(&proxy, b"media").unwrap();
        std::fs::write(&part, b"p").unwrap();
        assert_eq!(empty(dir.path()), 1);
        assert_eq!(std::fs::read(&notes).unwrap(), b"keep");
        assert_eq!(std::fs::read(&proxy).unwrap(), b"media");
        assert!(!part.exists());
        assert!(!video.exists());
        assert!(!dir.path().join(format!("{cache}.keys")).exists());
        assert!(!dir.path().join(format!("{cache}.made")).exists());
        assert!(!dir.path().join("drops.marks").exists());
    }

    #[test]
    fn measure_counts_only_cache_files() {
        let dir = tempfile::tempdir().unwrap();
        let cache = "0123456789abcdef0123456789abcdef";
        std::fs::write(dir.path().join(format!("{cache}.mkv")), b"v").unwrap();
        std::fs::write(dir.path().join(format!("{cache}.keys")), b"k").unwrap();
        std::fs::write(dir.path().join("drops.marks"), b"dd").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"keep").unwrap();
        std::fs::write(dir.path().join("clip.mkv"), b"media").unwrap();
        std::fs::write(
            dir.path()
                .join(format!(".{cache}.mkv.0123456789abcdef.part.mkv")),
            b"p",
        )
        .unwrap();
        assert_eq!(measure(dir.path()), (1, 5));
    }
}
