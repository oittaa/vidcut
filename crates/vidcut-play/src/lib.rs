pub mod export;
#[cfg(feature = "dev-tools")]
pub mod hdr_check;
pub mod mask;
pub mod player;
pub mod plugins;
pub mod proxy;
pub mod render_cache;
mod reverb;
pub mod stabilize;
pub(crate) mod stretch;
pub mod tracking;

pub(crate) fn load_lut(
    path: &std::path::Path,
) -> vidcut_media::error::Result<vidcut_draw::screen::Lut> {
    let file = vidcut_media::files::read_lut(path)?;
    vidcut_draw::screen::load_lut(path, file.stamp, &file.bytes)
}

pub(crate) fn font_set(files: &[vidcut_project::model::ProjectFont]) -> vidcut_draw::burn::FontSet {
    if let Some(set) = vidcut_draw::burn::FontSet::cached(files) {
        return set;
    }
    let bytes = vidcut_media::files::read_fonts(files, vidcut_draw::burn::PROJECT_FONTS_MAX_BYTES);
    vidcut_draw::burn::FontSet::from_bytes(files, bytes)
}

pub(crate) fn piece_stamp(piece: &vidcut_plan::render::VideoPiece) -> (u64, i64) {
    match piece {
        vidcut_plan::render::VideoPiece::Source { path, .. } => {
            vidcut_media::files::stamp(path).unwrap_or((0, 0))
        }
        _ => (0, 0),
    }
}
