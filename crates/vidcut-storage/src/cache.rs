use std::path::Path;
use std::time::SystemTime;

use vidcut_project::fingerprint::Origin;

use crate::disk_cache::{self, Kind};

pub use crate::disk_cache::{
    Disk, KEEP_FREE_PERCENT, Limit, Policy, REBUILD_EVERY, Usage, rebuild, set_policy, start, usage,
};

pub fn disk_free(path: &Path) -> Option<u64> {
    Disk::of(path).map(|d| d.free)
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
