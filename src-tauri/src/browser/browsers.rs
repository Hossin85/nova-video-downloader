//! Browser discovery on Windows and best-effort detection of whether the NOVA
//! capture extension is installed in each browser profile.
//!
//! Everything here is read-only: no browser file is ever modified. Profile
//! files (`Secure Preferences`, `extensions.json`) are parsed as JSON and
//! capped in size; any failure degrades to `unknown` instead of guessing.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The four browsers supported by the browser integration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BrowserKind {
    Chrome,
    Firefox,
    Brave,
    Edge,
}

impl BrowserKind {
    pub const ALL: [BrowserKind; 4] = [
        BrowserKind::Chrome,
        BrowserKind::Firefox,
        BrowserKind::Brave,
        BrowserKind::Edge,
    ];

    pub fn key(self) -> &'static str {
        match self {
            BrowserKind::Chrome => "chrome",
            BrowserKind::Firefox => "firefox",
            BrowserKind::Brave => "brave",
            BrowserKind::Edge => "edge",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "chrome" => Some(BrowserKind::Chrome),
            "firefox" => Some(BrowserKind::Firefox),
            "brave" => Some(BrowserKind::Brave),
            "edge" => Some(BrowserKind::Edge),
            _ => None,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            BrowserKind::Chrome => "Google Chrome",
            BrowserKind::Firefox => "Mozilla Firefox",
            BrowserKind::Brave => "Brave",
            BrowserKind::Edge => "Microsoft Edge",
        }
    }

    pub fn is_chromium(self) -> bool {
        !matches!(self, BrowserKind::Firefox)
    }

    /// HKCU registry key where Chromium browsers look for native messaging
    /// host manifests. Firefox uses a manifest file under `%APPDATA%` instead.
    pub fn registry_key(self) -> Option<&'static str> {
        match self {
            BrowserKind::Chrome => Some(r"Software\Google\Chrome\NativeMessagingHosts\nova_downloader"),
            BrowserKind::Brave => {
                Some(r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\nova_downloader")
            }
            BrowserKind::Edge => {
                Some(r"Software\Microsoft\Edge\NativeMessagingHosts\nova_downloader")
            }
            BrowserKind::Firefox => None,
        }
    }

    fn app_paths_exe(self) -> &'static str {
        match self {
            BrowserKind::Chrome => "chrome.exe",
            BrowserKind::Brave => "brave.exe",
            BrowserKind::Edge => "msedge.exe",
            BrowserKind::Firefox => "firefox.exe",
        }
    }

    /// Standard installation locations for the browser executable.
    pub fn exe_candidates(self) -> Vec<PathBuf> {
        let pf = std::env::var_os("ProgramFiles").map(PathBuf::from);
        let pf86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let mut out: Vec<PathBuf> = Vec::new();
        let mut push = |base: &Option<PathBuf>, rel: &str| {
            if let Some(b) = base {
                out.push(b.join(rel));
            }
        };
        match self {
            BrowserKind::Chrome => {
                push(&pf, r"Google\Chrome\Application\chrome.exe");
                push(&pf86, r"Google\Chrome\Application\chrome.exe");
                push(&local, r"Google\Chrome\Application\chrome.exe");
            }
            BrowserKind::Brave => {
                push(&pf, r"BraveSoftware\Brave-Browser\Application\brave.exe");
                push(&pf86, r"BraveSoftware\Brave-Browser\Application\brave.exe");
                push(&local, r"BraveSoftware\Brave-Browser\Application\brave.exe");
            }
            BrowserKind::Edge => {
                push(&pf86, r"Microsoft\Edge\Application\msedge.exe");
                push(&pf, r"Microsoft\Edge\Application\msedge.exe");
                push(&local, r"Microsoft\Edge\Application\msedge.exe");
            }
            BrowserKind::Firefox => {
                push(&pf, r"Mozilla Firefox\firefox.exe");
                push(&pf86, r"Mozilla Firefox\firefox.exe");
                push(&local, r"Mozilla Firefox\firefox.exe");
            }
        }
        out
    }

    /// Chromium `User Data` directories searched for extension state.
    pub fn user_data_dirs(self) -> Vec<PathBuf> {
        let local = match std::env::var_os("LOCALAPPDATA") {
            Some(v) => PathBuf::from(v),
            None => return Vec::new(),
        };
        match self {
            BrowserKind::Chrome => vec![local.join(r"Google\Chrome\User Data")],
            BrowserKind::Brave => vec![local.join(r"BraveSoftware\Brave-Browser\User Data")],
            BrowserKind::Edge => vec![local.join(r"Microsoft\Edge\User Data")],
            BrowserKind::Firefox => Vec::new(),
        }
    }
}

/// Where a browser executable was found.
#[derive(Debug, Clone, Default)]
pub struct DetectedBrowser {
    pub installed: bool,
    pub exe_path: Option<PathBuf>,
}

/// Detect an installed browser from standard paths and, as a fallback, the
/// `App Paths` registry entries (HKCU then HKLM).
pub fn detect(kind: BrowserKind) -> DetectedBrowser {
    for cand in kind.exe_candidates() {
        if cand.is_file() {
            return DetectedBrowser {
                installed: true,
                exe_path: Some(cand),
            };
        }
    }
    if let Some(p) = app_paths_lookup(kind.app_paths_exe()) {
        if p.is_file() {
            return DetectedBrowser {
                installed: true,
                exe_path: Some(p),
            };
        }
    }
    DetectedBrowser::default()
}

#[cfg(windows)]
fn app_paths_lookup(exe: &str) -> Option<PathBuf> {
    let subkey = format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
    let raw = crate::browser::components::winreg::get_default_hkcu(&subkey)?;
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(trimmed))
}

#[cfg(not(windows))]
fn app_paths_lookup(_exe: &str) -> Option<PathBuf> {
    None
}

/// Best-effort extension presence in a browser's profiles.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionPresence {
    /// `installed` | `disabled` | `not_installed` | `unknown`
    pub state: String,
    pub version: Option<String>,
    pub path: Option<String>,
    pub profile: Option<String>,
}

impl ExtensionPresence {
    fn unknown() -> Self {
        Self {
            state: "unknown".into(),
            version: None,
            path: None,
            profile: None,
        }
    }
    fn not_installed() -> Self {
        Self {
            state: "not_installed".into(),
            version: None,
            path: None,
            profile: None,
        }
    }
}

/// Read a profile JSON file, refusing unreasonably large files.
fn read_capped(path: &Path, max: u64) -> Option<String> {
    let md = std::fs::metadata(path).ok()?;
    if !md.is_file() || md.len() > max {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Inspect Chromium profile folders under the given `User Data` directories.
/// `ext_id` is the deterministic unpacked-extension ID.
pub fn chromium_extension_state_in(roots: &[PathBuf], ext_id: &str) -> ExtensionPresence {
    let mut any_profile = false;
    let mut disabled: Option<ExtensionPresence> = None;
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !(name == "Default" || name.starts_with("Profile ")) {
                continue;
            }
            let profile_dir = entry.path();
            if !profile_dir.is_dir() {
                continue;
            }
            // "Secure Preferences" holds extension settings on modern
            // Chromium; "Preferences" is checked as a fallback.
            for prefs in ["Secure Preferences", "Preferences"] {
                let Some(raw) = read_capped(&profile_dir.join(prefs), 24 * 1024 * 1024) else {
                    continue;
                };
                let Ok(json) = serde_json::from_str::<Value>(&raw) else {
                    continue;
                };
                any_profile = true;
                let Some(ext) = json.pointer(&format!("/extensions/settings/{ext_id}")) else {
                    continue;
                };
                let manifest = ext.get("manifest");
                let version = manifest
                    .and_then(|m| m.get("version"))
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let recorded_path = ext.get("path").and_then(|v| v.as_str()).map(String::from);
                // Unpacked extensions point at a local folder. If that folder
                // was deleted, Chromium will drop the extension on next start.
                if let Some(p) = recorded_path.as_deref() {
                    if !Path::new(p).exists() {
                        continue;
                    }
                }
                let state_num = ext.get("state").and_then(|v| v.as_i64()).unwrap_or(1);
                let disable_reasons = ext.get("disable_reasons").and_then(|v| v.as_i64()).unwrap_or(0);
                let enabled = state_num == 1 && disable_reasons == 0;
                let presence = ExtensionPresence {
                    state: if enabled { "installed".into() } else { "disabled".into() },
                    version,
                    path: recorded_path,
                    profile: Some(name.clone()),
                };
                if enabled {
                    return presence;
                }
                // Remember a disabled copy, but keep looking for an enabled
                // copy in another profile.
                disabled = Some(presence);
                break;
            }
        }
    }
    if let Some(d) = disabled {
        return d;
    }
    if any_profile {
        ExtensionPresence::not_installed()
    } else {
        ExtensionPresence::unknown()
    }
}

/// Inspect Firefox profile folders (`<profile>/extensions.json`) for the
/// add-on ID.
pub fn firefox_extension_state_in(profiles_dir: Option<&Path>, addon_id: &str) -> ExtensionPresence {
    let Some(dir) = profiles_dir else {
        return ExtensionPresence::unknown();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return ExtensionPresence::unknown();
    };
    let mut any_profile = false;
    let mut disabled: Option<ExtensionPresence> = None;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let Some(raw) = read_capped(&p.join("extensions.json"), 24 * 1024 * 1024) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        any_profile = true;
        let Some(addons) = json.get("addons").and_then(|a| a.as_array()) else {
            continue;
        };
        for addon in addons {
            if addon.get("id").and_then(|v| v.as_str()) != Some(addon_id) {
                continue;
            }
            let version = addon.get("version").and_then(|v| v.as_str()).map(String::from);
            let path = addon.get("path").and_then(|v| v.as_str()).map(String::from);
            let active = addon.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
            let user_disabled = addon.get("userDisabled").and_then(|v| v.as_bool()).unwrap_or(false);
            let app_disabled = addon.get("appDisabled").and_then(|v| v.as_bool()).unwrap_or(false);
            let enabled = active && !user_disabled && !app_disabled;
            let presence = ExtensionPresence {
                state: if enabled { "installed".into() } else { "disabled".into() },
                version,
                path,
                profile: entry.file_name().to_string_lossy().into_owned().into(),
            };
            if enabled {
                return presence;
            }
            disabled = Some(presence);
        }
    }
    if let Some(d) = disabled {
        return d;
    }
    if any_profile {
        ExtensionPresence::not_installed()
    } else {
        ExtensionPresence::unknown()
    }
}

/// Detect whether the NOVA capture extension is installed in `kind`'s
/// profiles (best effort).
pub fn extension_presence(kind: BrowserKind) -> ExtensionPresence {
    match kind {
        BrowserKind::Firefox => {
            let dir = std::env::var_os("APPDATA")
                .map(|a| PathBuf::from(a).join(r"Mozilla\Firefox\Profiles"));
            firefox_extension_state_in(dir.as_deref(), crate::browser::components::FIREFOX_EXT_ID)
        }
        _ => chromium_extension_state_in(
            &kind.user_data_dirs(),
            crate::browser::components::CHROMIUM_EXT_ID,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("nova-browsers-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn browser_keys_and_registry_keys() {
        assert_eq!(BrowserKind::parse("Edge"), Some(BrowserKind::Edge));
        assert_eq!(BrowserKind::parse("safari"), None);
        assert!(BrowserKind::Chrome.registry_key().unwrap().contains("Google\\Chrome"));
        assert!(BrowserKind::Brave.registry_key().unwrap().contains("BraveSoftware\\Brave-Browser"));
        assert!(BrowserKind::Edge.registry_key().unwrap().contains("Microsoft\\Edge"));
        assert!(BrowserKind::Firefox.registry_key().is_none());
        assert!(!BrowserKind::Firefox.is_chromium());
        assert_eq!(BrowserKind::ALL.len(), 4);
    }

    #[test]
    fn chromium_profile_detection() {
        let root = tmp("chromium");
        let profile = root.join("Default");
        std::fs::create_dir_all(&profile).unwrap();
        let ext_id = "abcdefghijklmnopabcdefghijklmnop";
        // No preferences yet -> unknown.
        assert_eq!(chromium_extension_state_in(std::slice::from_ref(&root), ext_id).state, "unknown");

        let prefs = serde_json::json!({
            "extensions": {
                "settings": {
                    ext_id: {
                        "state": 1,
                        "path": root.display().to_string(),
                        "manifest": { "version": "1.2.3" }
                    }
                }
            }
        });
        std::fs::write(profile.join("Secure Preferences"), prefs.to_string()).unwrap();
        let p = chromium_extension_state_in(std::slice::from_ref(&root), ext_id);
        assert_eq!(p.state, "installed");
        assert_eq!(p.version.as_deref(), Some("1.2.3"));
        assert_eq!(p.profile.as_deref(), Some("Default"));

        // Disabled copy is reported as disabled, not installed.
        let prefs_disabled = serde_json::json!({
            "extensions": { "settings": { ext_id: { "state": 0, "disable_reasons": 1 } } }
        });
        std::fs::write(profile.join("Secure Preferences"), prefs_disabled.to_string()).unwrap();
        assert_eq!(chromium_extension_state_in(std::slice::from_ref(&root), ext_id).state, "disabled");

        // Another add-on only -> not installed (profile was readable).
        std::fs::write(profile.join("Secure Preferences"), r#"{"extensions":{"settings":{}}}"#).unwrap();
        assert_eq!(chromium_extension_state_in(std::slice::from_ref(&root), ext_id).state, "not_installed");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn firefox_profile_detection() {
        let root = tmp("firefox");
        let profile = root.join("abcd.default-release");
        std::fs::create_dir_all(&profile).unwrap();
        let addon = "nova-downloader@nova.app";
        assert_eq!(firefox_extension_state_in(Some(&root), addon).state, "unknown");
        let ext = serde_json::json!({
            "addons": [
                { "id": "other@x", "version": "1.0", "active": true },
                { "id": addon, "version": "1.0.1", "active": true, "userDisabled": false, "appDisabled": false, "path": "C:\\x\\manifest.json" }
            ]
        });
        std::fs::write(profile.join("extensions.json"), ext.to_string()).unwrap();
        let p = firefox_extension_state_in(Some(&root), addon);
        assert_eq!(p.state, "installed");
        assert_eq!(p.version.as_deref(), Some("1.0.1"));

        let disabled = serde_json::json!({
            "addons": [{ "id": addon, "version": "1.0.1", "active": true, "userDisabled": true }]
        });
        std::fs::write(profile.join("extensions.json"), disabled.to_string()).unwrap();
        assert_eq!(firefox_extension_state_in(Some(&root), addon).state, "disabled");
        let _ = std::fs::remove_dir_all(&root);
    }
}
