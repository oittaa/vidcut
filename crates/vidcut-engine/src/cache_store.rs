use std::path::{Path, PathBuf};

use vidcut_ai::models::{DownloadWriter, ModelStore, UploadGuard};
use vidcut_ai::speech_api::ReplyCache;
use vidcut_export::render_cache::{RenderTarget, VideoMetaStore};
use vidcut_media::hw::DecoderTestStore;
use vidcut_plan::render_cache::{Key, ListedMeta, MetaStore, is_cache_video};
use vidcut_plugins::CatalogStore;
use vidcut_project::masks::MaskCache;
use vidcut_project::plugins::PluginCatalog;
use vidcut_project::render_cache::MadeRecord;
use vidcut_render::light::LightCache;
use vidcut_storage::cache;
use vidcut_storage::cache_db::CacheDb;
use vidcut_storage::models;

struct DbPluginStore;

impl CatalogStore for DbPluginStore {
    fn load(&self) -> PluginCatalog {
        match CacheDb::load_plugins() {
            Ok(cat) => cat,
            Err(e) => {
                vidcut_log::warn!("loading plugin catalog: {e}");
                PluginCatalog::default()
            }
        }
    }

    fn save(&self, catalog: &PluginCatalog) {
        if let Err(e) = CacheDb::write_plugins(catalog) {
            vidcut_log::warn!("saving plugin catalog: {e}");
        }
    }
}

struct DbReplyCache;

impl ReplyCache for DbReplyCache {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        CacheDb::load_speech_reply(key)
    }

    fn put(&self, key: &str, bytes: &[u8]) {
        if let Err(e) = CacheDb::write_speech_reply(key, bytes) {
            vidcut_log::warn!("saving speech reply: {e}");
        }
    }
}

struct DbRenderMeta;

impl MetaStore for DbRenderMeta {
    fn list(&self, dir: &Path, names: &[String]) -> Result<ListedMeta, String> {
        CacheDb::render_cache_entries(dir, names).map_err(|e| {
            vidcut_log::warn!("reading render cache metadata for {}: {e}", dir.display());
            e.message
        })
    }

    fn remove_video(&self, name: &str) {
        if let Err(e) = CacheDb::render_cache_remove_video(name) {
            vidcut_log::warn!("removing render cache row {name}: {e}");
        }
    }

    fn add_drop(&self, dir: &Path, mark: Key) {
        if let Err(e) = CacheDb::render_cache_add_drop(dir, mark) {
            vidcut_log::warn!("saving render cache drop mark: {e}");
        }
    }

    fn clear_dir(&self, dir: &Path, names: &[String]) {
        if let Err(e) = CacheDb::render_cache_clear_dir(dir, names) {
            vidcut_log::warn!("clearing render cache metadata for {}: {e}", dir.display());
        }
    }

    fn touch_video(&self, file: &Path) {
        cache::touch_render_video(file);
    }

    fn scan_videos(&self, dir: &Path) -> Vec<(PathBuf, String)> {
        cache::scan_render_videos(dir, &is_cache_video)
    }

    fn remove_video_file(&self, file: &Path) {
        cache::remove_render_file(file);
    }

    fn clear_dir_files(&self, dir: &Path) -> Vec<String> {
        cache::clear_render_dir_files(dir, &is_cache_video)
    }

    fn file_bytes(&self, file: &Path) -> Option<u64> {
        cache::file_bytes(file)
    }
}

struct StorageRenderTarget(cache::PreparedVideo);

impl RenderTarget for StorageRenderTarget {
    fn dest(&self) -> &Path {
        self.0.dest()
    }

    fn part(&self) -> &Path {
        self.0.part()
    }

    fn commit(self: Box<Self>, keys: &[Key], made: &MadeRecord) -> Result<(), String> {
        self.0.commit(keys, made)
    }
}

impl vidcut_render::MadeStore for DbRenderMeta {
    fn get_made(&self, name: &str) -> Option<MadeRecord> {
        CacheDb::render_cache_made(name)
    }
}

impl VideoMetaStore for DbRenderMeta {
    fn prepare_video(&self, dir: &Path, file_name: &str) -> Result<Box<dyn RenderTarget>, String> {
        cache::prepare_render_video(dir, file_name)
            .map(|t| Box::new(StorageRenderTarget(t)) as Box<dyn RenderTarget>)
    }
}

struct DiskLightCache;

impl LightCache for DiskLightCache {
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        cache::analysis::read_named(name)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let _ = cache::analysis::write_named(name, bytes);
    }
}

struct DiskMaskCache;

impl MaskCache for DiskMaskCache {
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        cache::masks::read(name)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let _ = cache::masks::write(name, bytes);
    }

    fn has(&self, name: &str) -> bool {
        cache::masks::has(name)
    }
}

pub(crate) struct DiskDecoderTests;

impl DecoderTestStore for DiskDecoderTests {
    fn ensure(
        &self,
        file_name: &str,
        make: &mut dyn FnMut(&Path) -> vidcut_media::error::Result<()>,
    ) -> vidcut_media::error::Result<PathBuf> {
        cache::ensure_decoder_test(file_name, make)
    }

    fn added(&self, path: &Path) {
        cache::decoder_test_added(path);
    }
}

struct StorageDownload(models::Download);

impl DownloadWriter for StorageDownload {
    fn target(&self) -> &Path {
        self.0.target()
    }

    fn part(&self) -> &Path {
        self.0.part()
    }

    fn already_present(&self) -> bool {
        self.0.already_present()
    }

    fn open_writer(&self, append: bool) -> std::io::Result<std::fs::File> {
        self.0.open_writer(append)
    }

    fn discard_part(&self) {
        self.0.discard_part();
    }

    fn finish(self: Box<Self>) -> std::io::Result<PathBuf> {
        self.0.finish()
    }
}

struct StorageUpload(models::UploadFile);

impl UploadGuard for StorageUpload {
    fn path(&self) -> &Path {
        self.0.path()
    }
}

struct StorageModelStore;

impl ModelStore for StorageModelStore {
    fn dir(&self) -> PathBuf {
        models::dir()
    }

    fn file_path(&self, dir: &Path, name: &str) -> PathBuf {
        models::file_path(dir, name)
    }

    fn has_file(&self, dir: &Path, name: &str, bytes: u64) -> bool {
        models::has_file(dir, name, bytes)
    }

    fn runtime_home(&self, dir: &Path, version: &str) -> PathBuf {
        models::runtime_home(dir, version)
    }

    fn runtime_library(&self, dir: &Path, version: &str, library: &str) -> PathBuf {
        models::runtime_library(dir, version, library)
    }

    fn has_runtime(&self, dir: &Path, version: &str, library: &str) -> bool {
        models::has_runtime(dir, version, library)
    }

    fn begin_download(&self, dir: &Path, name: &str) -> std::io::Result<Box<dyn DownloadWriter>> {
        models::begin_download(dir, name)
            .map(|d| Box::new(StorageDownload(d)) as Box<dyn DownloadWriter>)
    }

    fn unpack_runtime(
        &self,
        dir: &Path,
        archive: &Path,
        version: &str,
        library: &str,
    ) -> std::io::Result<()> {
        models::unpack_runtime(dir, archive, version, library)
    }

    fn upload_dir(&self) -> std::io::Result<PathBuf> {
        models::upload_dir()
    }

    fn upload_file(&self, dir: &Path, name: &str) -> Box<dyn UploadGuard> {
        Box::new(StorageUpload(models::UploadFile::new(dir, name)))
    }
}

static PLUGIN_STORE: DbPluginStore = DbPluginStore;
static REPLY_CACHE: DbReplyCache = DbReplyCache;
static RENDER_META: DbRenderMeta = DbRenderMeta;
static LIGHT_CACHE: DiskLightCache = DiskLightCache;
static MASK_CACHE: DiskMaskCache = DiskMaskCache;
static MODEL_STORE: StorageModelStore = StorageModelStore;
pub(crate) static DECODER_TESTS: DiskDecoderTests = DiskDecoderTests;

pub(crate) fn ready() {
    vidcut_plugins::set_store(&PLUGIN_STORE);
    vidcut_ai::speech_api::set_reply_cache(&REPLY_CACHE);
    vidcut_plan::render_cache::set_meta_store(&RENDER_META);
    vidcut_export::render_cache::set_meta_store(&RENDER_META);
    vidcut_render::set_made_store(&RENDER_META);
    vidcut_play::player::register_title_store();
    vidcut_render::light::set_cache(&LIGHT_CACHE);
    vidcut_project::masks::set_cache(&MASK_CACHE);
    vidcut_ai::models::set_store(&MODEL_STORE);
}
