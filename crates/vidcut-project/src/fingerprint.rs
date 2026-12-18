use crate::model::{AlphaMode, ColorSpace, Media};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

use sha2::{Digest, Sha256};

const WHOLE: u64 = 10 * 1024 * 1024;

const PIECE: u64 = 1024 * 1024;

pub fn file(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    let mut hash = Sha256::new();
    if size <= WHOLE {
        let mut buf = Vec::with_capacity(size as usize);
        f.read_to_end(&mut buf)?;
        hash.update(&buf);
    } else {
        let mut buf = vec![0; PIECE as usize];
        for at in [0, size / 2 - PIECE / 2, size - PIECE] {
            f.seek(SeekFrom::Start(at))?;
            f.read_exact(&mut buf)?;
            hash.update(&buf);
        }
    }
    Ok(hex(&hash.finalize()))
}

pub fn pictures(first: &Path, middle: &Path, last: &Path) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    for picture in [first, middle, last] {
        hash.update(file(picture)?.as_bytes());
    }
    Ok(hex(&hash.finalize()))
}

pub fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub fn short_digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes)[..16])
}

pub fn uuid_like(bytes: &[u8]) -> String {
    let h = short_digest(bytes);
    format!(
        "{{{}-{}-{}-{}-{}}}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Origin {
    pub name: Arc<str>,
    pub text: Arc<str>,
}

impl Origin {
    pub fn stamp(&self, bytes: &[u8]) -> Vec<u8> {
        let mut file = Vec::with_capacity(4 + self.text.len() + bytes.len());
        file.extend_from_slice(&(self.text.len() as u32).to_le_bytes());
        file.extend_from_slice(self.text.as_bytes());
        file.extend_from_slice(bytes);
        file
    }

    pub fn check<'a>(&self, file: &'a [u8]) -> Option<&'a [u8]> {
        let (len, rest) = file.split_first_chunk::<4>()?;
        let (text, bytes) = rest.split_at_checked(u32::from_le_bytes(*len) as usize)?;
        (text == self.text.as_bytes()).then_some(bytes)
    }
}

pub fn origin(path: &Path, size: u64, mtime_ns: i64) -> Origin {
    let path = path.as_os_str();
    Origin {
        name: format!(
            "{}-{size}-{mtime_ns}",
            short_digest(path.as_encoded_bytes())
        )
        .into(),
        text: format!("{size} {mtime_ns} {}", path.to_string_lossy()).into(),
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(char::from(DIGITS[usize::from(b >> 4)]));
        s.push(char::from(DIGITS[usize::from(b & 15)]));
    }
    s
}

pub(crate) fn stamp_of(path: &Path) -> Option<(u64, std::time::SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

pub fn media_origin(media: &Media) -> Origin {
    origin(&media.path, media.size, media.mtime_ns)
}

pub fn proxy_origin(media: &Media) -> Origin {
    let content = media.fingerprint.clone().or_else(|| match &media.sequence {
        Some(s) => {
            let file = |k| media.sequence_file(k);
            let last = s.count.saturating_sub(1);
            pictures(&file(0)?, &file(s.count / 2)?, &file(last)?).ok()
        }
        None => file(&media.path).ok(),
    });
    let origin = match content {
        Some(content) => content_origin(&content, media.size, media.mtime_ns),
        None => media_origin(media),
    };
    match media.color_space {
        ColorSpace::Tagged => origin,
        s => Origin {
            name: format!("{}-{}", origin.name, s.key()).into(),
            text: format!("{} {}", origin.text, s.key()).into(),
        },
    }
}

fn content_origin(content: &str, size: u64, mtime_ns: i64) -> Origin {
    Origin {
        name: format!("{}-{size}-{mtime_ns}", content.get(..32).unwrap_or(content)).into(),
        text: format!("{size} {mtime_ns} {content}").into(),
    }
}

pub fn drawn_alpha(media: &Media) -> AlphaMode {
    match &media.info.video {
        Some(v) if v.alpha => media.alpha_mode,
        _ => AlphaMode::Straight,
    }
}

pub fn picture_look(media: &Media, lut: Option<&Path>) -> String {
    let space = match media.color_space {
        ColorSpace::Tagged => String::new(),
        s => format!("-{}", s.key()),
    };
    let alpha = match drawn_alpha(media) {
        AlphaMode::Straight => String::new(),
        a => format!("-alpha-{}", a.title().to_lowercase()),
    };
    let lut = lut.map_or(String::new(), |path| {
        let stamp = crate::cube::stamp(path);
        format!("-lut-{}", short_digest(stamp.as_bytes()))
    });
    format!("{space}{alpha}{lut}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_digest_is_the_sha256_of_the_bytes() {
        assert_eq!(
            digest(b"vidcut"),
            "0af8ae7dbfee97fdeea3674c384c91590fa5b19f0156445533f4a166fa5308e0"
        );
    }

    #[test]
    fn a_short_digest_is_the_first_128_bits() {
        assert_eq!(short_digest(b"vidcut"), "0af8ae7dbfee97fdeea3674c384c9159");
    }

    #[test]
    fn an_origin_holds_the_path_size_and_time() {
        let o = origin(Path::new("/media/a.mov"), 1000, 1_700_000_000_000_000_000);
        assert_eq!(
            &*o.name,
            "e0d49d7e2c09594b794f649dea1dcd1e-1000-1700000000000000000"
        );
        assert_eq!(&*o.text, "1000 1700000000000000000 /media/a.mov");
    }

    #[test]
    fn a_stamped_file_gives_its_bytes_back() {
        let o = origin(Path::new("/media/a.mov"), 1000, 1);
        assert_eq!(o.check(&o.stamp(b"pictures")), Some(&b"pictures"[..]));
    }

    #[test]
    fn a_file_made_from_another_origin_gives_nothing() {
        let older = origin(Path::new("/media/a.mov"), 1000, 1);
        let newer = origin(Path::new("/media/a.mov"), 1000, 2);
        assert_eq!(newer.check(&older.stamp(b"pictures")), None);
    }

    #[test]
    fn a_file_without_an_origin_gives_nothing() {
        let o = origin(Path::new("/media/a.mov"), 1000, 1);
        assert_eq!(o.check(b"vct2 pictures"), None);
    }

    #[test]
    fn a_proxy_is_named_by_its_source_content() {
        let content = "2fd8af6d5960715e00f1226c72fe55ec1612534ac6ce5cb81a086e4ff4fc3261";
        let o = content_origin(content, 431136792955, 1791643881192984611);
        assert_eq!(
            &*o.name,
            "2fd8af6d5960715e00f1226c72fe55ec-431136792955-1791643881192984611"
        );
    }
}
