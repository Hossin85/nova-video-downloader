//! Browser integration components: prepared extension folders, the native
//! messaging host executable, native messaging manifests and per-user
//! registration (HKCU registry for Chromium browsers, `%APPDATA%` manifest for
//! Firefox).
//!
//! Everything here is additive and lives in the app's own data folder
//! (`data_dir/browser/`) plus the standard per-user native messaging
//! locations. Detection is content-based: the expected bytes of every
//! prepared file are compared with what is on disk, so "repair" can name and
//! fix each broken piece without reinstalling anything.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::browsers::BrowserKind;

/// Native messaging host name registered in browser manifests.
pub const HOST_NAME: &str = "nova_downloader";
/// Deterministic Chromium extension ID (from the `key` in manifest.json).
pub const CHROMIUM_EXT_ID: &str = "bmbodmolnfbgdcpiflnccfladpfpefpj";
/// Firefox add-on ID (`browser_specific_settings.gecko.id`).
pub const FIREFOX_EXT_ID: &str = "nova-downloader@nova.app";
/// Origin Chromium browsers pass to the native host for our extension.
pub const CHROMIUM_ORIGIN: &str = "chrome-extension://bmbodmolnfbgdcpiflnccfladpfpefpj/";

pub const ISSUE_COMPONENTS_MISSING: &str = "components_missing";
pub const ISSUE_COMPONENTS_OUTDATED: &str = "components_outdated";
pub const ISSUE_EXT_FILES_MISSING: &str = "extension_files_missing";
pub const ISSUE_REGISTRY_MISSING: &str = "registry_missing";
pub const ISSUE_REGISTRY_WRONG_PATH: &str = "registry_wrong_path";
pub const ISSUE_MANIFEST_MISSING: &str = "host_manifest_missing";
pub const ISSUE_MANIFEST_WRONG_PATH: &str = "host_manifest_wrong_path";
pub const ISSUE_MANIFEST_WRONG_ID: &str = "host_manifest_wrong_extension_id";
pub const ISSUE_MANIFEST_INVALID: &str = "host_manifest_invalid";

/// Issues that mean the *prepared components* (host exe, extension folder,
/// manifests, registration) are not ready.
pub const COMPONENT_ISSUES: [&str; 9] = [
    ISSUE_COMPONENTS_MISSING,
    ISSUE_COMPONENTS_OUTDATED,
    ISSUE_EXT_FILES_MISSING,
    ISSUE_REGISTRY_MISSING,
    ISSUE_REGISTRY_WRONG_PATH,
    ISSUE_MANIFEST_MISSING,
    ISSUE_MANIFEST_WRONG_PATH,
    ISSUE_MANIFEST_WRONG_ID,
    ISSUE_MANIFEST_INVALID,
];

/// Registration-related issues only (registry / host manifest).
pub const REGISTRATION_ISSUES: [&str; 6] = [
    ISSUE_REGISTRY_MISSING,
    ISSUE_REGISTRY_WRONG_PATH,
    ISSUE_MANIFEST_MISSING,
    ISSUE_MANIFEST_WRONG_PATH,
    ISSUE_MANIFEST_WRONG_ID,
    ISSUE_MANIFEST_INVALID,
];

pub const ISSUE_EXTENSION_NOT_INSTALLED: &str = "extension_not_installed";
pub const ISSUE_EXTENSION_DISABLED: &str = "extension_disabled";
pub const ISSUE_EXTENSION_VERSION_MISMATCH: &str = "extension_version_mismatch";
pub const ISSUE_CONNECTION_FAILED: &str = "connection_failed";
pub const ISSUE_BRIDGE_UNAVAILABLE: &str = "bridge_unavailable";
pub const ISSUE_BROWSER_NOT_INSTALLED: &str = "browser_not_installed";

/// Shared source files copied into every prepared extension folder.
const SHARED_FILES: [&str; 4] = ["background.js", "content.js", "popup.html", "popup.js"];
const ICON_FILES: [&str; 4] = [
    "icons/icon16.png",
    "icons/icon32.png",
    "icons/icon48.png",
    "icons/icon128.png",
];

// ───────────────────────────── registry FFI ─────────────────────────────────

pub mod winreg {
    //! Minimal `advapi32` bindings for the per-user (HKCU) registry. Using the
    //! wide Win32 API directly keeps paths with non-ASCII characters intact
    //! and never flashes a console window.

    #[cfg(windows)]
    mod imp {
        use std::ffi::OsString;
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use std::ptr;

        type Hkey = *mut core::ffi::c_void;
        const HKEY_CURRENT_USER: Hkey = 0x8000_0001usize as Hkey;
        const RRF_RT_REG_SZ: u32 = 0x0000_0002;
        const REG_SZ: u32 = 1;

        #[link(name = "advapi32")]
        extern "system" {
            fn RegGetValueW(
                hkey: Hkey,
                subkey: *const u16,
                value: *const u16,
                flags: u32,
                rtype: *mut u32,
                data: *mut core::ffi::c_void,
                cbdata: *mut u32,
            ) -> i32;
            fn RegSetKeyValueW(
                hkey: Hkey,
                subkey: *const u16,
                value: *const u16,
                rtype: u32,
                data: *const core::ffi::c_void,
                cbdata: u32,
            ) -> i32;
            fn RegDeleteTreeW(hkey: Hkey, subkey: *const u16) -> i32;
        }

        fn wide(s: &str) -> Vec<u16> {
            std::ffi::OsStr::new(s)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        }

        pub fn get_default_hkcu(subkey: &str) -> Option<String> {
            let sub = wide(subkey);
            let mut size: u32 = 0;
            // First call asks for the required buffer size (in bytes).
            let rc = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    sub.as_ptr(),
                    ptr::null(),
                    RRF_RT_REG_SZ,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &mut size,
                )
            };
            if rc != 0 || size == 0 {
                return None;
            }
            let mut buf = vec![0u16; (size as usize + 1) / 2 + 1];
            let mut size2 = (buf.len() * 2) as u32;
            let rc = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    sub.as_ptr(),
                    ptr::null(),
                    RRF_RT_REG_SZ,
                    ptr::null_mut(),
                    buf.as_mut_ptr() as *mut core::ffi::c_void,
                    &mut size2,
                )
            };
            if rc != 0 {
                return None;
            }
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(OsString::from_wide(&buf[..end]).to_string_lossy().into_owned())
        }

        pub fn set_default_hkcu(subkey: &str, data: &str) -> Result<(), String> {
            let sub = wide(subkey);
            let val = wide(data);
            let bytes = (val.len() * 2) as u32;
            let rc = unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    sub.as_ptr(),
                    ptr::null(),
                    REG_SZ,
                    val.as_ptr() as *const core::ffi::c_void,
                    bytes,
                )
            };
            if rc == 0 {
                Ok(())
            } else {
                Err(format!("RegSetKeyValueW failed for HKCU\\{subkey} (error {rc})"))
            }
        }

        pub fn delete_key_hkcu(subkey: &str) -> Result<(), String> {
            let sub = wide(subkey);
            let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, sub.as_ptr()) };
            // 2 = ERROR_FILE_NOT_FOUND -> already absent.
            if rc == 0 || rc == 2 {
                Ok(())
            } else {
                Err(format!("RegDeleteTreeW failed for HKCU\\{subkey} (error {rc})"))
            }
        }
    }

    #[cfg(windows)]
    pub use imp::{delete_key_hkcu, get_default_hkcu, set_default_hkcu};

    #[cfg(not(windows))]
    pub fn get_default_hkcu(_subkey: &str) -> Option<String> {
        None
    }
    #[cfg(not(windows))]
    pub fn set_default_hkcu(subkey: &str, _data: &str) -> Result<(), String> {
        Err(format!("registry writes are only supported on Windows ({subkey})"))
    }
    #[cfg(not(windows))]
    pub fn delete_key_hkcu(_subkey: &str) -> Result<(), String> {
        Ok(())
    }
}

// ───────────────────────────── context & sources ────────────────────────────

/// Where bundled resources live. Captured once at startup so tests can point
/// it at a temporary folder without touching real browser locations.
pub struct ComponentCtx {
    pub browser_dir: PathBuf,
    pub bundled_binaries: Option<PathBuf>,
    pub resource_dir: Option<PathBuf>,
    pub exe_dir: Option<PathBuf>,
    /// Repository root (dev / tests only): `browser-extension/` and
    /// `src-tauri/binaries/nova-native-host.exe` are read from here when the
    /// app runs from `target/debug` without bundled resources.
    pub repo_root: Option<PathBuf>,
    /// `%APPDATA%` (Firefox native messaging manifest location).
    pub appdata: Option<PathBuf>,
    /// Optional registry prefix used by tests to avoid real browser keys.
    pub registry_prefix: Option<String>,
    cache: Mutex<Option<(Instant, Arc<Sources>)>>,
}

/// Bundled source files for the integration.
pub struct Sources {
    pub extension_root: PathBuf,
    pub host_exe: PathBuf,
    pub host_bytes: Vec<u8>,
    pub host_sha256: String,
    /// Versioned file name for the prepared host executable. Versioned names
    /// avoid "file in use" errors when a browser still runs an older host
    /// while an app update installs a new one.
    pub versioned_name: String,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    let out = h.finalize();
    let mut s = String::with_capacity(out.len() * 2);
    for b in out {
        use std::fmt::Write as _;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

impl ComponentCtx {
    /// Production context built from the resolved app paths.
    pub fn from_paths(paths: &crate::paths::AppPaths, resource_dir: Option<PathBuf>) -> Self {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .map(Path::to_path_buf);
        Self {
            browser_dir: paths.browser_dir.clone(),
            bundled_binaries: paths.bundled_binaries.clone(),
            resource_dir,
            exe_dir,
            repo_root,
            appdata: std::env::var_os("APPDATA").map(PathBuf::from),
            registry_prefix: None,
            cache: Mutex::new(None),
        }
    }

    /// Isolated context for unit tests.
    pub fn for_tests(
        browser_dir: PathBuf,
        repo_root: Option<PathBuf>,
        appdata: Option<PathBuf>,
    ) -> Self {
        Self {
            browser_dir,
            bundled_binaries: None,
            resource_dir: None,
            exe_dir: None,
            repo_root,
            appdata,
            registry_prefix: None,
            cache: Mutex::new(None),
        }
    }

    /// Locate and cache the bundled sources (host exe + extension files).
    pub fn sources(&self) -> Result<Arc<Sources>, String> {
        {
            let guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((at, src)) = guard.as_ref() {
                if at.elapsed() < Duration::from_secs(2) {
                    return Ok(src.clone());
                }
            }
        }
        let src = Arc::new(locate_sources(self)?);
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some((Instant::now(), src.clone()));
        Ok(src)
    }

    pub fn invalidate(&self) {
        *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Registry key (with the test prefix, if any) for a Chromium browser.
    pub fn registry_key(&self, kind: BrowserKind) -> Option<String> {
        kind.registry_key().map(|k| match &self.registry_prefix {
            Some(p) => format!("{p}{k}"),
            None => k.to_string(),
        })
    }

    pub fn host_dir(&self) -> PathBuf {
        self.browser_dir.join("native-host")
    }

    pub fn host_config_path(&self) -> PathBuf {
        self.host_dir().join("host-config.json")
    }

    pub fn manifests_dir(&self) -> PathBuf {
        self.browser_dir.join("manifests")
    }

    pub fn manifest_file(&self, kind: BrowserKind) -> PathBuf {
        self.manifests_dir()
            .join(format!("{HOST_NAME}.{}.json", kind.key()))
    }

    pub fn extension_dir(&self, kind: BrowserKind) -> PathBuf {
        self.browser_dir.join("extensions").join(kind.key())
    }

    pub fn firefox_system_manifest(&self) -> Option<PathBuf> {
        self.appdata
            .as_ref()
            .map(|a| a.join(r"Mozilla\NativeMessagingHosts").join(format!("{HOST_NAME}.json")))
    }

    pub fn bridge_file(&self) -> PathBuf {
        self.browser_dir.join("bridge.json")
    }

    pub fn log_file(&self) -> PathBuf {
        self.browser_dir.join("native-host.log")
    }

    /// Name of the native host log used in tests / docs.
    pub fn host_log_file(&self) -> PathBuf {
        self.log_file()
    }
}

fn extension_root_ok(root: &Path) -> bool {
    root.join("shared").is_dir()
        && root.join("chromium").join("manifest.json").is_file()
        && root.join("firefox").join("manifest.json").is_file()
}

fn locate_sources(ctx: &ComponentCtx) -> Result<Sources, String> {
    // 1. Extension sources.
    let mut ext_candidates: Vec<PathBuf> = Vec::new();
    if let Some(res) = &ctx.resource_dir {
        ext_candidates.push(res.join("browser-extension"));
        ext_candidates.push(res.join("resources").join("browser-extension"));
    }
    if let Some(exe) = &ctx.exe_dir {
        ext_candidates.push(exe.join("browser-extension"));
        ext_candidates.push(exe.join("resources").join("browser-extension"));
    }
    if let Some(repo) = &ctx.repo_root {
        ext_candidates.push(repo.join("browser-extension"));
    }
    let extension_root = ext_candidates
        .into_iter()
        .find(|p| extension_root_ok(p))
        .ok_or_else(|| "browser-extension source files not found".to_string())?;

    // 2. Native messaging host executable.
    let host_name = format!("nova-native-host{}", std::env::consts::EXE_SUFFIX);
    let mut host_candidates: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("NOVA_NATIVE_HOST_EXE") {
        if !p.trim().is_empty() {
            host_candidates.push(PathBuf::from(p));
        }
    }
    if let Some(b) = &ctx.bundled_binaries {
        host_candidates.push(b.join(&host_name));
    }
    if let Some(res) = &ctx.resource_dir {
        host_candidates.push(res.join("binaries").join(&host_name));
    }
    if let Some(exe) = &ctx.exe_dir {
        host_candidates.push(exe.join(&host_name));
    }
    if let Some(repo) = &ctx.repo_root {
        host_candidates.push(repo.join("target").join("debug").join(&host_name));
        host_candidates.push(repo.join("target").join("release").join(&host_name));
        host_candidates.push(repo.join("src-tauri").join("binaries").join(&host_name));
    }
    let host_exe = host_candidates
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| {
            format!("native messaging host executable not found ({host_name}); reinstall NOVA or rebuild the native host")
        })?;
    let host_bytes = std::fs::read(&host_exe)
        .map_err(|e| format!("read {}: {e}", host_exe.display()))?;
    if host_bytes.is_empty() {
        return Err(format!("native messaging host executable is empty: {}", host_exe.display()));
    }
    let host_sha256 = sha256_hex(&host_bytes);
    let app_version = env!("CARGO_PKG_VERSION");
    let versioned_name = format!(
        "nova-native-host-{}-{}{}",
        app_version,
        &host_sha256[..8],
        std::env::consts::EXE_SUFFIX
    );

    Ok(Sources {
        extension_root,
        host_exe,
        host_bytes,
        host_sha256,
        versioned_name,
    })
}

// ───────────────────────────── expected content ─────────────────────────────

pub fn chromium_host_manifest_bytes(host_exe: &Path) -> Vec<u8> {
    let v = json!({
        "name": HOST_NAME,
        "description": "NOVA Video Downloader - download capture native messaging host",
        "path": host_exe.display().to_string(),
        "type": "stdio",
        "allowed_origins": [CHROMIUM_ORIGIN],
    });
    let mut out = serde_json::to_vec_pretty(&v).unwrap_or_default();
    out.push(b'\n');
    out
}

pub fn firefox_host_manifest_bytes(host_exe: &Path) -> Vec<u8> {
    let v = json!({
        "name": HOST_NAME,
        "description": "NOVA Video Downloader - download capture native messaging host",
        "path": host_exe.display().to_string(),
        "type": "stdio",
        "allowed_extensions": [FIREFOX_EXT_ID],
    });
    let mut out = serde_json::to_vec_pretty(&v).unwrap_or_default();
    out.push(b'\n');
    out
}

/// `host-config.json` written next to the host executable. The native host
/// reads it to find the app's bridge descriptor and its log file, so it does
/// not depend on guessing the app's data directory.
pub fn host_config_bytes(ctx: &ComponentCtx) -> Vec<u8> {
    let v = json!({
        "bridgeFile": ctx.bridge_file().display().to_string(),
        "logFile": ctx.log_file().display().to_string(),
    });
    let mut out = serde_json::to_vec_pretty(&v).unwrap_or_default();
    out.push(b'\n');
    out
}

/// Files every prepared extension folder must contain, with their exact bytes.
pub fn expected_extension_files(
    sources: &Sources,
    kind: BrowserKind,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let shared = sources.extension_root.join("shared");
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    let read = |rel: &str| -> Result<Vec<u8>, String> {
        let p = shared.join(rel);
        std::fs::read(&p).map_err(|e| format!("missing extension source file {}: {e}", p.display()))
    };
    for f in SHARED_FILES {
        out.push((f.to_string(), read(f)?));
    }
    for f in ICON_FILES {
        out.push((f.to_string(), read(f)?));
    }
    let manifest_src = if kind == BrowserKind::Firefox { "firefox" } else { "chromium" };
    let manifest_path = sources.extension_root.join(manifest_src).join("manifest.json");
    let manifest_bytes = std::fs::read(&manifest_path)
        .map_err(|e| format!("missing extension manifest {}: {e}", manifest_path.display()))?;
    // Sanity: the manifest must be valid JSON.
    serde_json::from_slice::<Value>(&manifest_bytes)
        .map_err(|e| format!("invalid extension manifest {}: {e}", manifest_path.display()))?;
    out.push(("manifest.json".to_string(), manifest_bytes));
    // Per-browser identity marker used by the background script (Firefox loads
    // it via manifest background.scripts, Chromium via importScripts).
    out.push((
        "browser-target.js".to_string(),
        format!("globalThis.NOVA_TARGET_BROWSER = \"{}\";\n", kind.key()).into_bytes(),
    ));
    Ok(out)
}

/// Version declared in the bundled extension manifest for this browser.
pub fn bundled_extension_version(ctx: &ComponentCtx, kind: BrowserKind) -> Option<String> {
    let sources = ctx.sources().ok()?;
    let manifest_src = if kind == BrowserKind::Firefox { "firefox" } else { "chromium" };
    let raw = std::fs::read(sources.extension_root.join(manifest_src).join("manifest.json")).ok()?;
    let v: Value = serde_json::from_slice(&raw).ok()?;
    v.get("version").and_then(|x| x.as_str()).map(String::from)
}

/// Optional store URLs. A file `browser-extension/store.json` (for example
/// `{"chrome":"https://chromewebstore.google.com/detail/..."}`) enables the
/// "open store page" behaviour once the extension is published. Until then
/// the install button opens the prepared extension folder instead.
pub fn store_url(ctx: &ComponentCtx, kind: BrowserKind) -> Option<String> {
    let sources = ctx.sources().ok()?;
    let raw = std::fs::read_to_string(sources.extension_root.join("store.json")).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    let url = v.get(kind.key()).and_then(|x| x.as_str())?.trim().to_string();
    if url.starts_with("https://") {
        Some(url)
    } else {
        None
    }
}

// ───────────────────────────── inspection ───────────────────────────────────

/// Local (file/registry) problems for one browser.
#[derive(Debug, Default, Clone)]
pub struct LocalIssues {
    /// Shared host executable / config issues.
    pub host: Vec<String>,
    /// Prepared extension folder issues.
    pub ext: Vec<String>,
    /// Host manifest / registry registration issues.
    pub registration: Vec<String>,
}

impl LocalIssues {
    pub fn all(&self) -> Vec<String> {
        let mut out = Vec::new();
        for code in self.host.iter().chain(self.ext.iter()).chain(self.registration.iter()) {
            if !out.contains(code) {
                out.push(code.clone());
            }
        }
        out
    }

    /// True when every issue is one this module can fix automatically.
    pub fn has_component_issues(&self) -> bool {
        self.all().iter().any(|c| COMPONENT_ISSUES.contains(&c.as_str()))
    }

    pub fn is_registration_ready(&self) -> bool {
        !self
            .all()
            .iter()
            .any(|c| REGISTRATION_ISSUES.contains(&c.as_str()))
    }
}

fn push_unique(v: &mut Vec<String>, code: &str) {
    if !v.iter().any(|x| x == code) {
        v.push(code.to_string());
    }
}

/// Windows paths compare case-insensitively and tolerate slash direction.
pub fn path_eq(a: &str, b: &Path) -> bool {
    let na = a.trim().trim_matches('"').replace('/', "\\").to_ascii_lowercase();
    let nb = b.display().to_string().replace('/', "\\").to_ascii_lowercase();
    na == nb
}

/// Read `path` from a host manifest and report semantic problems.
fn inspect_manifest(path: &Path, expected_host: &Path, kind: BrowserKind, out: &mut Vec<String>) {
    let raw = match std::fs::read_to_string(path) {
        Ok(r) => r,
        Err(_) => {
            push_unique(out, ISSUE_MANIFEST_MISSING);
            return;
        }
    };
    let v: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => {
            push_unique(out, ISSUE_MANIFEST_INVALID);
            return;
        }
    };
    let mut invalid = false;
    if v.get("name").and_then(|x| x.as_str()) != Some(HOST_NAME) {
        invalid = true;
    }
    if v.get("type").and_then(|x| x.as_str()) != Some("stdio") {
        invalid = true;
    }
    match v.get("path").and_then(|x| x.as_str()) {
        Some(p) if path_eq(p, expected_host) => {}
        _ => push_unique(out, ISSUE_MANIFEST_WRONG_PATH),
    }
    if kind.is_chromium() {
        let ok = v
            .get("allowed_origins")
            .and_then(|x| x.as_array())
            .map(|arr| arr.iter().any(|x| x.as_str() == Some(CHROMIUM_ORIGIN)))
            .unwrap_or(false);
        if !ok {
            push_unique(out, ISSUE_MANIFEST_WRONG_ID);
        }
    } else {
        let ok = v
            .get("allowed_extensions")
            .and_then(|x| x.as_array())
            .map(|arr| arr.iter().any(|x| x.as_str() == Some(FIREFOX_EXT_ID)))
            .unwrap_or(false);
        if !ok {
            push_unique(out, ISSUE_MANIFEST_WRONG_ID);
        }
    }
    if invalid {
        push_unique(out, ISSUE_MANIFEST_INVALID);
    }
}

/// Compare the prepared files, manifests and registration with the expected
/// bundled content. Read-only and side-effect free.
pub fn inspect_local(ctx: &ComponentCtx, kind: BrowserKind) -> LocalIssues {
    let mut out = LocalIssues::default();
    let sources = match ctx.sources() {
        Ok(s) => s,
        Err(_) => {
            out.host.push(ISSUE_COMPONENTS_MISSING.into());
            out.ext.push(ISSUE_EXT_FILES_MISSING.into());
            return out;
        }
    };

    // Host executable + config.
    let host_dest = ctx.host_dir().join(&sources.versioned_name);
    match std::fs::read(&host_dest) {
        Ok(b) if b == sources.host_bytes => {}
        Ok(_) => push_unique(&mut out.host, ISSUE_COMPONENTS_OUTDATED),
        Err(_) => push_unique(&mut out.host, ISSUE_COMPONENTS_MISSING),
    }
    let cfg = host_config_bytes(ctx);
    match std::fs::read(ctx.host_config_path()) {
        Ok(b) if b == cfg => {}
        Ok(_) => push_unique(&mut out.host, ISSUE_COMPONENTS_OUTDATED),
        Err(_) => push_unique(&mut out.host, ISSUE_COMPONENTS_MISSING),
    }

    // Prepared extension folder.
    match expected_extension_files(&sources, kind) {
        Ok(files) => {
            let dir = ctx.extension_dir(kind);
            for (rel, bytes) in files {
                match std::fs::read(dir.join(&rel)) {
                    Ok(b) if b == bytes => {}
                    Ok(_) => push_unique(&mut out.ext, ISSUE_COMPONENTS_OUTDATED),
                    Err(_) => push_unique(&mut out.ext, ISSUE_EXT_FILES_MISSING),
                }
            }
        }
        Err(_) => push_unique(&mut out.ext, ISSUE_EXT_FILES_MISSING),
    }

    // Registration: Chromium = prepared manifest + HKCU registry value;
    // Firefox = manifest under %APPDATA%\Mozilla\NativeMessagingHosts.
    if kind.is_chromium() {
        let prepared = ctx.manifest_file(kind);
        if let Some(key) = ctx.registry_key(kind) {
            match winreg::get_default_hkcu(&key) {
                None => push_unique(&mut out.registration, ISSUE_REGISTRY_MISSING),
                Some(v) if !path_eq(&v, &prepared) => {
                    push_unique(&mut out.registration, ISSUE_REGISTRY_WRONG_PATH)
                }
                _ => {}
            }
        }
        inspect_manifest(&prepared, &host_dest, kind, &mut out.registration);
    } else if let Some(sys) = ctx.firefox_system_manifest() {
        inspect_manifest(&sys, &host_dest, kind, &mut out.registration);
    } else {
        push_unique(&mut out.registration, ISSUE_MANIFEST_MISSING);
    }
    out
}

// ───────────────────────────── sync / repair ────────────────────────────────

fn map_io(what: &str, p: &Path, e: impl std::fmt::Display) -> String {
    format!("{what} {}: {e}", p.display())
}

fn write_if_differs(path: &Path, bytes: &[u8]) -> Result<bool, String> {
    if let Ok(existing) = std::fs::read(path) {
        if existing == bytes {
            return Ok(false);
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| map_io("create folder", parent, e))?;
    }
    nova_core::utils::atomic_write(path, bytes).map_err(|e| map_io("write", path, e))?;
    Ok(true)
}

/// Materialize the native messaging host executable and its config. Returns
/// whether anything was written.
pub fn sync_host(ctx: &ComponentCtx) -> Result<(Arc<Sources>, bool), String> {
    let sources = ctx.sources()?;
    let host_dir = ctx.host_dir();
    std::fs::create_dir_all(&host_dir).map_err(|e| map_io("create folder", &host_dir, e))?;
    let mut changed = false;
    let dest = host_dir.join(&sources.versioned_name);
    let up_to_date = std::fs::read(&dest).ok().as_deref() == Some(sources.host_bytes.as_slice());
    if !up_to_date {
        nova_core::utils::atomic_write(&dest, &sources.host_bytes)
            .map_err(|e| map_io("write", &dest, e))?;
        changed = true;
    }
    let cfg = host_config_bytes(ctx);
    if write_if_differs(&ctx.host_config_path(), &cfg)? {
        changed = true;
    }
    // Best-effort cleanup of host executables from older app versions. Files
    // still in use by a running browser are skipped.
    if let Ok(entries) = std::fs::read_dir(&host_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("nova-native-host")
                && name.ends_with(std::env::consts::EXE_SUFFIX)
                && name != sources.versioned_name
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    Ok((sources, changed))
}

/// Materialize one prepared extension folder. Returns whether anything was
/// written.
pub fn sync_extension(
    ctx: &ComponentCtx,
    sources: &Sources,
    kind: BrowserKind,
    reinstall: bool,
) -> Result<bool, String> {
    let dir = ctx.extension_dir(kind);
    let mut changed = false;
    if reinstall && dir.exists() {
        let _ = std::fs::remove_dir_all(&dir);
        changed = true;
    }
    std::fs::create_dir_all(&dir).map_err(|e| map_io("create folder", &dir, e))?;
    for (rel, bytes) in expected_extension_files(sources, kind)? {
        if write_if_differs(&dir.join(&rel), &bytes)? {
            changed = true;
        }
    }
    Ok(changed)
}

/// Materialize the native messaging manifest for `kind` and register it with
/// the browser (HKCU registry value for Chromium browsers, `%APPDATA%`
/// manifest for Firefox). Returns whether anything changed.
pub fn sync_registration(
    ctx: &ComponentCtx,
    sources: &Sources,
    kind: BrowserKind,
) -> Result<bool, String> {
    let host_exe = ctx.host_dir().join(&sources.versioned_name);
    let mut changed = false;
    if kind.is_chromium() {
        let manifest_bytes = chromium_host_manifest_bytes(&host_exe);
        let prepared = ctx.manifest_file(kind);
        if write_if_differs(&prepared, &manifest_bytes)? {
            changed = true;
        }
        let Some(key) = ctx.registry_key(kind) else {
            return Err(format!("no registry key for {}", kind.key()));
        };
        let desired = prepared.display().to_string();
        let current = winreg::get_default_hkcu(&key);
        if current.as_deref() != Some(desired.as_str()) {
            winreg::set_default_hkcu(&key, &desired)?;
            changed = true;
        }
    } else {
        let manifest_bytes = firefox_host_manifest_bytes(&host_exe);
        // Keep a prepared copy for reference and for the uninstall scripts.
        if write_if_differs(&ctx.manifest_file(kind), &manifest_bytes)? {
            changed = true;
        }
        let Some(sys) = ctx.firefox_system_manifest() else {
            return Err("APPDATA is not available; cannot register the Firefox native messaging host".into());
        };
        if write_if_differs(&sys, &manifest_bytes)? {
            changed = true;
        }
    }
    Ok(changed)
}

/// Remove the registration (registry key / system manifest) and prepared
/// manifest for one browser. Returns whether anything was removed.
pub fn remove_registration(ctx: &ComponentCtx, kind: BrowserKind) -> Result<bool, String> {
    let mut changed = false;
    if kind.is_chromium() {
        if let Some(key) = ctx.registry_key(kind) {
            if winreg::get_default_hkcu(&key).is_some() {
                winreg::delete_key_hkcu(&key)?;
                changed = true;
            }
        }
    } else if let Some(sys) = ctx.firefox_system_manifest() {
        if sys.exists() {
            std::fs::remove_file(&sys).map_err(|e| map_io("remove", &sys, e))?;
            changed = true;
        }
    }
    let prepared = ctx.manifest_file(kind);
    if prepared.exists() {
        let _ = std::fs::remove_file(&prepared);
        changed = true;
    }
    Ok(changed)
}

/// Remove the prepared extension folder for one browser.
pub fn remove_extension(ctx: &ComponentCtx, kind: BrowserKind) -> bool {
    let dir = ctx.extension_dir(kind);
    if dir.exists() {
        let _ = std::fs::remove_dir_all(&dir);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _root: PathBuf,
        ctx: ComponentCtx,
        repo: PathBuf,
    }

    fn fixture(name: &str) -> Fixture {
        let root = std::env::temp_dir().join(format!("nova-components-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        let shared = repo.join("browser-extension").join("shared");
        std::fs::create_dir_all(shared.join("icons")).unwrap();
        std::fs::write(shared.join("background.js"), b"// bg").unwrap();
        std::fs::write(shared.join("content.js"), b"// content").unwrap();
        std::fs::write(shared.join("popup.html"), b"<html></html>").unwrap();
        std::fs::write(shared.join("popup.js"), b"// popup").unwrap();
        for icon in ICON_FILES {
            std::fs::write(shared.join(icon), [0x89u8, b'P', b'N', b'G']).unwrap();
        }
        let chromium = repo.join("browser-extension").join("chromium");
        let firefox = repo.join("browser-extension").join("firefox");
        std::fs::create_dir_all(&chromium).unwrap();
        std::fs::create_dir_all(&firefox).unwrap();
        std::fs::write(
            chromium.join("manifest.json"),
            br#"{"manifest_version":3,"name":"NOVA","version":"1.0.1"}"#,
        )
        .unwrap();
        std::fs::write(
            firefox.join("manifest.json"),
            br#"{"manifest_version":2,"name":"NOVA","version":"1.0.1"}"#,
        )
        .unwrap();
        let host = repo.join("src-tauri").join("binaries").join(format!(
            "nova-native-host{}",
            std::env::consts::EXE_SUFFIX
        ));
        std::fs::create_dir_all(host.parent().unwrap()).unwrap();
        std::fs::write(&host, b"MZ-fake-native-host-binary").unwrap();

        let browser_dir = root.join("data").join("browser");
        std::fs::create_dir_all(&browser_dir).unwrap();
        let appdata = root.join("appdata");
        std::fs::create_dir_all(&appdata).unwrap();

        let mut ctx = ComponentCtx::for_tests(browser_dir, Some(repo.clone()), Some(appdata));
        let prefix = format!("Software\\NOVATest-{}-{name}\\", std::process::id());
        ctx.registry_prefix = Some(prefix.clone());
        Fixture { _root: root, ctx, repo }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            for kind in BrowserKind::ALL {
                let _ = remove_registration(&self.ctx, kind);
            }
            if let Some(prefix) = &self.ctx.registry_prefix {
                let _ = winreg::delete_key_hkcu(prefix.trim_end_matches('\\'));
            }
        }
    }

    #[test]
    fn manifest_payloads_are_valid_and_reference_expected_ids() {
        let host = Path::new(r"C:\Users\Test\AppData\Roaming\com.nova.videodownloader\browser\native-host\nova-native-host-1.0.1-abcd.exe");
        let cm: Value = serde_json::from_slice(&chromium_host_manifest_bytes(host)).unwrap();
        assert_eq!(cm["name"], HOST_NAME);
        assert_eq!(cm["type"], "stdio");
        assert_eq!(cm["path"], host.display().to_string());
        assert_eq!(cm["allowed_origins"][0], CHROMIUM_ORIGIN);
        assert!(cm.get("allowed_extensions").is_none());

        let fm: Value = serde_json::from_slice(&firefox_host_manifest_bytes(host)).unwrap();
        assert_eq!(fm["allowed_extensions"][0], FIREFOX_EXT_ID);
        assert!(fm.get("allowed_origins").is_none());
    }

    #[test]
    fn sync_inspect_repair_cycle() {
        let fx = fixture("cycle");
        let ctx = &fx.ctx;
        let (sources, changed) = sync_host(ctx).unwrap();
        assert!(changed);
        assert!(ctx.host_dir().join(&sources.versioned_name).is_file());
        // Host config points at the bridge file.
        let cfg: Value = serde_json::from_slice(&std::fs::read(ctx.host_config_path()).unwrap()).unwrap();
        assert_eq!(cfg["bridgeFile"], ctx.bridge_file().display().to_string());

        for kind in BrowserKind::ALL {
            assert!(sync_extension(ctx, &sources, kind, false).unwrap());
            assert!(sync_registration(ctx, &sources, kind).unwrap());
            let issues = inspect_local(ctx, kind);
            assert!(!issues.has_component_issues(), "unexpected issues for {kind:?}: {:?}", issues.all());
            // The prepared folder contains the per-browser marker.
            let target = std::fs::read_to_string(ctx.extension_dir(kind).join("browser-target.js")).unwrap();
            assert!(target.contains(kind.key()));
        }
        // Registration points at the prepared manifests.
        let chrome_key = ctx.registry_key(BrowserKind::Chrome).unwrap();
        assert_eq!(
            winreg::get_default_hkcu(&chrome_key).as_deref(),
            Some(ctx.manifest_file(BrowserKind::Chrome).display().to_string().as_str())
        );
        let ff_manifest = ctx.firefox_system_manifest().unwrap();
        assert!(ff_manifest.is_file());
        let ff: Value = serde_json::from_slice(&std::fs::read(&ff_manifest).unwrap()).unwrap();
        assert_eq!(ff["allowed_extensions"][0], FIREFOX_EXT_ID);

        // Nothing to fix on a second pass.
        let (_, changed) = sync_host(ctx).unwrap();
        assert!(!changed);
        assert!(!sync_extension(ctx, &sources, BrowserKind::Chrome, false).unwrap());
        assert!(!sync_registration(ctx, &sources, BrowserKind::Chrome).unwrap());

        // 1. Wrong host path in a manifest is detected and repaired.
        let prepared = ctx.manifest_file(BrowserKind::Brave);
        let mut m: Value = serde_json::from_slice(&std::fs::read(&prepared).unwrap()).unwrap();
        m["path"] = json!(r"C:\Wrong\place\nova-native-host.exe");
        std::fs::write(&prepared, serde_json::to_vec(&m).unwrap()).unwrap();
        let issues = inspect_local(ctx, BrowserKind::Brave);
        assert!(issues.all().contains(&ISSUE_MANIFEST_WRONG_PATH.to_string()));
        assert!(sync_registration(ctx, &sources, BrowserKind::Brave).unwrap());
        assert!(!inspect_local(ctx, BrowserKind::Brave).has_component_issues());

        // 2. Missing registry value is detected and repaired.
        let edge_key = ctx.registry_key(BrowserKind::Edge).unwrap();
        winreg::delete_key_hkcu(&edge_key).unwrap();
        let issues = inspect_local(ctx, BrowserKind::Edge);
        assert!(issues.all().contains(&ISSUE_REGISTRY_MISSING.to_string()));
        assert!(sync_registration(ctx, &sources, BrowserKind::Edge).unwrap());
        assert!(!inspect_local(ctx, BrowserKind::Edge).has_component_issues());

        // 3. Extension ID mismatch in Firefox manifest is detected and repaired.
        let ff_sys = ctx.firefox_system_manifest().unwrap();
        let mut m: Value = serde_json::from_slice(&std::fs::read(&ff_sys).unwrap()).unwrap();
        m["allowed_extensions"] = json!(["someone-else@evil.example"]);
        std::fs::write(&ff_sys, serde_json::to_vec(&m).unwrap()).unwrap();
        let issues = inspect_local(ctx, BrowserKind::Firefox);
        assert!(issues.all().contains(&ISSUE_MANIFEST_WRONG_ID.to_string()));
        assert!(sync_registration(ctx, &sources, BrowserKind::Firefox).unwrap());
        assert!(!inspect_local(ctx, BrowserKind::Firefox).has_component_issues());

        // 4. Deleted extension file is detected and restored.
        std::fs::remove_file(ctx.extension_dir(BrowserKind::Chrome).join("background.js")).unwrap();
        let issues = inspect_local(ctx, BrowserKind::Chrome);
        assert!(issues.all().contains(&ISSUE_EXT_FILES_MISSING.to_string()));
        assert!(sync_extension(ctx, &sources, BrowserKind::Chrome, false).unwrap());
        assert!(!inspect_local(ctx, BrowserKind::Chrome).has_component_issues());

        // 5. Corrupted host executable is detected and replaced.
        std::fs::write(ctx.host_dir().join(&sources.versioned_name), b"corrupt").unwrap();
        let issues = inspect_local(ctx, BrowserKind::Chrome);
        assert!(issues.all().contains(&ISSUE_COMPONENTS_OUTDATED.to_string()));
        assert!(sync_host(ctx).unwrap().1);
        assert!(!inspect_local(ctx, BrowserKind::Chrome).has_component_issues());

        // 6. Re-registering after all of that still works (idempotent).
        for kind in BrowserKind::ALL {
            sync_extension(ctx, &sources, kind, true).unwrap();
            sync_registration(ctx, &sources, kind).unwrap();
            assert!(!inspect_local(ctx, kind).has_component_issues());
        }
    }

    #[test]
    fn firefox_manifest_is_missing_when_appdata_is_unset() {
        let fx = fixture("noappdata");
        let mut ctx = ComponentCtx::for_tests(fx.ctx.browser_dir.clone(), Some(fx.repo.clone()), None);
        ctx.registry_prefix = Some(format!("Software\\NOVATest-{}-noappdata\\", std::process::id()));
        let (sources, _) = sync_host(&ctx).unwrap();
        sync_extension(&ctx, &sources, BrowserKind::Firefox, false).unwrap();
        let err = sync_registration(&ctx, &sources, BrowserKind::Firefox).unwrap_err();
        assert!(err.contains("APPDATA"));
        assert!(inspect_local(&ctx, BrowserKind::Firefox)
            .all()
            .contains(&ISSUE_MANIFEST_MISSING.to_string()));
    }

    #[cfg(windows)]
    #[test]
    fn registry_bindings_roundtrip_unicode() {
        let key = format!(r"Software\NOVATest-{}\reg\sub", std::process::id());
        let value = r"C:\Users\مستخدم\AppData\Roaming\com.nova.videodownloader\browser\manifests\nova_downloader.chrome.json";
        assert_eq!(winreg::get_default_hkcu(&key), None);
        winreg::set_default_hkcu(&key, value).unwrap();
        assert_eq!(winreg::get_default_hkcu(&key).as_deref(), Some(value));
        winreg::delete_key_hkcu(&key).unwrap();
        assert_eq!(winreg::get_default_hkcu(&key), None);
        let _ = winreg::delete_key_hkcu(&format!(r"Software\NOVATest-{}\reg", std::process::id()));
    }
}
