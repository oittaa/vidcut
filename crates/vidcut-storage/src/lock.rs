use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use vidcut_base::error::{Error, Result};

const POLL: Duration = Duration::from_millis(15);

#[cfg(windows)]
const ERROR_ACCESS_DENIED: i32 = 5;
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
            use std::os::unix::fs::MetadataExt;
            let same = self
                .file
                .as_ref()
                .and_then(|f| Some((f.metadata().ok()?, std::fs::metadata(&self.path).ok()?)))
                .is_some_and(|(fd, disk)| (fd.dev(), fd.ino()) == (disk.dev(), disk.ino()));
            if same {
                let _ = std::fs::remove_file(&self.path);
            }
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

#[cfg(windows)]
fn open_lock(path: &Path) -> std::io::Result<File> {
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
            Err(e)
                if matches!(
                    e.raw_os_error(),
                    Some(ERROR_SHARING_VIOLATION | ERROR_ACCESS_DENIED)
                ) && tries < 20 =>
            {
                tries += 1;
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(e) => return Err(e),
        }
    }
}

#[cfg(not(windows))]
fn open_lock(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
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
    let Ok(file) = OpenOptions::new().read(true).open(open_path) else {
        return false;
    };
    matches!(
        file.try_lock_shared(),
        Err(std::fs::TryLockError::WouldBlock)
    )
}

fn allow_read_only_bypass(e: &std::io::Error, read_only: bool, open_path: &Path) -> bool {
    if !read_only || probe_locked(open_path) {
        return false;
    }
    e.kind() == ErrorKind::ReadOnlyFilesystem
        || (!cfg!(windows) && e.kind() == ErrorKind::PermissionDenied)
}

pub(crate) struct ProjectLock {
    _turn: Option<LockFile>,
    _window: Option<LockFile>,
}

impl ProjectLock {
    pub(crate) fn window(path: &Path, timeout: Duration) -> Result<Self> {
        let open_path = sidecar(path, ".open");
        let lock_path = sidecar(path, ".lock");
        let mut tries = 0u32;
        let window = loop {
            match try_lock_file(&open_path) {
                Ok(Some(lock)) => break lock,
                Ok(None) if tries < 20 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(1));
                }
                Ok(None) => {
                    return Err(Error::conflict(format!(
                        "{} is already open in another vidcut window",
                        path.display()
                    )));
                }
                Err(e) => return Err(io_err(path, e)),
            }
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
                    if probe_locked(&open_path) {
                        drop(turn);
                        return Err(Error::conflict(format!(
                            "{} is open in a vidcut window",
                            path.display()
                        )));
                    }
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
                Err(e) if allow_read_only_bypass(&e, read_only, &open_path) => {
                    return Ok(Self {
                        _turn: None,
                        _window: None,
                    });
                }
                Err(e) => return Err(io_err(path, e)),
            }
        }
    }

    fn try_turn(path: &Path, read_only: bool) -> Result<Self> {
        let open_path = sidecar(path, ".open");
        let lock_path = sidecar(path, ".lock");
        match try_lock_file(&lock_path) {
            Ok(Some(turn)) => {
                if probe_locked(&open_path) {
                    drop(turn);
                    return Err(Error::conflict(format!(
                        "{} is open in a vidcut window",
                        path.display()
                    )));
                }
                Ok(Self {
                    _turn: Some(turn),
                    _window: None,
                })
            }
            Ok(None) => Err(Error::conflict(format!("{} is busy", path.display()))),
            Err(e) if allow_read_only_bypass(&e, read_only, &open_path) => Ok(Self {
                _turn: None,
                _window: None,
            }),
            Err(e) => Err(io_err(path, e)),
        }
    }
}

pub(crate) struct OwnedState {
    lock: Option<ProjectLock>,
    active: usize,
}

pub(crate) struct TurnState {
    owner: Option<ThreadId>,
    depth: usize,
    lock: Option<ProjectLock>,
}

pub(crate) enum Ownership {
    Owned(Arc<(Mutex<OwnedState>, Condvar)>),
    Turn(Arc<(Mutex<TurnState>, Condvar)>),
}

impl Ownership {
    pub(crate) fn owned(lock: ProjectLock) -> Self {
        Self::Owned(Arc::new((
            Mutex::new(OwnedState {
                lock: Some(lock),
                active: 0,
            }),
            Condvar::new(),
        )))
    }

    pub(crate) fn turn() -> Self {
        Self::Turn(Arc::new((
            Mutex::new(TurnState {
                owner: None,
                depth: 0,
                lock: None,
            }),
            Condvar::new(),
        )))
    }

    pub(crate) fn share(&self) -> Self {
        match self {
            Self::Owned(sync) => Self::Owned(Arc::clone(sync)),
            Self::Turn(sync) => Self::Turn(Arc::clone(sync)),
        }
    }

    pub(crate) fn cloned_for_store(&self) -> Self {
        match self {
            Self::Owned(sync) => Self::Owned(Arc::clone(sync)),
            Self::Turn(_) => Self::turn(),
        }
    }

    pub(crate) fn release(&self) {
        if let Self::Owned(sync) = self {
            let (mutex, cvar) = &**sync;
            let guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
            let mut state = cvar
                .wait_while(guard, |s| s.active > 0)
                .unwrap_or_else(|e| e.into_inner());
            let lock = state.lock.take();
            drop(state);
            drop(lock);
        }
    }

    pub(crate) fn acquire_turn(
        &self,
        path: &Path,
        timeout: Duration,
        read_only: bool,
    ) -> Result<TurnGuard> {
        match self {
            Self::Owned(sync) => {
                let (mutex, _) = &**sync;
                let mut state = mutex.lock().unwrap_or_else(|e| e.into_inner());
                if state.lock.is_none() {
                    return Err(Error::conflict(format!("{} is closed", path.display())));
                }
                state.active += 1;
                Ok(TurnGuard(GuardKind::Owned(Arc::clone(sync))))
            }
            Self::Turn(sync) => {
                let me = std::thread::current().id();
                let (mutex, cvar) = &**sync;
                let guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
                let mut state = cvar
                    .wait_while(guard, |s| s.owner.is_some_and(|o| o != me))
                    .unwrap_or_else(|e| e.into_inner());
                if state.owner == Some(me) {
                    state.depth += 1;
                    return Ok(TurnGuard(GuardKind::Turn(Arc::clone(sync))));
                }
                state.owner = Some(me);
                state.depth = 1;
                drop(state);
                match ProjectLock::turn(path, timeout, read_only) {
                    Ok(lock) => {
                        let mut state = mutex.lock().unwrap_or_else(|e| e.into_inner());
                        state.lock = Some(lock);
                        Ok(TurnGuard(GuardKind::Turn(Arc::clone(sync))))
                    }
                    Err(e) => {
                        let mut state = mutex.lock().unwrap_or_else(|e| e.into_inner());
                        state.owner = None;
                        state.depth = 0;
                        state.lock = None;
                        cvar.notify_all();
                        Err(e)
                    }
                }
            }
        }
    }

    pub(crate) fn try_acquire_turn(&self, path: &Path, read_only: bool) -> Result<TurnGuard> {
        match self {
            Self::Owned(sync) => {
                let (mutex, _) = &**sync;
                let mut state = mutex.lock().unwrap_or_else(|e| e.into_inner());
                if state.lock.is_none() {
                    return Err(Error::conflict(format!("{} is closed", path.display())));
                }
                state.active += 1;
                Ok(TurnGuard(GuardKind::Owned(Arc::clone(sync))))
            }
            Self::Turn(sync) => {
                let me = std::thread::current().id();
                let (mutex, cvar) = &**sync;
                let mut state = mutex.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(o) = state.owner {
                    if o == me {
                        state.depth += 1;
                        return Ok(TurnGuard(GuardKind::Turn(Arc::clone(sync))));
                    }
                    return Err(Error::conflict(format!("{} is busy", path.display())));
                }
                state.owner = Some(me);
                state.depth = 1;
                drop(state);
                match ProjectLock::try_turn(path, read_only) {
                    Ok(lock) => {
                        let mut state = mutex.lock().unwrap_or_else(|e| e.into_inner());
                        state.lock = Some(lock);
                        Ok(TurnGuard(GuardKind::Turn(Arc::clone(sync))))
                    }
                    Err(e) => {
                        let mut state = mutex.lock().unwrap_or_else(|e| e.into_inner());
                        state.owner = None;
                        state.depth = 0;
                        state.lock = None;
                        cvar.notify_all();
                        Err(e)
                    }
                }
            }
        }
    }
}

enum GuardKind {
    Owned(Arc<(Mutex<OwnedState>, Condvar)>),
    Turn(Arc<(Mutex<TurnState>, Condvar)>),
}

pub(crate) struct TurnGuard(GuardKind);

impl Drop for TurnGuard {
    fn drop(&mut self) {
        match &self.0 {
            GuardKind::Owned(sync) => {
                let (mutex, cvar) = &**sync;
                let mut state = mutex.lock().unwrap_or_else(|e| e.into_inner());
                state.active -= 1;
                if state.active == 0 {
                    cvar.notify_all();
                }
            }
            GuardKind::Turn(sync) => {
                let (mutex, cvar) = &**sync;
                let mut state = mutex.lock().unwrap_or_else(|e| e.into_inner());
                state.depth -= 1;
                let lock = if state.depth == 0 {
                    state.owner = None;
                    cvar.notify_all();
                    state.lock.take()
                } else {
                    None
                };
                drop(state);
                drop(lock);
            }
        }
    }
}

pub fn is_window_owned(path: &Path) -> bool {
    let Ok(canon) = vidcut_system::dirs::canonical(path) else {
        return false;
    };
    probe_locked(&sidecar(&canon, ".open"))
}
