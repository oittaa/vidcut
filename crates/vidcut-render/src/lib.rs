mod ahead;
pub mod audio;
pub mod renderer;
mod reverb;
pub mod stretch;
pub mod subtitles;
pub mod titles;
pub mod upscale_sizes;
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

pub trait MaskStore: Send + Sync {
    fn read(&self, name: &str) -> Option<Vec<u8>>;
    fn write(&self, name: &str, bytes: &[u8]);
    fn has(&self, name: &str) -> bool;
}

static MASK_STORE: OnceLock<&'static dyn MaskStore> = OnceLock::new();

pub fn set_mask_store(store: &'static dyn MaskStore) {
    let _ = MASK_STORE.set(store);
}

pub fn has_stored_mask(name: &str) -> bool {
    MASK_STORE.get().is_some_and(|s| s.has(name))
}

pub fn get_stored_mask(name: &str) -> Option<Arc<[f32]>> {
    let bytes = MASK_STORE.get()?.read(name)?;
    vidcut_project::masks::from_bytes(&bytes)
}

#[derive(Clone)]
pub struct Caches {
    burn: vidcut_draw::burn::BurnCaches,
    media: vidcut_media::MediaCaches,
    light_ranks: vidcut_draw::light::RanksCache,
    masks: vidcut_project::masks::MaskMaps,
    plugins: vidcut_plugins::CatalogCache,
}

impl Default for Caches {
    fn default() -> Self {
        Self {
            burn: Default::default(),
            media: Default::default(),
            light_ranks: Default::default(),
            masks: vidcut_project::masks::MaskMaps::with_loader(Arc::new(get_stored_mask)),
            plugins: Default::default(),
        }
    }
}

impl std::fmt::Debug for Caches {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Caches").finish_non_exhaustive()
    }
}

impl Caches {
    pub fn font_set(&self, files: &[ProjectFont]) -> FontSet {
        if let Some(set) = self.burn.cached(files) {
            return set;
        }
        let bytes = files::read_fonts(files, PROJECT_FONTS_MAX_BYTES);
        self.burn.from_bytes(files, bytes)
    }

    pub fn put_mask(&self, name: &str, map: Arc<[f32]>) {
        if let Some(bytes) = vidcut_project::masks::to_bytes(&map)
            && let Some(store) = MASK_STORE.get()
        {
            store.write(name, &bytes);
        }
        self.masks.put(name, map);
    }

    pub fn get_mask(&self, name: &str) -> Option<Arc<[f32]>> {
        self.masks.get(name)
    }

    pub fn has_mask(&self, name: &str) -> bool {
        self.masks.has(name) || has_stored_mask(name)
    }

    pub fn plugin_catalog(&self, config: &ScanConfig) -> vidcut_project::plugins::PluginCatalog {
        self.plugins.catalog(config)
    }

    pub fn refresh_plugin_catalog(
        &self,
        config: &ScanConfig,
        force_rescan: bool,
    ) -> vidcut_project::plugins::PluginCatalog {
        self.plugins.refresh_catalog(config, force_rescan)
    }

    pub fn h264_open_gop(&self, source: &Input) -> bool {
        self.media.h264_open_gop(source)
    }

    pub fn screen(&self) -> screen::Screen {
        screen::Screen::new().with_masks(self.masks.clone())
    }

    pub fn meter(&self) -> light::Meter {
        light::Meter::with_ranks(self.light_ranks.clone())
    }

    pub fn media(&self) -> &vidcut_media::MediaCaches {
        &self.media
    }

    pub fn light_ranks(&self) -> &light::RanksCache {
        &self.light_ranks
    }

    pub fn plugin_cache(&self) -> &vidcut_plugins::CatalogCache {
        &self.plugins
    }
}

pub mod thumbs {
    pub use vidcut_draw::thumbs::{
        filmstrip, filmstrip_cached, filmstrip_pictures, filmstrip_pictures_cached, from_bytes,
        to_bytes,
    };
}

pub mod light {
    pub use vidcut_draw::light::{
        LightCache, Lights, Meter, RanksCache, Span, made_level, made_level_with, made_shots,
        made_shots_with, set_cache,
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
