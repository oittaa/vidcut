use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vidcut_base::error::{Error, Result};

const POLL: Duration = Duration::from_millis(15);

#[cfg(windows)]
const ERROR_SHARING_VIOLATION: i32 = 32;

pub(crate) fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_owned();
    os.push(suffix);
    PathBuf::from(os)
}

fn io_err(path: &Path, e: std::io::Error) -> Error {
    Error::internal(format!("{}: {e}", path.display()))
}

struct LockFile {
    file: Option<File>,
    path: PathBuf,
}

impl Drop for LockFile {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            let _ = std::fs::remove_file(&self.path);
            drop(self.file.take());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const DELETE: u32 = 0x0001_0000;
            const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
            drop(self.file.take());
            let _ = OpenOptions::new()
                .access_mode(DELETE)
                .share_mode(0)
                .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
                .open(&self.path);
        }
    }
}

fn open_lock(path: &Path) -> std::io::Result<File> {
    #[cfg(windows)]
    let mut tries = 0u32;
    loop {
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
        {
            Ok(file) => return Ok(file),
            #[cfg(windows)]
            Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) && tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(e) => return Err(e),
        }
    }
}

fn try_lock_raw(lock_path: &Path) -> std::io::Result<Option<File>> {
    let file = open_lock(lock_path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) if e.kind() == ErrorKind::Unsupported => {
            Ok(Some(file))
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

#[cfg(unix)]
fn try_lock_file(lock_path: &Path) -> std::io::Result<Option<LockFile>> {
    use std::os::unix::fs::MetadataExt;
    loop {
        let Some(file) = try_lock_raw(lock_path)? else {
            return Ok(None);
        };
        let fd = file.metadata()?;
        let disk = match std::fs::metadata(lock_path) {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if (fd.dev(), fd.ino()) == (disk.dev(), disk.ino()) {
            return Ok(Some(LockFile {
                file: Some(file),
                path: lock_path.to_path_buf(),
            }));
        }
    }
}

#[cfg(not(unix))]
fn try_lock_file(lock_path: &Path) -> std::io::Result<Option<LockFile>> {
    Ok(try_lock_raw(lock_path)?.map(|file| LockFile {
        file: Some(file),
        path: lock_path.to_path_buf(),
    }))
}

fn probe_locked(open_path: &Path) -> bool {
    if !open_path.exists() {
        return false;
    }
    let file = match OpenOptions::new().read(true).write(true).open(open_path) {
        Ok(f) => f,
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem
            ) =>
        {
            match OpenOptions::new().read(true).open(open_path) {
                Ok(f) => f,
                Err(_) => return false,
            }
        }
        Err(_) => return false,
    };
    matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock))
}

pub(crate) struct ProjectLock {
    _turn: Option<LockFile>,
    _window: Option<LockFile>,
}

impl ProjectLock {
    pub(crate) fn window(path: &Path, timeout: Duration) -> Result<Self> {
        let open_path = sidecar(path, ".open");
        let lock_path = sidecar(path, ".lock");
        let window = match try_lock_file(&open_path) {
            Ok(Some(lock)) => lock,
            Ok(None) => {
                return Err(Error::conflict(format!(
                    "{} is already open in another vidcut window",
                    path.display()
                )));
            }
            Err(e) => return Err(io_err(path, e)),
        };
        let started = Instant::now();
        loop {
            match try_lock_file(&lock_path) {
                Ok(Some(turn)) => {
                    return Ok(Self {
                        _turn: Some(turn),
                        _window: Some(window),
                    });
                }
                Ok(None) => {
                    if started.elapsed() >= timeout {
                        return Err(Error::conflict(format!("{} is busy", path.display())));
                    }
                    std::thread::sleep(POLL);
                }
                Err(e) => return Err(io_err(path, e)),
            }
        }
    }

    pub(crate) fn turn(path: &Path, timeout: Duration, read_only: bool) -> Result<Self> {
        let open_path = sidecar(path, ".open");
        let lock_path = sidecar(path, ".lock");
        let started = Instant::now();
        loop {
            match try_lock_file(&lock_path) {
                Ok(Some(turn)) => {
                    return Ok(Self {
                        _turn: Some(turn),
                        _window: None,
                    });
                }
                Ok(None) => {
                    if probe_locked(&open_path) {
                        return Err(Error::conflict(format!(
                            "{} is open in a vidcut window",
                            path.display()
                        )));
                    }
                    if started.elapsed() >= timeout {
                        return Err(Error::conflict(format!("{} is busy", path.display())));
                    }
                    std::thread::sleep(POLL);
                }
                Err(e)
                    if read_only
                        && matches!(
                            e.kind(),
                            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem
                        )
                        && !open_path.exists() =>
                {
                    return Ok(Self {
                        _turn: None,
                        _window: None,
                    });
                }
                Err(e) => return Err(io_err(path, e)),
            }
        }
    }
}

pub(crate) enum Ownership {
    Owned(Arc<Mutex<Option<ProjectLock>>>),
    Turn { held: Arc<AtomicUsize> },
}

impl Ownership {
    pub(crate) fn owned(lock: ProjectLock) -> Self {
        Self::Owned(Arc::new(Mutex::new(Some(lock))))
    }

    pub(crate) fn turn() -> Self {
        Self::Turn {
            held: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub(crate) fn share(&self) -> Self {
        match self {
            Self::Owned(lock) => Self::Owned(Arc::clone(lock)),
            Self::Turn { held } => Self::Turn {
                held: Arc::clone(held),
            },
        }
    }

    pub(crate) fn cloned_for_store(&self) -> Self {
        match self {
            Self::Owned(lock) => Self::Owned(Arc::clone(lock)),
            Self::Turn { .. } => Self::turn(),
        }
    }

    pub(crate) fn release(&self) {
        if let Self::Owned(lock) = self {
            lock.lock().unwrap_or_else(|e| e.into_inner()).take();
        }
    }

    pub(crate) fn acquire_turn(
        &self,
        path: &Path,
        timeout: Duration,
        read_only: bool,
    ) -> Result<TurnGuard> {
        match self {
            Self::Owned(_) => Ok(TurnGuard {
                held: None,
                _lock: None,
            }),
            Self::Turn { held } => {
                if held.load(Ordering::Acquire) > 0 {
                    held.fetch_add(1, Ordering::AcqRel);
                    return Ok(TurnGuard {
                        held: Some(Arc::clone(held)),
                        _lock: None,
                    });
                }
                let lock = ProjectLock::turn(path, timeout, read_only)?;
                held.fetch_add(1, Ordering::AcqRel);
                Ok(TurnGuard {
                    held: Some(Arc::clone(held)),
                    _lock: Some(lock),
                })
            }
        }
    }
}

pub(crate) struct TurnGuard {
    held: Option<Arc<AtomicUsize>>,
    _lock: Option<ProjectLock>,
}

impl Drop for TurnGuard {
    fn drop(&mut self) {
        if let Some(held) = &self.held {
            held.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

pub fn is_window_owned(path: &Path) -> bool {
    let Ok(canon) = vidcut_system::dirs::canonical(path) else {
        return false;
    };
    probe_locked(&sidecar(&canon, ".open"))
}
