use vidcut_ai::speech_api::ReplyCache;
use vidcut_play::plugins::CatalogStore;
use vidcut_project::plugins::PluginCatalog;
use vidcut_storage::cache_db::CacheDb;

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

static PLUGIN_STORE: DbPluginStore = DbPluginStore;
static REPLY_CACHE: DbReplyCache = DbReplyCache;

pub(crate) fn ready() {
    vidcut_play::plugins::set_store(&PLUGIN_STORE);
    vidcut_ai::speech_api::set_reply_cache(&REPLY_CACHE);
}
