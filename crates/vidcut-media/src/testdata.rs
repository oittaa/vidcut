use std::path::PathBuf;

pub fn root() -> PathBuf {
    if let Some(dir) = std::env::var_os("VIDCUT_TEST_DATA") {
        return PathBuf::from(dir);
    }
    vidcut_system::dirs::home()
        .join("Downloads")
        .join("vidcut-tmp")
}
