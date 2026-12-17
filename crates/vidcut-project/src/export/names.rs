use std::path::{Path, PathBuf};

use super::LevelsFrom;
use vidcut_base::error::{Error, Result};

pub const DEFAULT_REEL: &str = "DefaultReelNum";

fn bad_filename_char(c: char) -> bool {
    matches!(
        c,
        '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*' | '\0'
    ) || c.is_control()
}

pub fn sanitize_reel(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if bad_filename_char(c) { '_' } else { c })
        .collect();
    let s = s
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string();
    if s.is_empty() { DEFAULT_REEL.into() } else { s }
}

pub fn sanitize(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if bad_filename_char(c) { '_' } else { c })
        .collect();
    let s = s
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string();
    if s.is_empty() { "clip".into() } else { s }
}

pub fn sanitize_suffix(suffix: &str) -> String {
    let s: String = suffix
        .chars()
        .map(|c| if bad_filename_char(c) { '_' } else { c })
        .collect();
    s.trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string()
}

pub fn kept_levels(dir: &Path, levels: u32, from: LevelsFrom) -> Result<PathBuf> {
    use std::path::{Component, Prefix};
    if levels == 0 {
        return Ok(PathBuf::new());
    }
    let names: Vec<_> = dir
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n),
            _ => None,
        })
        .collect();
    let n = levels as usize;
    match from {
        LevelsFrom::Tail => Ok(names[names.len().saturating_sub(n)..].iter().collect()),
        LevelsFrom::Head => {
            let disk = dir.components().next().is_some_and(|c| {
                matches!(c, Component::Prefix(p) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
            });
            if !disk {
                return Err(Error::usage(format!(
                    "{}: levels_from head needs a path with a drive letter",
                    dir.display()
                )));
            }
            Ok(names[(n - 1).min(names.len())..].iter().collect())
        }
    }
}

pub fn preserved_path_preview(source: &Path, levels: u32, from: LevelsFrom) -> Option<String> {
    if levels == 0 {
        return None;
    }
    let parent = source.parent().unwrap_or(Path::new(""));
    let rel = kept_levels(parent, levels, from).ok()?;
    if rel.as_os_str().is_empty() {
        return None;
    }
    Some(format!("{}{}", std::path::MAIN_SEPARATOR, rel.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserved_path_preview_shows_tail_and_head_levels() {
        assert_eq!(
            preserved_path_preview(Path::new("C:\\a\\b\\c\\clip.mov"), 0, LevelsFrom::Tail),
            None
        );
        let tail = format!("{}c", std::path::MAIN_SEPARATOR);
        assert_eq!(
            preserved_path_preview(Path::new("/a/b/c/clip.mov"), 1, LevelsFrom::Tail),
            Some(tail)
        );
        #[cfg(windows)]
        {
            assert_eq!(
                preserved_path_preview(Path::new("C:\\a\\b\\c\\clip.mov"), 1, LevelsFrom::Head),
                Some("\\a\\b\\c".into())
            );
            assert_eq!(
                preserved_path_preview(Path::new("C:\\a\\b\\c\\clip.mov"), 2, LevelsFrom::Head),
                Some("\\b\\c".into())
            );
        }
    }

    #[test]
    fn sanitize_and_suffix_strip_windows_reserved_chars_and_trailing_dots() {
        assert_eq!(sanitize("C: Master/1*?. "), "C_ Master_1__");
        assert_eq!(sanitize_suffix(":v2. "), "_v2");
        assert_eq!(sanitize_suffix(":v2?"), "_v2_");
    }
}
