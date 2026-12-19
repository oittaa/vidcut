use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::model::ImageSequence;

pub const MEDIA_TYPES: &[&str] = &[
    "mp4", "mov", "mkv", "webm", "avi", "mxf", "m4v", "ts", "mts", "m2ts", "mpg", "mpeg", "vob",
    "3gp", "dv", "wmv", "flv", "ogv", "gif", "braw", "wav", "aif", "aiff", "flac", "mp3", "m4a",
    "aac", "ogg", "opus", "wma",
];

pub const IMAGE_TYPES: &[&str] = &[
    "png", "jpg", "jpeg", "tif", "tiff", "exr", "dpx", "dng", "tga", "bmp", "webp",
];

pub const SUBTITLE_TYPES: &[&str] = &["srt", "srtx", "vtt", "webvtt", "ttml", "dfxp", "xml"];

pub const FONT_TYPES: &[&str] = &["ttf", "otf", "ttc", "otc"];

pub const NOT_MEDIA: &str = "not a media file";

pub fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

pub fn is_media(path: &Path) -> bool {
    let ext = extension(path);
    MEDIA_TYPES.contains(&ext.as_str()) || IMAGE_TYPES.contains(&ext.as_str())
}

pub fn is_image(path: &Path) -> bool {
    IMAGE_TYPES.contains(&extension(path).as_str())
}

pub fn is_font(path: &Path) -> bool {
    FONT_TYPES.contains(&extension(path).as_str())
}

pub fn sort_by_name(paths: &mut [PathBuf]) {
    paths.sort_by_cached_key(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        (name.to_lowercase(), p.clone())
    });
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Folder {
    pub path: PathBuf,
    pub files: Vec<PathBuf>,
    pub folders: Vec<Folder>,
    pub error: Option<String>,
}

impl Folder {
    pub fn name(&self) -> String {
        match self.path.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => self
                .path
                .to_string_lossy()
                .trim_end_matches(['/', '\\'])
                .to_string(),
        }
    }

    pub fn runs_here(&self) -> Vec<(PathBuf, ImageSequence)> {
        let names: HashSet<String> = self
            .files
            .iter()
            .filter_map(|f| Some(f.file_name()?.to_str()?.to_string()))
            .collect();
        let mut taken: HashSet<PathBuf> = HashSet::new();
        let mut runs = Vec::new();
        for file in &self.files {
            if taken.contains(file) || !is_image(file) {
                continue;
            }
            let Some(s) = crate::sequence::find_among(file, &names)
                .ok()
                .filter(|s| s.count >= 2)
            else {
                continue;
            };
            taken.extend((0..s.count).map(|k| s.file(&self.path, k)));
            runs.push((file.clone(), s));
        }
        runs
    }

    pub fn runs(&self) -> Vec<(PathBuf, ImageSequence)> {
        let mut runs = self.runs_here();
        for f in &self.folders {
            runs.extend(f.runs());
        }
        runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_is_known_by_its_extension_in_any_case() {
        assert!(is_media(Path::new("/shoot/A001.MOV")));
        assert!(is_media(Path::new("/shoot/A001.BRAW")));
        assert!(is_media(Path::new("/shoot/frame_0001.exr")));
        assert!(is_media(Path::new("/shoot/frame_0001.dng")));
        assert!(is_image(Path::new("/shoot/frame_0001.DNG")));
        assert!(!is_media(Path::new("/shoot/notes.txt")));
        assert!(!is_media(Path::new("/shoot/README")));
    }

    #[test]
    fn names_sort_ignoring_case() {
        let mut paths: Vec<PathBuf> = ["/s/B-close.mp4", "/s/a-wide.mp4", "/s/clip.mp4"]
            .iter()
            .map(PathBuf::from)
            .collect();
        sort_by_name(&mut paths);
        assert_eq!(
            paths,
            ["/s/a-wide.mp4", "/s/B-close.mp4", "/s/clip.mp4"].map(PathBuf::from)
        );
    }

    #[test]
    fn a_folder_is_named_by_its_last_part() {
        let folder = Folder {
            path: PathBuf::from("/footage/Day 1"),
            ..Folder::default()
        };
        assert_eq!(folder.name(), "Day 1");
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_is_named_by_its_letter() {
        let drive = Folder {
            path: PathBuf::from(r"E:\"),
            ..Folder::default()
        };
        assert_eq!(drive.name(), "E:");
    }

    #[test]
    fn numbered_images_two_or_more_in_a_row_make_runs() {
        let shoot = Folder {
            path: PathBuf::from("/shoot"),
            files: [
                "img_0001.png",
                "img_0002.png",
                "img_0003.png",
                "logo_1.png",
                "take_2.mp4",
            ]
            .iter()
            .map(|n| Path::new("/shoot").join(n))
            .collect(),
            ..Folder::default()
        };
        let runs: Vec<(String, u64)> = shoot
            .runs()
            .into_iter()
            .map(|(_, s)| (s.display(), s.count))
            .collect();
        assert_eq!(runs, [("img_[0001-0003].png".to_string(), 3)]);
    }
}
