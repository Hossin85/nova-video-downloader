//! Engine (yt-dlp / ffmpeg / ffprobe) discovery, version probing and
//! in-app updating.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Serialize;

use crate::paths::AppPaths;
use crate::system::NoWindow;
use nova_core::settings::Settings;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineInfo {
    pub name: String,
    pub display_name: String,
    pub available: bool,
    pub version: Option<String>,
    pub path: Option<String>,
    pub source: Option<String>,
}

/// Locate an engine binary. Order:
/// 1. explicit settings override
/// 2. the writable per-user engines folder (in-app updates)
/// 3. the bundled `binaries/` folder next to the EXE
/// 4. the system `PATH`
pub fn find_engine(settings: &Settings, paths: &AppPaths, name: &str) -> Option<PathBuf> {
    let exe_name = |n: &str| {
        if cfg!(windows) {
            format!("{n}.exe")
        } else {
            n.to_string()
        }
    };

    let overrides: Option<&Option<String>> = match name {
        "yt-dlp" => Some(&settings.ytdlp_path),
        "ffmpeg" => Some(&settings.ffmpeg_path),
        _ => None,
    };
    if let Some(Some(p)) = overrides {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }

    let file_name = exe_name(name);

    let engines_dir = paths.engines_dir.join(&file_name);
    if engines_dir.is_file() {
        return Some(engines_dir);
    }

    if let Some(bundled) = &paths.bundled_binaries {
        let p = bundled.join(&file_name);
        if p.is_file() {
            return Some(p);
        }
    }

    // PATH lookup (portable & non-Windows friendly).
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join(&file_name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Locate the bundled QuickJS runtime (`qjs`) that yt-dlp uses to solve
/// YouTube's JavaScript challenges. Without it YouTube downloads are throttled.
pub fn find_js_runtime(settings: &Settings, paths: &AppPaths) -> Option<PathBuf> {
    find_engine(settings, paths, "qjs")
}

/// Locate the optional aria2c accelerator (bundled by `fetch_engines.ps1`).
/// Returns `None` when the user turned the accelerator off or the binary is
/// not installed — downloads then use yt-dlp's built-in downloader.
pub fn find_accelerator(settings: &Settings, paths: &AppPaths) -> Option<PathBuf> {
    if !settings.use_accelerator {
        return None;
    }
    find_engine(settings, paths, "aria2c")
}

/// Ask an engine for its version string (first relevant line).
pub async fn engine_version(engine: &Path, name: &str) -> Option<String> {
    use tokio::process::Command;

    let args: Vec<&str> = match name {
        "ffmpeg" | "ffprobe" => vec!["-version"],
        "aria2c" => vec!["--version"],
        _ => vec!["--version"],
    };
    let out = Command::new(engine)
        .args(&args)
        .no_window()
        .stdin(Stdio::null())
        .output()
        .await
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next()?.trim().to_string();
    if line.is_empty() {
        None
    } else {
        Some(nova_core::utils::scrub_secrets(&line))
    }
}

/// Info for all three engines at once.
pub async fn engines_info(settings: &Settings, paths: &AppPaths) -> Vec<EngineInfo> {
    let mut out = Vec::new();
    for (name, display) in [
        ("yt-dlp", "yt-dlp"),
        ("ffmpeg", "FFmpeg"),
        ("ffprobe", "FFprobe"),
        ("aria2c", "aria2c (accelerator)"),
    ] {
        let path = find_engine(settings, paths, name);
        let version = match &path {
            Some(p) => engine_version(p, name).await,
            None => None,
        };
        out.push(EngineInfo {
            name: name.to_string(),
            display_name: display.to_string(),
            available: path.is_some(),
            version,
            path: path.map(|p| p.display().to_string()),
            source: None,
        });
    }
    out
}

/// Result of an in-app engine update.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineUpdateResult {
    pub name: String,
    pub ok: bool,
    pub message: String,
    pub version: Option<String>,
}

/// Update yt-dlp: run its self-updater when present, otherwise download the
/// official latest `yt-dlp.exe` (Unlicense / public domain) into the
/// writable engines folder.
pub async fn update_ytdlp(settings: &Settings, paths: &AppPaths) -> EngineUpdateResult {
    let name = "yt-dlp".to_string();
    if !cfg!(windows) {
        return EngineUpdateResult {
            name,
            ok: false,
            message: "engine update is only implemented for Windows builds".into(),
            version: None,
        };
    }
    let dest = paths.engines_dir.join("yt-dlp.exe");
    let url = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe";

    match download_to_file(url, &dest).await {
        Ok(size) => {
            if size < 5 * 1024 * 1024 {
                let _ = std::fs::remove_file(&dest);
                return EngineUpdateResult {
                    name,
                    ok: false,
                    message: format!("downloaded file looks invalid ({size} bytes)"),
                    version: None,
                };
            }
            // Verify SHA-256 against the official SHA2-256SUMS manifest of
            // the same release. A mismatch deletes the file immediately.
            let message = match verify_ytdlp_checksum(&dest).await {
                Checksum::Matched => "yt-dlp updated successfully (SHA-256 verified)".to_string(),
                Checksum::Mismatch { expected } => {
                    let _ = std::fs::remove_file(&dest);
                    return EngineUpdateResult {
                        name,
                        ok: false,
                        message: format!(
                            "SHA-256 mismatch — the downloaded file was deleted (expected {expected})"
                        ),
                        version: None,
                    };
                }
                Checksum::Unavailable => {
                    tracing::warn!("yt-dlp SHA2-256SUMS unavailable — size sanity check only");
                    "yt-dlp updated (checksum manifest unavailable — verified by size only)"
                        .to_string()
                }
            };
            let version = engine_version(&dest, "yt-dlp").await;
            EngineUpdateResult { name, ok: true, message, version }
        }
        Err(e) => EngineUpdateResult {
            name,
            ok: false,
            message: format!("download failed: {}", nova_core::utils::scrub_secrets(&e.to_string())),
            version: None,
        },
    }
}

/// Outcome of the yt-dlp checksum verification.
enum Checksum {
    Matched,
    Mismatch { expected: String },
    Unavailable,
}

/// Verify a downloaded `yt-dlp.exe` against the official `SHA2-256SUMS`
/// manifest published in the same release.
async fn verify_ytdlp_checksum(file: &std::path::Path) -> Checksum {
    let client = match reqwest::Client::builder()
        .user_agent("NOVA-Video-Downloader/1.0")
        .connect_timeout(std::time::Duration::from_secs(30))
        .build()
    {
        Ok(c) => c,
        Err(_) => return Checksum::Unavailable,
    };
    let Ok(resp) = client
        .get("https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS")
        .send()
        .await
    else {
        return Checksum::Unavailable;
    };
    if !resp.status().is_success() {
        return Checksum::Unavailable;
    }
    let Ok(body) = resp.text().await else {
        return Checksum::Unavailable;
    };
    let Some(expected) = nova_core::utils::parse_sha256_sums(&body, "yt-dlp.exe") else {
        return Checksum::Unavailable;
    };
    let actual = match file_sha256(file) {
        Ok(h) => h,
        Err(_) => return Checksum::Mismatch { expected },
    };
    if actual == expected {
        Checksum::Matched
    } else {
        Checksum::Mismatch { expected }
    }
}

/// SHA-256 digest of a file, streamed in 1 MiB chunks.
fn file_sha256(path: &std::path::Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Update FFmpeg by downloading the official BtbN win64 build (GPL) and
/// extracting `ffmpeg.exe` + `ffprobe.exe`. See THIRD_PARTY_LICENSES.md.
pub async fn update_ffmpeg(settings: &Settings, paths: &AppPaths) -> EngineUpdateResult {
    let name = "ffmpeg".to_string();
    if !cfg!(windows) {
        return EngineUpdateResult {
            name,
            ok: false,
            message: "engine update is only implemented for Windows builds".into(),
            version: None,
        };
    }
    let url =
        "https://github.com/BtbN/FFmpeg-Builds/releases/latest/download/ffmpeg-master-latest-win64-gpl.zip";
    let zip_path = paths.engines_dir.join("ffmpeg-latest.zip");

    match download_to_file(url, &zip_path).await {
        Ok(size) => {
            if size < 10 * 1024 * 1024 {
                let _ = std::fs::remove_file(&zip_path);
                return EngineUpdateResult {
                    name,
                    ok: false,
                    message: format!("downloaded archive looks invalid ({size} bytes)"),
                    version: None,
                };
            }
            match extract_two(&zip_path, &paths.engines_dir, "ffmpeg.exe", "ffprobe.exe") {
                Ok(()) => {
                    let _ = std::fs::remove_file(&zip_path);
                    let version =
                        engine_version(&paths.engines_dir.join("ffmpeg.exe"), "ffmpeg").await;
                    EngineUpdateResult {
                        name,
                        ok: true,
                        message: "FFmpeg updated successfully".into(),
                        version,
                    }
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&zip_path);
                    EngineUpdateResult { name, ok: false, message: e, version: None }
                }
            }
        }
        Err(e) => EngineUpdateResult {
            name,
            ok: false,
            message: format!("download failed: {}", nova_core::utils::scrub_secrets(&e.to_string())),
            version: None,
        },
    }
}

async fn download_to_file(url: &str, dest: &Path) -> Result<u64, String> {
    let client = reqwest::Client::builder()
        .user_agent("NOVA-Video-Downloader/1.0")
        .connect_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let mut file = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut stream = resp.bytes_stream();
    use futures_util::StreamExt;
    use std::io::Write;
    let mut total = 0u64;
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| e.to_string())?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        total += bytes.len() as u64;
    }
    file.flush().map_err(|e| e.to_string())?;
    Ok(total)
}

fn extract_two(zip_path: &Path, dest_dir: &Path, a: &str, b: &str) -> Result<(), String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    for target in [a, b] {
        let mut found = false;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
            let full_name = entry.name().map(|n| n.to_string()).unwrap_or_default();
            let name = full_name.rsplit('/').next().unwrap_or("").to_string();
            if name.eq_ignore_ascii_case(target) {
                let out_path = dest_dir.join(target);
                let mut out = std::fs::File::create(&out_path).map_err(|e| e.to_string())?;
                std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
                found = true;
                break;
            }
        }
        if !found {
            return Err(format!("{target} not found inside the archive"));
        }
    }
    Ok(())
}
