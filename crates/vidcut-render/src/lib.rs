mod ahead;
pub mod audio;
pub mod renderer;
mod reverb;
pub mod stretch;
pub mod subtitles;
pub mod titles;
pub mod video;

pub mod screen {
    pub use vidcut_draw::screen::{
        Decoder, Drawn, Gpu, Lut, Made, Origin, Over, Picture, Sampling, Screen, ShotsShown, Shown,
        Upscaled, WipeOverlay, WipeStill, drawing, filled, kernel, wipe_still_from_floats,
    };

    pub mod scope {
        pub use vidcut_draw::screen::scope::{LARGEST, SMALLEST, marks};
    }
}

pub mod burn {
    pub use vidcut_draw::burn::{
        Arrangement, FontSet, Painted, backing_box, paint, probe_font, text_plus_letters, title,
        title_letters,
    };
}

pub mod thumbs {
    pub use vidcut_draw::thumbs::{filmstrip, filmstrip_pictures, from_bytes, to_bytes};
}

pub mod light {
    pub use vidcut_draw::light::{
        LightCache, Lights, Meter, Span, made_level, made_shots, set_cache,
    };
}

pub mod auto_color {
    pub use vidcut_draw::auto_color::balance;
}

pub mod lens {
    pub use vidcut_draw::lens::{estimate_luma, luma_of, name, working};
}

pub mod codes {
    pub use vidcut_draw::codes::rgba;
}

pub mod make {
    #[cfg(feature = "dev-tools")]
    pub use vidcut_draw::make::Single;
    pub use vidcut_draw::make::{Fitting, Maker};
}

use std::path::Path;
use std::sync::{Arc, OnceLock};

pub use vidcut_plugins::ScanConfig;

use vidcut_draw::burn::{FontSet, PROJECT_FONTS_MAX_BYTES};
use vidcut_draw::screen::{Cached, Lut, TitlePicture};
use vidcut_media::decode::Input;
use vidcut_media::error::Result;
use vidcut_media::files;
use vidcut_plan::render::VideoPiece;
use vidcut_project::model::ProjectFont;
use vidcut_project::render_cache::MadeRecord;

pub fn load_lut(path: &Path) -> Result<Lut> {
    let file = files::read_lut(path)?;
    vidcut_draw::screen::load_lut(path, file.stamp, &file.bytes)
}

pub fn font_set(files: &[ProjectFont]) -> FontSet {
    if let Some(set) = FontSet::cached(files) {
        return set;
    }
    let bytes = files::read_fonts(files, PROJECT_FONTS_MAX_BYTES);
    FontSet::from_bytes(files, bytes)
}

pub fn piece_stamp(piece: &VideoPiece) -> (u64, i64) {
    match piece {
        VideoPiece::Source { path, .. } => files::stamp(path).unwrap_or((0, 0)),
        _ => (0, 0),
    }
}

pub trait MadeStore: Send + Sync {
    fn get_made(&self, name: &str) -> Option<MadeRecord>;
}

static MADE_STORE: OnceLock<&'static dyn MadeStore> = OnceLock::new();

pub fn set_made_store(store: &'static dyn MadeStore) {
    let _ = MADE_STORE.set(store);
}

pub(crate) fn kept_made(input: &Input) -> Option<Arc<[Arc<Cached>]>> {
    let Input::File { path, .. } = input else {
        return None;
    };
    if !vidcut_plan::render_cache::is_cache_video(path) {
        return None;
    }
    let name = path.file_name()?.to_str()?;
    let MadeRecord { written, frames } = MADE_STORE.get()?.get_made(name)?;
    Some(
        frames
            .into_iter()
            .map(|layers| Arc::new(Cached { written, layers }))
            .collect(),
    )
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum TitleKey {
    Title(Box<titles::Key>),
    Cues(subtitles::Key),
}

pub type TitlePictures = Arc<[Option<Arc<TitlePicture>>]>;

pub trait TitleStore: Send + Sync {
    fn title_pictures(&self, key: &TitleKey) -> Option<TitlePictures>;
    fn keep_titles(&self, key: TitleKey, pictures: TitlePictures);
}

static TITLE_STORE: OnceLock<&'static dyn TitleStore> = OnceLock::new();

pub fn set_title_store(store: &'static dyn TitleStore) {
    let _ = TITLE_STORE.set(store);
}

pub(crate) fn title_pictures(key: &TitleKey) -> Option<TitlePictures> {
    TITLE_STORE.get()?.title_pictures(key)
}

pub(crate) fn keep_titles(key: TitleKey, pictures: TitlePictures) {
    if let Some(store) = TITLE_STORE.get() {
        store.keep_titles(key, pictures);
    }
}

#[derive(Default)]
pub(crate) struct HeldTitles(Vec<(TitleKey, TitlePictures)>);

impl HeldTitles {
    pub(crate) fn new(held: Vec<(TitleKey, TitlePictures)>) -> Self {
        Self(held)
    }

    pub(crate) fn get(&self, key: &TitleKey) -> Option<TitlePictures> {
        title_pictures(key).or_else(|| {
            let (_, pictures) = self.0.iter().find(|(k, _)| k == key)?;
            Some(pictures.clone())
        })
    }
}
