use std::path::{Path, PathBuf};

use vidcut_base::{Error, Result};
use vidcut_commands::ResetAnswer;

pub(crate) struct Dirs {
    pub config: PathBuf,
    pub cache: PathBuf,
    pub state: PathBuf,
}

impl Dirs {
    fn here() -> Self {
        Self {
            config: vidcut_storage::settings::config_dir(),
            cache: vidcut_system::dirs::cache(),
            state: vidcut_storage::settings::state_dir(),
        }
    }
}

pub(crate) fn run(saved: bool, keep_downloads: bool, dry_run: bool) -> Result<ResetAnswer> {
    let running = crate::ipc::registry::list();
    if let Some(other) = running.iter().find(|i| i.pid != std::process::id()) {
        return Err(Error::conflict(format!(
            "a vidcut GUI is running (pid {}), and it would write its settings back: close it \
             first, or use Reset vidcut… in its Preferences",
            other.pid
        )));
    }
    let dirs = Dirs::here();
    let mut keep: Vec<PathBuf> = Vec::new();
    let mut skip: Vec<PathBuf> = Vec::new();
    let app_db = vidcut_storage::app_db::path_in(&dirs.config);
    if !saved {
        keep.extend(["presets", "themes", "looks", "LUT", "layouts"].map(|d| dirs.config.join(d)));
        keep.push(app_db.clone());
        skip.push(app_db.clone());
    }
    let cache_db = vidcut_storage::cache_db::path_in(&dirs.cache);
    if keep_downloads {
        keep.push(vidcut_system::dirs::models());
    }
    if let Ok(p) = crate::preferences::load() {
        let f = p.playback_files;
        keep.extend(
            [f.folder, f.render_cache]
                .into_iter()
                .filter(|d| d.is_absolute()),
        );
    }
    let (dirs, mut keep) = resolved(dirs, keep);
    let keep_cache_db =
        vidcut_storage::cache_db::CacheDb::has_kept_rows(&dirs.cache, keep_downloads, &keep);
    if keep_cache_db {
        keep.push(cache_db.clone());
        skip.push(cache_db.clone());
    }
    let (_, skip) = resolved(
        Dirs {
            config: dirs.config.clone(),
            cache: dirs.cache.clone(),
            state: dirs.state.clone(),
        },
        skip,
    );
    let (mut removed, kept) = plan_skipping(&dirs, &keep, &skip)?;
    let (app_db_rows, mut app_db_err) = if !saved {
        match vidcut_storage::app_db::AppDb::reset_report(&dirs.config) {
            Ok(rows) => (rows, None),
            Err(e) => (Vec::new(), Some(e)),
        }
    } else {
        (Vec::new(), None)
    };
    let cache_db_rows = if keep_cache_db {
        vidcut_storage::cache_db::CacheDb::reset_report(&dirs.cache, keep_downloads, &keep)?
    } else {
        Vec::new()
    };
    if !dry_run {
        vidcut_log::new_file();
        for path in &removed {
            remove(path)?;
        }
        if keep_cache_db {
            vidcut_storage::cache_db::CacheDb::reset_keep(&dirs.cache, keep_downloads, &keep)?;
        }
        if !saved && app_db_err.is_none() {
            app_db_err = vidcut_storage::app_db::AppDb::reset_keep_user_data(&dirs.config).err();
        }
        vidcut_log::new_file();
    }
    if let Some(e) = app_db_err {
        return Err(e);
    }
    let db_path = vidcut_storage::app_db::path_in(&dirs.config);
    for section in app_db_rows {
        removed.push(PathBuf::from(format!("{}#{section}", db_path.display())));
    }
    let cache_db_path = vidcut_storage::cache_db::path_in(&dirs.cache);
    for section in cache_db_rows {
        removed.push(PathBuf::from(format!(
            "{}#{section}",
            cache_db_path.display()
        )));
    }
    Ok(ResetAnswer { removed, kept })
}

fn resolved(dirs: Dirs, keep: Vec<PathBuf>) -> (Dirs, Vec<PathBuf>) {
    let real = |p: PathBuf| vidcut_system::dirs::canonical(&p).unwrap_or(p);
    let dirs = Dirs {
        config: real(dirs.config),
        cache: real(dirs.cache),
        state: real(dirs.state),
    };
    (dirs, keep.into_iter().map(real).collect())
}

#[cfg(test)]
pub(crate) fn plan(dirs: &Dirs, keep: &[PathBuf]) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    plan_skipping(dirs, keep, &[])
}

fn plan_skipping(
    dirs: &Dirs,
    keep: &[PathBuf],
    skip_sidecars_of: &[PathBuf],
) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let roots = [&dirs.config, &dirs.cache, &dirs.state];
    let mut found = (Vec::new(), Vec::new());
    for root in roots {
        let others: Vec<&Path> = roots
            .iter()
            .filter(|r| **r != root)
            .map(|r| r.as_path())
            .collect();
        sweep(root, keep, skip_sidecars_of, &others, &mut found)?;
    }
    Ok(found)
}

fn sweep(
    dir: &Path,
    keep: &[PathBuf],
    skip_sidecars_of: &[PathBuf],
    others: &[&Path],
    found: &mut (Vec<PathBuf>, Vec<PathBuf>),
) -> Result<()> {
    for e in entries(dir)? {
        if others.iter().any(|o| o.starts_with(&e)) {
            continue;
        }
        let real = vidcut_system::dirs::canonical(&e).ok();
        if skip_sidecars_of.iter().any(|db| {
            vidcut_storage::app_db::is_sidecar_of(&e, db)
                || real
                    .as_ref()
                    .is_some_and(|r| vidcut_storage::app_db::is_sidecar_of(r, db))
        }) {
            continue;
        }
        let same = keep.contains(&e) || real.as_ref().is_some_and(|r| keep.contains(r));
        if same {
            found.1.push(e);
        } else if keep.iter().any(|k| k.starts_with(&e)) {
            sweep(&e, keep, skip_sidecars_of, others, found)?;
        } else {
            found.0.push(e);
        }
    }
    Ok(())
}

fn entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let unreadable =
        |e: std::io::Error| Error::conflict(format!("can't read {}: {e}", dir.display()));
    let listing = match std::fs::read_dir(dir) {
        Ok(listing) => listing,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(e)),
    };
    let mut out = listing
        .map(|e| e.map(|e| e.path()).map_err(unreadable))
        .collect::<Result<Vec<_>>>()?;
    out.sort();
    Ok(out)
}

fn remove(path: &Path) -> Result<()> {
    let removed = match path.is_dir() {
        true => std::fs::remove_dir_all(path),
        false => std::fs::remove_file(path),
    };
    match removed {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Error::conflict(format!(
            "couldn't remove {}: {e}",
            path.display()
        ))),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    use std::os::unix::fs::symlink;

    fn tree(root: &Path, files: &[&str]) {
        for f in files {
            let path = root.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
    }

    fn names(root: &Path, paths: &[PathBuf]) -> Vec<String> {
        paths
            .iter()
            .map(|p| {
                p.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect()
    }

    fn dirs(r: &Path, config: &str, cache: &str, state: &str) -> Dirs {
        Dirs {
            config: r.join(config),
            cache: r.join(cache),
            state: r.join(state),
        }
    }

    #[test]
    fn kept_folders_stay_and_the_rest_goes() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        tree(
            r,
            &[
                "config/preferences.toml",
                "config/presets/mine.toml",
                "cache/models/a.bin",
                "cache/thumbs/a.jpg",
                "state/folders.json",
                "state/recent.json",
            ],
        );
        let keep = [r.join("config/presets"), r.join("cache/models")];
        let (removed, kept) = plan(&dirs(r, "config", "cache", "state"), &keep).unwrap();
        assert_eq!(
            (names(r, &removed), names(r, &kept)),
            (
                vec![
                    "config/preferences.toml".to_string(),
                    "cache/thumbs".into(),
                    "state/folders.json".into(),
                    "state/recent.json".into(),
                ],
                vec!["config/presets".to_string(), "cache/models".into()],
            )
        );
    }

    #[test]
    fn a_kept_path_written_with_dot_dot_still_stays() {
        let root = tempfile::tempdir().unwrap();
        let r = &vidcut_system::dirs::canonical(root.path()).unwrap();
        tree(r, &["cache/thumbs/a.jpg", "cache/shared/a.mkv"]);
        let (d, keep) = resolved(
            dirs(r, "config", "cache", "state"),
            vec![r.join("cache/thumbs/../shared")],
        );
        let (removed, kept) = plan(&d, &keep).unwrap();
        assert_eq!(
            (names(r, &removed), names(r, &kept)),
            (
                vec!["cache/thumbs".to_string()],
                vec!["cache/shared".to_string()]
            )
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_kept_symlink_to_a_folder_stays_and_its_target_stays() {
        let root = tempfile::tempdir().unwrap();
        let r = &vidcut_system::dirs::canonical(root.path()).unwrap();
        let outside = tempfile::tempdir().unwrap();
        let target = &vidcut_system::dirs::canonical(outside.path()).unwrap();
        std::fs::write(target.join("a.txt"), "safe").unwrap();
        tree(r, &["cache/thumbs/a.jpg"]);
        symlink(target, r.join("cache/shared")).unwrap();
        let (d, keep) = resolved(
            dirs(r, "config", "cache", "state"),
            vec![r.join("cache/shared")],
        );
        let (removed, kept) = plan(&d, &keep).unwrap();
        assert_eq!(
            (names(r, &removed), names(r, &kept)),
            (
                vec!["cache/thumbs".to_string()],
                vec!["cache/shared".to_string()],
            )
        );
        for path in &removed {
            remove(path).unwrap();
        }
        assert!(
            r.join("cache/shared")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::read_to_string(target.join("a.txt")).unwrap(),
            "safe"
        );
        assert!(!r.join("cache/thumbs").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_around_a_kept_file_is_not_walked() {
        let root = tempfile::tempdir().unwrap();
        let r = &vidcut_system::dirs::canonical(root.path()).unwrap();
        let outside = tempfile::tempdir().unwrap();
        let target = &vidcut_system::dirs::canonical(outside.path()).unwrap();
        std::fs::create_dir_all(target.join("proxies")).unwrap();
        std::fs::write(target.join("proxies/a.mkv"), "proxy").unwrap();
        std::fs::write(target.join("precious.txt"), "keep-me").unwrap();
        tree(r, &["cache/thumbs/a.jpg"]);
        symlink(target, r.join("cache/link")).unwrap();
        let (d, keep) = resolved(
            dirs(r, "config", "cache", "state"),
            vec![target.join("proxies")],
        );
        let (removed, kept) = plan(&d, &keep).unwrap();
        assert_eq!(
            (names(r, &removed), names(r, &kept)),
            (
                vec!["cache/link".to_string(), "cache/thumbs".into()],
                vec![]
            )
        );
        for path in &removed {
            remove(path).unwrap();
        }
        assert!(std::fs::symlink_metadata(r.join("cache/link")).is_err());
        assert_eq!(
            std::fs::read_to_string(target.join("precious.txt")).unwrap(),
            "keep-me"
        );
        assert_eq!(
            std::fs::read_to_string(target.join("proxies/a.mkv")).unwrap(),
            "proxy"
        );
        assert!(!r.join("cache/thumbs").exists());
    }

    #[test]
    fn a_config_dir_that_cant_be_read_fails_the_reset() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        tree(r, &["config"]);
        assert!(plan(&dirs(r, "config", "cache", "state"), &[]).is_err());
    }

    #[test]
    fn a_proxy_folder_set_inside_the_cache_stays() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        tree(r, &["cache/thumbs/a.jpg", "cache/shared/a.mkv"]);
        let (removed, kept) = plan(
            &dirs(r, "config", "cache", "state"),
            &[r.join("cache/shared")],
        )
        .unwrap();
        assert_eq!(
            (names(r, &removed), names(r, &kept)),
            (
                vec!["cache/thumbs".to_string()],
                vec!["cache/shared".to_string()]
            )
        );
    }

    #[test]
    fn a_state_dir_inside_the_config_dir_goes_by_its_own_files() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        tree(
            r,
            &[
                "vidcut/preferences.toml",
                "vidcut/presets/mine.toml",
                "vidcut/state/recent.json",
            ],
        );
        let keep = [r.join("vidcut/presets")];
        let (removed, kept) = plan(&dirs(r, "vidcut", "cache", "vidcut/state"), &keep).unwrap();
        assert_eq!(
            (names(r, &removed), names(r, &kept)),
            (
                vec![
                    "vidcut/preferences.toml".to_string(),
                    "vidcut/state/recent.json".into(),
                ],
                vec!["vidcut/presets".to_string()],
            )
        );
    }
}
