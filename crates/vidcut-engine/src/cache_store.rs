use std::path::Path;

use vidcut_ai::speech_api::ReplyCache;
use vidcut_draw::light::LightCache;
use vidcut_plan::render_cache::{Key, ListedMeta, MetaStore};
use vidcut_play::plugins::CatalogStore;
use vidcut_play::render_cache::VideoMetaStore;
use vidcut_project::masks::MaskCache;
use vidcut_project::plugins::PluginCatalog;
use vidcut_project::render_cache::MadeRecord;
use vidcut_storage::cache_db::CacheDb;
use vidcut_storage::disk_cache::{self, Kind};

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
        disk_cache::used(file);
    }
}

impl VideoMetaStore for DbRenderMeta {
    fn put_video(&self, name: &str, keys: &[Key], made: &MadeRecord) -> std::io::Result<()> {
        CacheDb::render_cache_put_video(name, keys, made).map_err(std::io::Error::other)
    }

    fn remove_video(&self, name: &str) {
        MetaStore::remove_video(self, name);
    }

    fn get_made(&self, name: &str) -> Option<MadeRecord> {
        CacheDb::render_cache_made(name)
    }

    fn added(&self, dest: &Path) -> bool {
        disk_cache::added(dest)
    }
}

struct DiskLightCache;

impl LightCache for DiskLightCache {
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        disk_cache::read(&Kind::Analysis.dir().join(name))
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let _ = disk_cache::write(&Kind::Analysis.dir().join(name), bytes);
    }
}

struct DiskMaskCache;

impl MaskCache for DiskMaskCache {
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        disk_cache::read(&Kind::Masks.file(name, "map"))
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let _ = disk_cache::write(&Kind::Masks.file(name, "map"), bytes);
    }

    fn has(&self, name: &str) -> bool {
        Kind::Masks.file(name, "map").is_file()
    }
}

static PLUGIN_STORE: DbPluginStore = DbPluginStore;
static REPLY_CACHE: DbReplyCache = DbReplyCache;
static RENDER_META: DbRenderMeta = DbRenderMeta;
static LIGHT_CACHE: DiskLightCache = DiskLightCache;
static MASK_CACHE: DiskMaskCache = DiskMaskCache;

pub(crate) fn ready() {
    vidcut_play::plugins::set_store(&PLUGIN_STORE);
    vidcut_ai::speech_api::set_reply_cache(&REPLY_CACHE);
    vidcut_plan::render_cache::set_meta_store(&RENDER_META);
    vidcut_play::render_cache::set_meta_store(&RENDER_META);
    vidcut_draw::light::set_cache(&LIGHT_CACHE);
    vidcut_project::masks::set_cache(&MASK_CACHE);
}
