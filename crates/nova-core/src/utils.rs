//! Small shared helpers: formatting, ids, time, disk space, retry backoff.

use std::io::Write as _;
use std::path::Path;
use std::time::Duration;

/// Write a small file atomically and durably: bytes go to a sibling temp file,
/// are flushed to disk (`sync_all`) and only then renamed over the target.
/// A power loss therefore leaves either the old complete file or the new
/// complete file — never a half-written one.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> crate::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "state".into());
    let tmp = path.with_file_name(format!(".{name}.tmp-{}", std::process::id()));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.flush()?;
        f.sync_all()?;
    }
    if std::fs::rename(&tmp, path).is_err() {
        // Windows: replace an existing destination if the direct rename failed.
        let _ = std::fs::remove_file(path);
        std::fs::rename(&tmp, path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })?;
    }
    Ok(())
}

/// Human-readable byte size, e.g. `1.5 MB` / `820 B` / `2.3 GB`.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[0])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Human-readable speed, e.g. `1.5 MB/s`.
pub fn format_speed(bytes_per_sec: f64) -> String {
    format!("{}/s", format_bytes(bytes_per_sec as u64))
}

/// `h:mm:ss` ETA, e.g. `1:02:03`; empty string when unknown.
pub fn format_eta(seconds: u64) -> String {
    let h = seconds / 3600;
    let m = (seconds % 3600) / 60;
    let s = seconds % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Media duration `m:ss` or `h:mm:ss`.
pub fn format_duration(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    format_eta(total)
}

/// Current UTC time, RFC 3339.
pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// New random identifier (uuid v4).
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Exponential back-off between retries: 0.5s, 1s, 2s, 4s … capped at 30s.
pub fn backoff_delay(attempt: u32) -> Duration {
    let ms = 500u64.saturating_mul(1u64 << attempt.min(6));
    Duration::from_millis(ms.min(30_000))
}

/// Free disk space (bytes) of the volume containing `path`.
pub fn available_space(path: &Path) -> crate::Result<u64> {
    fs2::available_space(path)
        .map_err(|e| crate::NovaError::Other(format!("available_space: {e}")))
}

/// Scrub URL query-string secrets (signed tokens) before writing an error or
/// engine output into the log file.
pub fn scrub_secrets(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_query = false;
    let mut in_value = false;
    for ch in text.chars() {
        match ch {
            '?' => {
                in_query = true;
                in_value = false;
                out.push(ch);
            }
            '&' | ' ' | '"' | '\'' | '\n' | '\t' if in_query => {
                in_query = ch == '&';
                in_value = false;
                out.push(ch);
            }
            '=' if in_query => {
                in_value = true;
                out.push_str("=…");
            }
            _ if in_value => { /* skip the secret value */ }
            _ => out.push(ch),
        }
    }
    out
}

/// Parse a `SHA2-256SUMS` manifest (yt-dlp release format: `<hash>  <name>`,
/// binary mode marked as `<hash>  *<name>`) and return the lowercase hash for
/// `filename`. Returns `None` when the manifest has no valid entry for it.
pub fn parse_sha256_sums(content: &str, filename: &str) -> Option<String> {
    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let hash = match parts.next() {
            Some(h) => h,
            None => continue,
        };
        let name = match parts.next() {
            Some(n) => n.trim_start_matches('*'),
            None => continue,
        };
        if hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
            && name.eq_ignore_ascii_case(filename)
        {
            return Some(hash.to_lowercase());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_sums_parsing() {
        let a = "a".repeat(64);
        let b = "0123456789abcdef".repeat(4);
        let manifest = format!("# comment line\n{a}  yt-dlp.exe\n{b}  *yt-dlp_arm64.exe\n");
        assert_eq!(parse_sha256_sums(&manifest, "yt-dlp.exe"), Some(a));
        assert_eq!(
            parse_sha256_sums(&manifest, "yt-dlp_arm64.exe"),
            Some(b.to_lowercase())
        );
        assert_eq!(parse_sha256_sums(&manifest, "yt-dlp_linux.zip"), None);
        assert_eq!(parse_sha256_sums("", "yt-dlp.exe"), None);
        // malformed hash (wrong length / non-hex) must never match
        let bad = format!("{}  yt-dlp.exe", "z".repeat(63));
        assert_eq!(parse_sha256_sums(&bad, "yt-dlp.exe"), None);
    }

    #[test]
    fn bytes_formatting() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(820), "820 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(1_572_864), "1.5 MB");
        assert_eq!(format_bytes(2_469_606_195), "2.3 GB");
    }

    #[test]
    fn speed_and_eta() {
        assert_eq!(format_speed(1_572_864.0), "1.5 MB/s");
        assert_eq!(format_eta(59), "0:59");
        assert_eq!(format_eta(61), "1:01");
        assert_eq!(format_eta(3661), "1:01:01");
        assert_eq!(format_duration(185.4), "3:05");
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff_delay(0), Duration::from_millis(500));
        assert_eq!(backoff_delay(1), Duration::from_millis(1000));
        assert_eq!(backoff_delay(10), Duration::from_millis(30_000));
    }

    #[test]
    fn scrubbing_hides_query_values() {
        let raw = "GET https://cdn.site/v.mp4?sig=SECRET&exp=12345 ok";
        let s = scrub_secrets(raw);
        assert!(!s.contains("SECRET"));
        assert!(s.contains("sig=…"));
        assert!(s.contains("https://cdn.site/v.mp4"));
    }
}
