//! Security helpers: URL validation and extraction.

/// Maximum URL length we accept from user input.
pub const MAX_URL_LEN: usize = 2048;

/// schemes we never accept, even when wrapped inside an otherwise valid URL.
const FORBIDDEN_SCHEME_PREFIXES: &[&str] = &[
    "file:", "javascript:", "data:", "vbscript:", "about:", "blob:", "ms-msdt:", "search-ms:",
];

/// Normalize free-form user input into a single clean http(s) URL.
///
/// * trims whitespace and surrounding quotes / brackets,
/// * extracts the first `http(s)://…` token when the input contains noise,
/// * prepends `https://` when the user typed a bare domain,
/// * rejects every forbidden scheme and over-long or malformed URLs.
pub fn normalize_url(input: &str) -> crate::Result<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(crate::NovaError::InvalidUrl("empty".into()));
    }
    if trimmed.len() > MAX_URL_LEN {
        return Err(crate::NovaError::InvalidUrl("too long".into()));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(crate::NovaError::InvalidUrl("control characters".into()));
    }

    let candidate = extract_url_from_text(trimmed).unwrap_or_else(|| {
        if trimmed.contains("://") {
            // An explicit scheme we could not extract is left as-is so the
            // forbidden-scheme check and the http/https whitelist judge it —
            // never silently re-wrap it into https://.
            trimmed.to_string()
        } else if t_contains_dot_no_space(trimmed) {
            format!("https://{trimmed}")
        } else {
            trimmed.to_string()
        }
    });

    let lower = candidate.to_lowercase();
    for bad in FORBIDDEN_SCHEME_PREFIXES {
        if lower.starts_with(bad) {
            return Err(crate::NovaError::InvalidUrl(format!("forbidden scheme: {bad}")));
        }
    }

    let parsed = reqwest::Url::parse(&candidate)
        .map_err(|e| crate::NovaError::InvalidUrl(format!("{candidate}: {e}")))?;

    match parsed.scheme() {
        "http" | "https" => {}
        other => return Err(crate::NovaError::InvalidUrl(format!("scheme not allowed: {other}"))),
    }

    let host = parsed
        .host_str()
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .ok_or_else(|| crate::NovaError::InvalidUrl("missing host".into()))?;

    if host.len() > 253 {
        return Err(crate::NovaError::InvalidUrl("host too long".into()));
    }

    Ok(parsed.as_str().to_string())
}

/// Heuristic guard for the bare-domain shortcut: a dot, no spaces, no slash.
fn t_contains_dot_no_space(t: &str) -> bool {
    let t = t.trim_start_matches('/');
    t.contains('.') && !t.contains(' ') && !t.contains('\\')
}

/// Find the first plausible `http(s)://…` URL inside arbitrary text
/// (clipboard contents, chat messages, …) and return it normalized-ish.
pub fn extract_url_from_text(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let mut start: Option<usize> = None;
    for scheme in ["http://", "https://"] {
        if let Some(i) = lower.find(scheme) {
            start = Some(match start {
                Some(s) => s.min(i),
                None => i,
            });
        }
    }
    let s = start?;

    // Trim leading junk quotes.
    let bytes = text.as_bytes();
    let mut s = s;
    while s < bytes.len() && matches!(bytes[s], b'\"' | b'\'' | b'<' | b'(' | b'[') {
        s += 1;
    }
    if s >= bytes.len() {
        return None;
    }

    // Find the end: first whitespace or closing bracket.
    let mut e = s;
    while e < bytes.len() {
        let c = bytes[e] as char;
        if c.is_whitespace() || matches!(c, '\"' | '\'' | '>' | ')' | ']' | '}' | '<') {
            break;
        }
        e += 1;
    }
    // Trim trailing punctuation that is almost never part of a URL.
    while e > s && matches!(bytes[e - 1], b'.' | b',' | b';' | b'!' | b'?') {
        e -= 1;
    }
    let raw = &text[s..e];
    if raw.len() > MAX_URL_LEN || raw.chars().any(|c| c.is_control()) {
        return None;
    }
    let url = reqwest::Url::parse(raw).ok()?;
    if url.host_str().is_none() {
        return None;
    }
    Some(raw.to_string())
}

/// Heuristic: does this URL point at a direct media file (not a webpage)?
pub fn is_direct_media_url(url: &str) -> bool {
    let path = reqwest::Url::parse(url)
        .ok()
        .and_then(|u| {
            u.path()
                .rsplit('.')
                .next()
                .map(|ext| ext.to_lowercase())
        })
        .unwrap_or_default();
    matches!(
        path.as_str(),
        "mp4" | "webm" | "mkv" | "mov" | "avi" | "flv" | "mp3" | "m4a" | "aac" | "ogg" | "opus"
            | "wav" | "ts"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_https() {
        let u = normalize_url("  https://www.youtube.com/watch?v=abc123  ").unwrap();
        assert!(u.starts_with("https://www.youtube.com/watch?v=abc123"));
    }

    #[test]
    fn accepts_bare_domain() {
        let u = normalize_url("example.com/video/123").unwrap();
        assert_eq!(u, "https://example.com/video/123");
    }

    #[test]
    fn extracts_from_noisy_text() {
        let u = extract_url_from_text("look: (https://v.site/x.mp4) nice").unwrap();
        assert_eq!(u, "https://v.site/x.mp4");
    }

    #[test]
    fn rejects_forbidden_schemes() {
        for bad in ["file:///C:/Windows/system.ini", "javascript:alert(1)", "data:text/html,x"] {
            assert!(normalize_url(bad).is_err(), "{bad} must be rejected");
        }
    }

    #[test]
    fn rejects_empty_and_garbage() {
        assert!(normalize_url("").is_err());
        assert!(normalize_url("    ").is_err());
        assert!(normalize_url("not a url at all ??").is_err());
    }

    #[test]
    fn rejects_overlong() {
        let long = format!("https://a.com/{}", "x".repeat(3000));
        assert!(normalize_url(&long).is_err());
    }

    #[test]
    fn rejects_control_chars() {
        assert!(normalize_url("https://a.com/\u{0}x").is_err());
    }

    #[test]
    fn direct_media_detection() {
        assert!(is_direct_media_url("https://cdn.site/v/file.MP4"));
        assert!(is_direct_media_url("https://cdn.site/a/song.mp3?token=1"));
        assert!(!is_direct_media_url("https://youtube.com/watch?v=1"));
        assert!(!is_direct_media_url("https://site.com/stream.m3u8"));
    }
}
