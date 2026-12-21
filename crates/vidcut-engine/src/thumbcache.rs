use std::sync::Mutex;

use vidcut_project::fingerprint::Origin;
use vidcut_project::image::Image;
use vidcut_project::model::Media;
use vidcut_storage::cache::thumbs;

pub(crate) const THUMBS: usize = 24;

pub(crate) const THUMB_SIZE: (u32, u32) = (192, 108);

pub(crate) fn thumbs_variant(media: &Media, look: &str) -> String {
    let pictures = media
        .sequence
        .as_ref()
        .map(|s| format!("-{}", s.count))
        .unwrap_or_default();
    let (w, h) = THUMB_SIZE;
    format!("s{THUMBS}-{w}x{h}{pictures}{look}.thumbs")
}

pub(crate) fn load_thumbs(origin: &Origin, variant: &str) -> Option<(Vec<Image>, Vec<f64>)> {
    vidcut_render::thumbs::from_bytes(origin.check(&thumbs::read(origin, variant)?)?)
}

pub(crate) fn has_thumbs(origin: &Origin, variant: &str) -> bool {
    thumbs::has(origin, variant)
}

pub(crate) fn store_thumbs(
    origin: &Origin,
    variant: &str,
    images: &[Image],
    times: &[f64],
) -> bool {
    vidcut_render::thumbs::to_bytes(images, times)
        .is_ok_and(|bytes| thumbs::write(origin, variant, &origin.stamp(&bytes)).is_ok())
}

pub(crate) const TILE_BLOCK: i64 = 64;

pub(crate) fn tile_variant(height: u32, block: i64, look: &str) -> String {
    format!("t{height}-b{block}{look}.thumbs")
}

fn decode_tiles(origin: &Origin, bytes: &[u8]) -> Option<Vec<(i64, Image)>> {
    let (images, frames) = vidcut_render::thumbs::from_bytes(origin.check(bytes)?)?;
    Some(frames.into_iter().map(|f| f as i64).zip(images).collect())
}

fn encode_tiles(
    origin: &Origin,
    mut all: Vec<(i64, Image)>,
    tiles: &[(i64, Image)],
) -> Option<Vec<u8>> {
    for (frame, image) in tiles {
        if !all.iter().any(|(f, _)| f == frame) {
            all.push((*frame, image.clone()));
        }
    }
    if let Some((_, last)) = tiles.last() {
        all.retain(|(_, i)| (i.width, i.height) == (last.width, last.height));
    }
    all.sort_by_key(|(f, _)| *f);
    let (frames, images): (Vec<f64>, Vec<Image>) =
        all.into_iter().map(|(f, i)| (f as f64, i)).unzip();
    let bytes = vidcut_render::thumbs::to_bytes(&images, &frames).ok()?;
    Some(origin.stamp(&bytes))
}

pub(crate) fn load_tiles(origin: &Origin, variant: &str) -> Option<Vec<(i64, Image)>> {
    decode_tiles(origin, &thumbs::read(origin, variant)?)
}

pub(crate) fn store_tiles(origin: &Origin, variant: &str, tiles: &[(i64, Image)]) {
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let all = load_tiles(origin, variant).unwrap_or_default();
    if let Some(bytes) = encode_tiles(origin, all, tiles) {
        let _ = thumbs::write(origin, variant, &bytes);
    }
}

pub(crate) fn clear() -> std::io::Result<()> {
    thumbs::clear()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn tiles_are_read_only_for_the_file_they_were_made_from() {
        let gray = Image {
            width: 16,
            height: 16,
            rgba: vec![128; 16 * 16 * 4],
        };
        let a = vidcut_project::fingerprint::origin(Path::new("/media/a.mov"), 1000, 1);
        let b = vidcut_project::fingerprint::origin(Path::new("/media/b.mov"), 1000, 1);
        let bytes = encode_tiles(&a, Vec::new(), &[(0, gray)]).unwrap();
        assert_eq!(decode_tiles(&a, &bytes).map(|tiles| tiles.len()), Some(1));
        assert!(decode_tiles(&b, &bytes).is_none());
    }
}
