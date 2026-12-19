//! Shared application state.

use std::sync::{Arc, RwLock};

use nova_core::database::{kv::KvStore, Db};
use nova_core::settings::Settings;

use crate::browser::BrowserService;
use crate::downloader::manager::DownloadManager;
use crate::paths::AppPaths;

pub struct AppState {
    pub db: Arc<Db>,
    pub kv: KvStore,
    pub settings: Arc<RwLock<Settings>>,
    pub paths: Arc<AppPaths>,
    pub manager: Arc<DownloadManager>,
    /// Browser integration (native messaging bridge, extension/host setup).
    pub browser: Arc<BrowserService>,
}

impl AppState {
    /// Snapshot of the current settings.
    pub fn settings_snapshot(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }
}
