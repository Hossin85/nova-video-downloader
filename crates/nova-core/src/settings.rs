//! Application settings model with safe defaults and JSON persistence.

use serde::{Deserialize, Serialize};

use crate::database::kv::KvStore;

/// Settings key inside the SQLite key/value store.
const SETTINGS_KEY: &str = "settings";

/// All user-configurable options of the app.
///
/// Missing fields in stored JSON are filled from `Default` thanks to
/// `#[serde(default)]`, so upgrades never break.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    // ── general ──────────────────────────────────────────────
    /// UI language: `ar` | `en` | `fr`
    pub language: String,
    /// `dark` | `light` | `system`
    pub theme: String,
    /// 0.9 … 1.3
    pub font_scale: f32,
    pub animations: bool,
    pub advanced_info: bool,
    pub autostart: bool,
    pub start_minimized: bool,
    pub check_updates: bool,
    pub clipboard_monitor: bool,
    pub notifications: bool,
    /// analyze a link automatically as soon as it is pasted
    pub auto_analyze: bool,
    /// pre-analyze links copied to the clipboard so the qualities are ready
    /// the moment the user opens them
    pub prefetch_clipboard: bool,

    // ── downloads ────────────────────────────────────────────
    pub default_dir: Option<String>,
    /// create `<default_dir>/<site name>/` sub-folders
    pub use_site_subfolder: bool,
    /// simultaneous active downloads (1–6)
    pub max_concurrent_downloads: u32,
    /// HTTP connections per direct download (1–8)
    pub connections_per_download: u32,
    /// concurrent HLS/DASH fragments handed to yt-dlp (1–16)
    pub fragment_concurrency: u32,
    /// use the bundled aria2c accelerator (multi-connection) for direct
    /// HTTP(S) streams handled by yt-dlp; falls back to yt-dlp's own
    /// downloader automatically if aria2c is missing or fails
    pub use_accelerator: bool,
    /// connections per file for the accelerator (1–16)
    pub accelerator_connections: u32,
    /// global speed limit in KB/s; 0 = unlimited
    pub max_speed_kbps: u32,
    /// network retry count before giving up
    pub retries: u32,
    /// resume interrupted downloads when the app starts
    pub resume_on_start: bool,
    /// keep partial files when a download is cancelled
    pub keep_temp_on_cancel: bool,
    /// preferred container: `original` | `mp4` | `mkv` | `webm`
    pub preferred_format: String,
    /// subtitle handling: `none` | `embed` | `file`
    pub subtitle_mode: String,
    /// existing-file policy: `rename` | `overwrite` | `ask` | `skip`
    pub duplicate_policy: String,

    // ── engines ──────────────────────────────────────────────
    /// explicit engine paths (optional overrides)
    pub ytdlp_path: Option<String>,
    pub ffmpeg_path: Option<String>,
    /// URL of the GitHub API `releases/latest` endpoint used by
    /// "check for updates". Configured after publishing a real repository.
    pub update_url: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: "ar".into(),
            theme: "dark".into(),
            font_scale: 1.0,
            animations: true,
            advanced_info: false,
            autostart: false,
            start_minimized: false,
            check_updates: true,
            clipboard_monitor: true,
            notifications: true,
            auto_analyze: true,
            prefetch_clipboard: true,

            default_dir: None,
            use_site_subfolder: false,
            max_concurrent_downloads: 3,
            connections_per_download: 8,
            fragment_concurrency: 16,
            use_accelerator: true,
            accelerator_connections: 16,
            max_speed_kbps: 0,
            retries: 5,
            resume_on_start: true,
            keep_temp_on_cancel: false,
            preferred_format: "original".into(),
            subtitle_mode: "none".into(),
            duplicate_policy: "rename".into(),

            ytdlp_path: None,
            ffmpeg_path: None,
            update_url: None,
        }
    }
}

impl Settings {
    /// Load settings from the store, falling back to defaults.
    pub fn load(kv: &KvStore) -> crate::Result<Self> {
        match kv.get(SETTINGS_KEY)? {
            Some(raw) => {
                let s: Settings = serde_json::from_str(&raw)?;
                Ok(s.clamped())
            }
            None => Ok(Self::default()),
        }
    }

    /// Persist settings.
    pub fn save(&self, kv: &KvStore) -> crate::Result<()> {
        kv.set(SETTINGS_KEY, &serde_json::to_string(self)?)
    }

    /// Apply a partial JSON patch (top-level keys) on top of current values.
    pub fn apply_patch(&mut self, patch: &serde_json::Value) -> crate::Result<()> {
        let serde_json::Value::Object(patch_map) = patch else {
            return Err(crate::NovaError::Other("settings patch must be an object".into()));
        };
        let mut cur = serde_json::to_value(&*self)?;
        if let serde_json::Value::Object(cur_map) = &mut cur {
            for (k, v) in patch_map {
                cur_map.insert(k.clone(), v.clone());
            }
        }
        let patched: Settings = serde_json::from_value(cur)?;
        *self = patched.clamped();
        Ok(())
    }

    /// Clamp numeric fields into their safe ranges.
    pub fn clamped(mut self) -> Self {
        self.max_concurrent_downloads = self.max_concurrent_downloads.clamp(1, 6);
        self.connections_per_download = self.connections_per_download.clamp(1, 8);
        self.fragment_concurrency = self.fragment_concurrency.clamp(1, 16);
        self.accelerator_connections = self.accelerator_connections.clamp(1, 16);
        self.max_speed_kbps = self.max_speed_kbps.min(10_000_000);
        self.retries = self.retries.clamp(0, 30);
        self.font_scale = self.font_scale.clamp(0.85, 1.35);
        if !matches!(
            self.theme.as_str(),
            "dark" | "light" | "system"
        ) {
            self.theme = "dark".into();
        }
        if !matches!(self.language.as_str(), "ar" | "en" | "fr") {
            self.language = "ar".into();
        }
        if !matches!(
            self.preferred_format.as_str(),
            "original" | "mp4" | "mkv" | "webm"
        ) {
            self.preferred_format = "original".into();
        }
        if !matches!(
            self.subtitle_mode.as_str(),
            "none" | "embed" | "file"
        ) {
            self.subtitle_mode = "none".into();
        }
        if !matches!(
            self.duplicate_policy.as_str(),
            "rename" | "overwrite" | "ask" | "skip"
        ) {
            self.duplicate_policy = "rename".into();
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Db;

    fn kv() -> KvStore {
        let db = Db::open_in_memory().unwrap();
        KvStore::new(std::sync::Arc::new(db))
    }

    #[test]
    fn defaults_load_from_empty_store() {
        let s = Settings::load(&kv()).unwrap();
        assert_eq!(s.language, "ar");
        assert_eq!(s.max_concurrent_downloads, 3);
        assert_eq!(s.fragment_concurrency, 16);
        assert!(s.clipboard_monitor);
        assert!(s.auto_analyze && s.prefetch_clipboard && s.use_accelerator);
        assert_eq!(s.connections_per_download, 8);
        assert_eq!(s.accelerator_connections, 16);
    }

    #[test]
    fn old_settings_json_upgrades_with_new_defaults() {
        // A settings blob written by v1.0.x has none of the new keys.
        let kv = kv();
        kv.set(SETTINGS_KEY, r#"{"language": "en", "connectionsPerDownload": 4}"#)
            .unwrap();
        let s = Settings::load(&kv).unwrap();
        assert_eq!(s.language, "en");
        assert_eq!(s.connections_per_download, 4, "user value is preserved");
        assert!(s.use_accelerator && s.auto_analyze);
    }

    #[test]
    fn patch_keeps_other_fields() {
        let kv = kv();
        let mut s = Settings::load(&kv).unwrap();
        s.apply_patch(&serde_json::json!({"language": "fr", "maxConcurrentDownloads": 5}))
            .unwrap();
        assert_eq!(s.language, "fr");
        assert_eq!(s.max_concurrent_downloads, 5);
        assert_eq!(s.theme, "dark", "untouched field keeps its value");
    }

    #[test]
    fn save_load_roundtrip() {
        let kv = kv();
        let mut s = Settings::default();
        s.language = "en".into();
        s.max_speed_kbps = 1024;
        s.save(&kv).unwrap();
        let loaded = Settings::load(&kv).unwrap();
        assert_eq!(loaded, s);
    }

    #[test]
    fn clamping() {
        let kv = kv();
        kv.set(SETTINGS_KEY, r#"{"maxConcurrentDownloads": 99, "theme": "neon", "language": "de"}"#)
            .unwrap();
        let s = Settings::load(&kv).unwrap();
        assert_eq!(s.max_concurrent_downloads, 6);
        assert!((1..=16).contains(&s.accelerator_connections));
        assert_eq!(s.theme, "dark");
        assert_eq!(s.language, "ar");
    }
}
