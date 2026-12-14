use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    pub pid: u32,
    pub socket: PathBuf,
    pub project: Option<PathBuf>,
    pub version: String,
}

pub(crate) fn dir() -> PathBuf {
    super::runtime_dir().join("instances")
}

pub(crate) fn socket_path(pid: u32) -> PathBuf {
    #[cfg(windows)]
    let name = {
        use std::hash::{BuildHasher, RandomState};
        static SALT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        let salt = SALT.get_or_init(|| RandomState::new().hash_one(std::process::id()));
        format!("{pid}-{salt:016x}.sock")
    };
    #[cfg(not(windows))]
    let name = format!("{pid}.sock");
    dir().join(name)
}

fn entry_path(pid: u32) -> PathBuf {
    dir().join(format!("{pid}.json"))
}

pub(crate) fn register(instance: &Instance) -> std::io::Result<()> {
    let dir = dir();
    super::private_dir(&dir)?;
    let path = entry_path(instance.pid);
    let json = serde_json::to_string_pretty(instance).map_err(std::io::Error::other)?;
    vidcut_project::temp::write(&path, json.as_bytes())
}

pub(crate) fn unregister(instance: &Instance) {
    let _ = std::fs::remove_file(entry_path(instance.pid));
    remove_socket(&instance.socket, &dir());
}

fn remove_socket(socket: &Path, dir: &Path) {
    if socket.parent() == Some(dir) {
        let _ = std::fs::remove_file(socket);
    }
}

#[cfg(unix)]
pub(crate) fn alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only checks for existence and permission.
    let r = unsafe { libc::kill(pid, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
pub(crate) fn alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, GetLastError, STILL_ACTIVE,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: opens the process only to read its exit code, and closes it.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0u32;
        let read = GetExitCodeProcess(process, &mut code);
        CloseHandle(process);
        read != 0 && code == STILL_ACTIVE as u32
    }
}

fn read(path: &Path) -> Option<Instance> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

pub fn list() -> Vec<Instance> {
    let Ok(entries) = std::fs::read_dir(dir()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let path = e.path();
        if path.extension().is_none_or(|x| x != "json") {
            continue;
        }
        match read(&path) {
            Some(i) if alive(i.pid) && super::transport::exists(&i.socket) => out.push(i),
            Some(i) if !alive(i.pid) => unregister(&i),
            _ => {}
        }
    }
    out.sort_by_key(|i| i.pid);
    out
}

#[cfg(test)]
mod tests {
    use super::remove_socket;

    #[test]
    fn a_socket_in_the_folder_goes() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("1234-salted.sock");
        std::fs::write(&socket, b"").unwrap();
        remove_socket(&socket, dir.path());
        assert!(!socket.exists());
    }

    #[test]
    fn a_file_outside_the_folder_stays() {
        let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let file = other.path().join("notes.txt");
        std::fs::write(&file, b"").unwrap();
        remove_socket(&file, dir.path());
        assert!(file.exists());
    }
}
