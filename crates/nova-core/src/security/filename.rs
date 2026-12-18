//! Windows-safe filename handling and path confinement.

use std::path::{Component, Path, PathBuf};

use crate::Result;

/// Maximum length of a single filename component we generate
/// (well below the 255-char NTFS limit, leaving room for quality tags).
const MAX_NAME_LEN: usize = 150;

/// Characters illegal in Windows filenames.
const ILLEGAL: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// Unicode bidi control characters that can visually spoof filenames.
const BIDI: &[char] = &[
    '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{200E}', '\u{200F}',
    '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
];

/// Reserved Windows device names (case-insensitive, optionally with extension).
const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Sanitize one path component (a filename or a folder name) so it is safe on
/// Windows, keeps Arabic / any unicode text, and cannot be used to traverse
/// paths or spoof directionality.
pub fn sanitize_component(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if ILLEGAL.contains(&c) || BIDI.contains(&c) || (c as u32) < 0x20 {
            out.push('_');
        } else {
            out.push(c);
        }
    }
    // Collapse runs of underscores produced by repeated illegal chars.
    while out.contains("__") {
        out = out.replace("__", "_");
    }
    // No leading/trailing dots or spaces (Windows strips/repurposes them).
    let mut out = out.trim().trim_matches('.').trim().to_string();

    // Defensive: neutralize any remaining internal ".." fragment so a single
    // component can never even resemble a traversal sequence.
    if out.contains("..") {
        while out.contains("__") || out.contains("..") {
            out = out.replace("__", "_").replace("..", "_");
        }
        out = out.trim().trim_matches('.').trim().to_string();
    }

    // Reserved device names.
    let stem = out.split('.').next().unwrap_or("").to_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        return format!("file_{out}");
    }

    // Length cap, on a char boundary.
    if out.chars().count() > MAX_NAME_LEN {
        let cut: String = out.chars().take(MAX_NAME_LEN).collect();
        return cut.trim().trim_matches('.').trim().to_string();
    }
    out
}

/// Build the final download filename: `<sanitized title>_<quality>.<ext>`.
pub fn build_download_filename(
    title: &str,
    quality_label: &str,
    ext: &str,
) -> crate::Result<String> {
    let title = sanitize_component(title);
    if title.is_empty() {
        return Err(crate::NovaError::EmptyFilename(title));
    }
    let ext = sanitize_component(ext).to_lowercase();
    let ext = ext.split('.').last().unwrap_or("mp4").to_string();
    let ext = if ext.chars().all(|c| c.is_ascii_alphanumeric()) && !ext.is_empty() {
        ext
    } else {
        "mp4".to_string()
    };
    let q = sanitize_component(quality_label);
    Ok(if q.is_empty() {
        format!("{title}.{ext}")
    } else {
        format!("{title}_{q}.{ext}")
    })
}

/// If `path` already exists, return a variant with ` (2)`, ` (3)`, … inserted
/// before the extension; otherwise return it unchanged.
pub fn ensure_unique(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    let ext = path
        .extension()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let parent = path.parent().unwrap_or(Path::new("."));
    for n in 2..10_000u32 {
        let candidate = if ext.is_empty() {
            parent.join(format!("{stem} ({n})"))
        } else {
            parent.join(format!("{stem} ({n}).{ext}"))
        };
        if !candidate.exists() {
            return candidate;
        }
    }
    path.to_path_buf()
}

/// Verify that `candidate` stays inside `dir` (defense against path traversal).
pub fn ensure_inside(dir: &Path, candidate: &Path) -> Result<()> {
    let dir_parts: Vec<Component> = dir
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    let cand_parts: Vec<Component> = candidate
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();

    let reject = || {
        Err(crate::NovaError::UnsafePath(candidate.display().to_string()))
    };

    if cand_parts.len() < dir_parts.len() {
        return reject();
    }
    if cand_parts[..dir_parts.len()] != dir_parts[..] {
        return reject();
    }
    // Everything after the directory prefix must be a plain component —
    // no `..`, no root, no prefix switch.
    for comp in &cand_parts[dir_parts.len()..] {
        if !matches!(comp, Component::Normal(_)) {
            return reject();
        }
    }
    Ok(())
}

/// Join a directory with a sanitized component, enforcing confinement.
pub fn safe_join(dir: &Path, name: &str) -> Result<PathBuf> {
    let clean = sanitize_component(name);
    if clean.is_empty() {
        return Err(crate::NovaError::EmptyFilename(name.to_string()));
    }
    let joined = dir.join(&clean);
    ensure_inside(dir, &joined)?;
    Ok(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_illegal_chars() {
        assert_eq!(sanitize_component("video: final <cut>?"), "video_ final _cut_");
        assert_eq!(sanitize_component("a/b\\c|d*e"), "a_b_c_d_e");
    }

    #[test]
    fn keeps_arabic() {
        assert_eq!(sanitize_component("فيديو جميل ١٢٣"), "فيديو جميل ١٢٣");
    }

    #[test]
    fn strips_bidi_control() {
        let s = format!("bad\u{202E}name");
        assert_eq!(sanitize_component(&s), "bad_name");
    }

    #[test]
    fn reserved_device_names() {
        assert_eq!(sanitize_component("CON"), "file_CON");
        assert_eq!(sanitize_component("com1.mp4"), "file_com1.mp4");
    }

    #[test]
    fn trims_dots_and_spaces() {
        assert_eq!(sanitize_component("  name...  "), "name");
    }

    #[test]
    fn caps_length() {
        let long = "ط".repeat(300);
        assert_eq!(sanitize_component(&long).chars().count(), MAX_NAME_LEN);
    }

    #[test]
    fn builds_filename() {
        let f = build_download_filename("My: Video", "1080p", "mp4").unwrap();
        assert_eq!(f, "My_ Video_1080p.mp4");
        // quality tag is sanitized too
        let f2 = build_download_filename("t", "1080p/mkv", "MP4?").unwrap();
        assert_eq!(f2, "t_1080p_mkv.mp4");
    }

    #[test]
    fn unique_names() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("video.mp4");
        std::fs::write(&p, b"x").unwrap();
        let u = ensure_unique(&p);
        assert_eq!(u.file_name().unwrap().to_string_lossy(), "video (2).mp4");
        std::fs::write(&u, b"x").unwrap();
        let u2 = ensure_unique(&p);
        assert_eq!(u2.file_name().unwrap().to_string_lossy(), "video (3).mp4");
    }

    #[test]
    fn confinement() {
        let dir = Path::new("/data");
        assert!(ensure_inside(dir, Path::new("/data/a/b.mp4")).is_ok());
        assert!(ensure_inside(dir, Path::new("/data/../etc/passwd")).is_err());
        assert!(ensure_inside(dir, Path::new("/etc/passwd")).is_err());
    }

    #[test]
    fn safe_join_sanitizes() {
        let dir = Path::new("/data");
        let p = safe_join(dir, "../../evil.exe").unwrap();
        assert_eq!(p, Path::new("/data/_evil.exe"));
    }
}
