use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LutList {
    pub folder: PathBuf,
    pub folders: Vec<PathBuf>,
    pub luts: Vec<Lut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lut {
    pub name: String,
    pub menu: Vec<String>,
    pub path: PathBuf,
}

pub fn dir() -> PathBuf {
    vidcut_system::dirs::config().join("LUT")
}

impl LutList {
    pub fn find(&self, path: &Path) -> Option<&Lut> {
        self.luts.iter().find(|l| l.path == path)
    }
}

pub fn is_lut(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        crate::cube::EXTENSIONS
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    })
}

#[cfg(test)]
mod tests {
    use super::is_lut;
    use std::path::Path;

    #[test]
    fn the_lists_take_cube_vlt_clf_and_xml_files() {
        assert!(is_lut(Path::new("a/Look.cube")));
        assert!(is_lut(Path::new("a/Look.VLT")));
        assert!(is_lut(Path::new("a/Look.clf")));
        assert!(is_lut(Path::new("a/Look.XML")));
        assert!(!is_lut(Path::new("a/Look.dctl")));
        assert!(!is_lut(Path::new("a/Look.ilut")));
    }
}
