//! Browser integration service.
//!
//! Owns the loopback bridge and orchestrates the four browser integrations:
//! automatic first-run setup, per-browser install/repair, full reinstall,
//! health checks, extension update checks and opening the right folders or
//! store pages.

pub mod bridge;
pub mod browsers;
pub mod components;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::paths::AppPaths;

pub use bridge::{Bridge, CaptureRequest, CaptureView, ClaimedCapture};
pub use browsers::{BrowserKind, ExtensionPresence};

use components::{
    ISSUE_BRIDGE_UNAVAILABLE, ISSUE_BROWSER_NOT_INSTALLED, ISSUE_COMPONENTS_MISSING,
    ISSUE_CONNECTION_FAILED, ISSUE_EXTENSION_DISABLED, ISSUE_EXTENSION_NOT_INSTALLED,
    ISSUE_EXTENSION_VERSION_MISMATCH,
};

const MARKER_FILE: &str = ".initialized";
const REPORT_FILE: &str = "setup-report.json";

// ───────────────────────────── public types ─────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserIntegrationStatus {
    pub browser: String,
    pub name: String,
    pub installed: bool,
    pub exe_path: Option<String>,
    pub connected: bool,
    pub last_seen_secs: Option<u64>,
    pub extension: ExtensionPresence,
    /// Version reported by the connected extension (heartbeat).
    pub connected_version: Option<String>,
    /// Version shipped in the app's bundled extension files.
    pub bundled_version: Option<String>,
    /// Host executable, extension folder, manifests and registration are all
    /// present and match what this app version ships.
    pub components_ready: bool,
    /// Registry value / native messaging manifest is in place.
    pub host_registered: bool,
    pub host_manifest_path: Option<String>,
    pub extension_dir: String,
    pub extension_id: String,
    pub store_url: Option<String>,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserSetupReport {
    pub browser: String,
    pub ok: bool,
    pub message: Option<String>,
    /// Issue codes fixed by this operation.
    pub fixed: Vec<String>,
    /// Issue codes still present afterwards (some need a user action, e.g.
    /// loading the extension in the browser).
    pub remaining: Vec<String>,
    pub status: BrowserIntegrationStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupAllResult {
    pub mode: String,
    pub reports: Vec<BrowserSetupReport>,
    pub at: String,
    pub all_ok: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserUpdateItem {
    pub browser: String,
    pub bundled_version: Option<String>,
    pub installed_version: Option<String>,
    pub update_available: bool,
    pub connected: bool,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserUpdateReport {
    pub bundled_version: Option<String>,
    pub components_updated: bool,
    pub items: Vec<BrowserUpdateItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserOpenResult {
    /// `store` when a published store page was opened, `folder` otherwise.
    pub mode: String,
    pub url: Option<String>,
    pub folder: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupMode {
    Install,
    Repair,
    Reinstall,
}

impl SetupMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "install" => Some(SetupMode::Install),
            "repair" => Some(SetupMode::Repair),
            "reinstall" => Some(SetupMode::Reinstall),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            SetupMode::Install => "install",
            SetupMode::Repair => "repair",
            SetupMode::Reinstall => "reinstall",
        }
    }
}

// ───────────────────────────── service ──────────────────────────────────────

pub struct BrowserService {
    app: tauri::AppHandle,
    ctx: components::ComponentCtx,
    bridge: Arc<Bridge>,
    /// Serializes mutating operations (setup / repair / reinstall / remove).
    work: Mutex<()>,
    /// Most recent setup result (auto-setup at startup or a manual action),
    /// also persisted to `browser/setup-report.json`.
    last_setup: Mutex<Option<SetupAllResult>>,
}

fn push_unique(v: &mut Vec<String>, code: &str) {
    if !v.iter().any(|x| x == code) {
        v.push(code.to_string());
    }
}

impl BrowserService {
    /// Create the service, start the loopback bridge and run the automatic
    /// first-run / post-update setup when needed.
    pub fn new(app: tauri::AppHandle, paths: Arc<AppPaths>) -> Result<Arc<Self>, String> {
        let resource_dir = app.path().resource_dir().ok();
        let ctx = components::ComponentCtx::from_paths(&paths, resource_dir);
        let bridge = Bridge::start(app.clone(), &ctx)?;
        let service = Arc::new(Self {
            app,
            ctx,
            bridge,
            work: Mutex::new(()),
            last_setup: Mutex::new(None),
        });

        if let Some(prev) = service.load_last_setup() {
            *service.last_setup.lock().unwrap_or_else(|e| e.into_inner()) = Some(prev);
        }

        // First install or app update: materialize the extension files + host,
        // register the native messaging host per browser and remember the
        // version so subsequent starts stay fast. If the version matches but
        // the shared components were deleted, self-heal as well.
        let marker = service.marker_value();
        let version = env!("CARGO_PKG_VERSION").to_string();
        let need_setup = marker.as_deref() != Some(version.as_str())
            || components::inspect_local(&service.ctx, BrowserKind::Chrome).has_component_issues();
        if need_setup {
            let mode = if marker.is_none() { SetupMode::Install } else { SetupMode::Repair };
            let result = service.run_setup(&BrowserKind::ALL, mode, true);
            let summary: Vec<String> = result
                .reports
                .iter()
                .map(|r| format!("{}={}", r.browser, if r.ok { "ok" } else { "failed" }))
                .collect();
            if marker.is_none() {
                tracing::info!("browser integration auto-setup: {}", summary.join(", "));
            } else {
                tracing::info!("browser integration refreshed for app version {version}: {}", summary.join(", "));
            }
        }
        Ok(service)
    }

    pub fn bridge(&self) -> &Arc<Bridge> {
        &self.bridge
    }

    fn marker_path(&self) -> PathBuf {
        self.ctx.browser_dir.join(MARKER_FILE)
    }

    fn report_path(&self) -> PathBuf {
        self.ctx.browser_dir.join(REPORT_FILE)
    }

    fn marker_value(&self) -> Option<String> {
        std::fs::read_to_string(self.marker_path())
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    fn load_last_setup(&self) -> Option<SetupAllResult> {
        let raw = std::fs::read_to_string(self.report_path()).ok()?;
        serde_json::from_str::<SetupAllResult>(&raw).ok()
    }

    fn persist_setup(&self, result: &SetupAllResult) {
        if let Ok(bytes) = serde_json::to_vec_pretty(result) {
            let _ = nova_core::utils::atomic_write(&self.report_path(), &bytes);
        }
        *self.last_setup.lock().unwrap_or_else(|e| e.into_inner()) = Some(result.clone());
    }

    pub fn last_setup(&self) -> Option<SetupAllResult> {
        self.last_setup.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    // ── status ─────────────────────────────────────────────────────────────

    fn status_for(&self, kind: BrowserKind) -> BrowserIntegrationStatus {
        let detected = browsers::detect(kind);
        let presence = browsers::extension_presence(kind);
        let local = components::inspect_local(&self.ctx, kind);
        let hb = self.bridge.heartbeat(kind.key());
        let connected = hb.as_ref().map(|h| h.fresh).unwrap_or(false);
        let bundled_version = components::bundled_extension_version(&self.ctx, kind);
        let connected_version = hb.as_ref().and_then(|h| h.version.clone());

        let mut issues = local.all();
        if !detected.installed {
            push_unique(&mut issues, ISSUE_BROWSER_NOT_INSTALLED);
        }
        if !self.bridge.is_running() {
            push_unique(&mut issues, ISSUE_BRIDGE_UNAVAILABLE);
        }
        match presence.state.as_str() {
            "disabled" => {
                if !connected {
                    push_unique(&mut issues, ISSUE_EXTENSION_DISABLED);
                }
            }
            "not_installed" => {
                if detected.installed && !connected {
                    push_unique(&mut issues, ISSUE_EXTENSION_NOT_INSTALLED);
                }
            }
            "installed" => {
                if !connected {
                    push_unique(&mut issues, ISSUE_CONNECTION_FAILED);
                }
            }
            _ => {}
        }
        // A live heartbeat proves the extension is installed and enabled in
        // this browser, even when profile inspection cannot see it.
        if connected {
            issues.retain(|c| {
                c != ISSUE_EXTENSION_NOT_INSTALLED && c != ISSUE_EXTENSION_DISABLED && c != ISSUE_CONNECTION_FAILED
            });
        }
        let effective_version = connected_version.as_deref().or(presence.version.as_deref());
        if let (Some(iv), Some(bv)) = (effective_version, bundled_version.as_deref()) {
            if iv != bv {
                push_unique(&mut issues, ISSUE_EXTENSION_VERSION_MISMATCH);
            }
        }

        let components_ready = !issues
            .iter()
            .any(|c| components::COMPONENT_ISSUES.contains(&c.as_str()));
        let host_registered = !issues
            .iter()
            .any(|c| components::REGISTRATION_ISSUES.contains(&c.as_str()));

        let host_manifest_path = if kind.is_chromium() {
            Some(self.ctx.manifest_file(kind))
        } else {
            self.ctx.firefox_system_manifest()
        }
        .map(|p| p.display().to_string());

        BrowserIntegrationStatus {
            browser: kind.key().to_string(),
            name: kind.display_name().to_string(),
            installed: detected.installed,
            exe_path: detected.exe_path.map(|p| p.display().to_string()),
            connected,
            last_seen_secs: hb.as_ref().map(|h| h.last_seen_secs),
            extension: presence,
            connected_version,
            bundled_version,
            components_ready,
            host_registered,
            host_manifest_path,
            extension_dir: self.ctx.extension_dir(kind).display().to_string(),
            extension_id: if kind.is_chromium() {
                components::CHROMIUM_EXT_ID.to_string()
            } else {
                components::FIREFOX_EXT_ID.to_string()
            },
            store_url: components::store_url(&self.ctx, kind),
            issues,
        }
    }

    pub fn statuses(&self) -> Vec<BrowserIntegrationStatus> {
        BrowserKind::ALL.iter().map(|k| self.status_for(*k)).collect()
    }

    pub fn status(&self, kind: BrowserKind) -> BrowserIntegrationStatus {
        self.status_for(kind)
    }

    // ── setup / repair / reinstall ─────────────────────────────────────────

    /// Core setup routine. `update_marker` is true for automatic startup
    /// setup; manual actions merge their reports into the persisted summary.
    fn run_setup(&self, kinds: &[BrowserKind], mode: SetupMode, update_marker: bool) -> SetupAllResult {
        let _guard = self.work.lock().unwrap_or_else(|e| e.into_inner());
        let pre: Vec<Vec<String>> = kinds
            .iter()
            .map(|k| components::inspect_local(&self.ctx, *k).all())
            .collect();

        let host_res = components::sync_host(&self.ctx);
        let mut reports: Vec<BrowserSetupReport> = Vec::new();

        match &host_res {
            Err(err) => {
                for kind in kinds.iter() {
                    let status = self.status_for(*kind);
                    reports.push(BrowserSetupReport {
                        browser: kind.key().to_string(),
                        ok: false,
                        message: Some(err.clone()),
                        fixed: Vec::new(),
                        remaining: status.issues.clone(),
                        status,
                    });
                }
            }
            Ok((sources, _host_changed)) => {
                for (idx, kind) in kinds.iter().enumerate() {
                    let mut err: Option<String> = None;
                    if mode == SetupMode::Reinstall {
                        // Best-effort removal first so a full reinstall really
                        // recreates registration and extension files.
                        if let Err(e) = components::remove_registration(&self.ctx, *kind) {
                            tracing::warn!("browser reinstall: remove registration {}: {e}", kind.key());
                        }
                    }
                    if err.is_none() {
                        if let Err(e) = components::sync_extension(&self.ctx, sources, *kind, mode == SetupMode::Reinstall) {
                            err = Some(e);
                        }
                    }
                    if err.is_none() {
                        if let Err(e) = components::sync_registration(&self.ctx, sources, *kind) {
                            err = Some(e);
                        }
                    }
                    let post_local = components::inspect_local(&self.ctx, *kind).all();
                    let fixed: Vec<String> = pre[idx]
                        .iter()
                        .filter(|c| !post_local.contains(c))
                        .cloned()
                        .collect();
                    let status = self.status_for(*kind);
                    reports.push(BrowserSetupReport {
                        browser: kind.key().to_string(),
                        ok: err.is_none(),
                        message: err,
                        fixed,
                        remaining: status.issues.clone(),
                        status,
                    });
                }
            }
        }

        let result = SetupAllResult {
            mode: mode.key().to_string(),
            all_ok: reports.iter().all(|r| r.ok),
            reports,
            at: nova_core::utils::now_iso(),
        };

        if update_marker {
            let host_ok = host_res.is_ok();
            let all_reports_ok = result.all_ok;
            if host_ok && all_reports_ok {
                let _ = std::fs::write(self.marker_path(), env!("CARGO_PKG_VERSION"));
            }
            self.persist_setup(&result);
        } else {
            // Merge per-browser reports into the persisted summary.
            let mut merged = self
                .last_setup
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .unwrap_or_else(|| SetupAllResult {
                    mode: mode.key().to_string(),
                    reports: Vec::new(),
                    at: nova_core::utils::now_iso(),
                    all_ok: true,
                });
            merged.mode = mode.key().to_string();
            merged.at = result.at.clone();
            for r in &result.reports {
                if let Some(slot) = merged.reports.iter_mut().find(|x| x.browser == r.browser) {
                    *slot = r.clone();
                } else {
                    merged.reports.push(r.clone());
                }
            }
            merged.reports.sort_by_key(|r| {
                BrowserKind::ALL
                    .iter()
                    .position(|k| k.key() == r.browser)
                    .unwrap_or(usize::MAX)
            });
            merged.all_ok = merged.reports.iter().all(|r| r.ok);
            self.persist_setup(&merged);
        }
        result
    }

    /// Install or repair the integration for one browser. Returns the report
    /// for that browser.
    pub fn setup_one(&self, kind: BrowserKind, mode: SetupMode) -> BrowserSetupReport {
        let mut result = self.run_setup(&[kind], mode, false);
        result
            .reports
            .pop()
            .unwrap_or_else(|| BrowserSetupReport {
                browser: kind.key().to_string(),
                ok: false,
                message: Some("internal error: empty setup report".into()),
                fixed: Vec::new(),
                remaining: self.status_for(kind).issues,
                status: self.status_for(kind),
            })
    }

    /// Install / repair / reinstall components for all four browsers, with an
    /// independent report per browser.
    pub fn setup_all(&self, mode: SetupMode) -> SetupAllResult {
        self.run_setup(&BrowserKind::ALL, mode, false)
    }

    /// Remove the prepared extension files and registration for one browser.
    /// The shared native host is kept because other browsers may use it.
    pub fn remove_browser(&self, kind: BrowserKind) -> BrowserSetupReport {
        let _guard = self.work.lock().unwrap_or_else(|e| e.into_inner());
        let pre = components::inspect_local(&self.ctx, kind).all();
        let mut err: Option<String> = None;
        if let Err(e) = components::remove_registration(&self.ctx, kind) {
            err = Some(e);
        }
        components::remove_extension(&self.ctx, kind);
        let post = components::inspect_local(&self.ctx, kind).all();
        let fixed: Vec<String> = pre.iter().filter(|c| !post.contains(c)).cloned().collect();
        let status = self.status_for(kind);
        let report = BrowserSetupReport {
            browser: kind.key().to_string(),
            ok: err.is_none(),
            message: err,
            fixed,
            remaining: status.issues.clone(),
            status,
        };
        // Persist the merged summary so the UI reflects the removal.
        let mut merged = self
            .last_setup
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_else(|| SetupAllResult {
                mode: "remove".into(),
                reports: Vec::new(),
                at: nova_core::utils::now_iso(),
                all_ok: true,
            });
        merged.mode = "remove".into();
        merged.at = nova_core::utils::now_iso();
        if let Some(slot) = merged.reports.iter_mut().find(|x| x.browser == report.browser) {
            *slot = report.clone();
        } else {
            merged.reports.push(report.clone());
        }
        merged.reports.sort_by_key(|r| {
            BrowserKind::ALL
                .iter()
                .position(|k| k.key() == r.browser)
                .unwrap_or(usize::MAX)
        });
        merged.all_ok = merged.reports.iter().all(|r| r.ok);
        self.persist_setup(&merged);
        report
    }

    /// Re-sync the prepared components with the ones bundled in this app
    /// version and report which browsers need their extension reloaded.
    pub fn check_updates(&self) -> BrowserUpdateReport {
        let result = self.run_setup(&BrowserKind::ALL, SetupMode::Repair, false);
        let components_updated = result.reports.iter().any(|r| !r.fixed.is_empty());
        let items = BrowserKind::ALL
            .iter()
            .map(|kind| {
                let st = self.status_for(*kind);
                let installed = st
                    .connected_version
                    .clone()
                    .or_else(|| st.extension.version.clone());
                let update_available = match (&installed, &st.bundled_version) {
                    (Some(i), Some(b)) => i != b,
                    _ => false,
                };
                BrowserUpdateItem {
                    browser: kind.key().to_string(),
                    bundled_version: st.bundled_version.clone(),
                    installed_version: installed,
                    update_available,
                    connected: st.connected,
                    issues: st.issues.clone(),
                }
            })
            .collect();
        let bundled_version = components::bundled_extension_version(&self.ctx, BrowserKind::Chrome);
        BrowserUpdateReport {
            bundled_version,
            components_updated,
            items,
        }
    }

    // ── opening folders / store pages ──────────────────────────────────────

    pub fn extension_dir(&self, kind: BrowserKind) -> PathBuf {
        self.ctx.extension_dir(kind)
    }

    pub fn host_dir(&self) -> PathBuf {
        self.ctx.host_dir()
    }

    /// Folder that holds the effective native messaging manifest for `kind`
    /// (prepared manifests folder for Chromium, `%APPDATA%\Mozilla\...` for
    /// Firefox).
    pub fn manifest_dir(&self, kind: BrowserKind) -> PathBuf {
        if kind.is_chromium() {
            self.ctx.manifests_dir()
        } else {
            self.ctx
                .firefox_system_manifest()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                .unwrap_or_else(|| self.ctx.manifests_dir())
        }
    }

    /// Ensure the prepared extension folder for `kind` exists (useful right
    /// after the user deleted it) and return its path.
    pub fn ensure_extension_dir(&self, kind: BrowserKind) -> Result<PathBuf, String> {
        let dir = self.ctx.extension_dir(kind);
        let local = components::inspect_local(&self.ctx, kind);
        if !local.ext.is_empty() {
            let _guard = self.work.lock().unwrap_or_else(|e| e.into_inner());
            if let Ok((sources, _)) = components::sync_host(&self.ctx) {
                let _ = components::sync_extension(&self.ctx, &sources, kind, false);
            }
        }
        Ok(dir)
    }

    /// Open the prepared extension folder (or the native host folder) in the
    /// system file manager. Returns the opened path.
    pub fn open_folder(&self, kind: BrowserKind, which: &str) -> Result<String, String> {
        use tauri_plugin_opener::OpenerExt;
        let path = match which {
            "host" => {
                let p = self.ctx.host_dir();
                let _ = std::fs::create_dir_all(&p);
                p
            }
            "manifest" => {
                if kind.is_chromium() {
                    self.ctx.manifests_dir()
                } else {
                    self.ctx
                        .firefox_system_manifest()
                        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                        .unwrap_or_else(|| self.ctx.manifests_dir())
                }
            }
            _ => self.ensure_extension_dir(kind)?,
        };
        let target = path.display().to_string();
        self.app
            .opener()
            .open_path(target.clone(), None::<&str>)
            .map_err(|e| format!("cannot open folder {target}: {e}"))?;
        Ok(target)
    }

    /// The "install / open store" button: opens the published store page when
    /// one is configured, otherwise opens the prepared extension folder (and
    /// returns which mode was used so the UI can show the exact steps).
    pub fn open_store_or_folder(&self, kind: BrowserKind) -> Result<BrowserOpenResult, String> {
        use tauri_plugin_opener::OpenerExt;
        if let Some(url) = components::store_url(&self.ctx, kind) {
            self.app
                .opener()
                .open_url(url.clone(), None::<&str>)
                .map_err(|e| format!("cannot open store page {url}: {e}"))?;
            return Ok(BrowserOpenResult {
                mode: "store".into(),
                url: Some(url),
                folder: None,
            });
        }
        let dir = self.ensure_extension_dir(kind)?;
        let target = dir.display().to_string();
        self.app
            .opener()
            .open_path(target.clone(), None::<&str>)
            .map_err(|e| format!("cannot open folder {target}: {e}"))?;
        Ok(BrowserOpenResult {
            mode: "folder".into(),
            url: None,
            folder: Some(target),
        })
    }
}

/// Whether the given issue code is one the UI should present as "needs a
/// manual step in the browser" rather than a broken installation.
pub fn is_manual_step_issue(code: &str) -> bool {
    matches!(
        code,
        ISSUE_EXTENSION_NOT_INSTALLED
            | ISSUE_EXTENSION_DISABLED
            | ISSUE_CONNECTION_FAILED
            | ISSUE_EXTENSION_VERSION_MISMATCH
            | ISSUE_BROWSER_NOT_INSTALLED
            | ISSUE_COMPONENTS_MISSING
    )
}
