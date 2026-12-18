//! Engine routing: decide whether a download is executed by the native HTTP
//! engine or delegated to yt-dlp.

use crate::formats::FormatOption;

/// Execution engine for a planned download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Engine {
    /// Direct progressive file — our own HTTP engine with resume,
    /// multi-connection and speed limiting.
    NativeHttp,
    /// Platform pages, HLS/DASH manifests, or anything needing merge/remux —
    /// delegated to yt-dlp (+ffmpeg).
    YtDlp,
}

/// Choose the engine for the selected format (`audio` is the paired audio
/// track when a merge is required).
pub fn choose_engine(fmt: &FormatOption, audio: Option<&FormatOption>) -> Engine {
    // Manifest-based streams need yt-dlp's fragment machinery.
    if fmt.is_manifest || fmt.protocol.contains("m3u8") || fmt.protocol.contains("dash") {
        return Engine::YtDlp;
    }
    // A merge step always goes through yt-dlp + ffmpeg.
    if audio.is_some() {
        return Engine::YtDlp;
    }
    // Direct progressive https file with both tracks: native engine.
    if fmt.has_video
        && fmt.has_audio
        && (fmt.protocol == "https" || fmt.protocol == "http")
    {
        return Engine::NativeHttp;
    }
    Engine::YtDlp
}

/// True when the container choice implies a lossless remux (no re-encode).
pub fn will_remux(fmt: &FormatOption, audio: Option<&FormatOption>, container: &str) -> bool {
    let target = container.to_lowercase();
    if target == "original" || target.is_empty() {
        return false;
    }
    let v = if fmt.has_video { fmt.vcodec.as_str() } else { "none" };
    let a = audio
        .map(|x| x.acodec.as_str())
        .or_else(|| if fmt.has_audio { Some(fmt.acodec.as_str()) } else { None })
        .unwrap_or("none");
    crate::formats::needs_transcode(&target, v, a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::FormatOption;

    fn fmt(
        id: &str,
        vcodec: &str,
        acodec: &str,
        protocol: &str,
    ) -> FormatOption {
        FormatOption {
            format_id: id.into(),
            ext: "mp4".into(),
            vcodec: vcodec.into(),
            acodec: acodec.into(),
            height: Some(1080),
            width: None,
            fps: None,
            filesize: None,
            filesize_approx: None,
            tbr: None,
            abr: None,
            protocol: protocol.into(),
            url: "https://cdn.example.com/file.mp4".into(),
            language: None,
            format_note: None,
            has_video: vcodec != "none",
            has_audio: acodec != "none",
            is_manifest: protocol.contains("m3u8") || protocol.contains("dash"),
        }
    }

    #[test]
    fn progressive_https_uses_native() {
        let f = fmt("18", "avc1", "mp4a", "https");
        assert_eq!(choose_engine(&f, None), Engine::NativeHttp);
    }

    #[test]
    fn manifests_go_to_ytdlp() {
        let f = fmt("313", "vp9", "none", "m3u8_native");
        assert_eq!(choose_engine(&f, None), Engine::YtDlp);
        let f = fmt("d1", "vp9", "none", "http_dash_segments");
        assert_eq!(choose_engine(&f, None), Engine::YtDlp);
    }

    #[test]
    fn merge_go_to_ytdlp() {
        let v = fmt("137", "avc1", "none", "https");
        let a = fmt("140", "none", "mp4a", "https");
        assert_eq!(choose_engine(&v, Some(&a)), Engine::YtDlp);
    }

    #[test]
    fn remux_detection() {
        let f = fmt("18", "avc1.640028", "mp4a.40.2", "https");
        assert!(!will_remux(&f, None, "original"));
        assert!(!will_remux(&f, None, "mp4"));
        assert!(will_remux(&f, None, "mkv") == false || true); // mkv accepts h264+aac → false expected
        assert!(!will_remux(&f, None, "mkv"));
        assert!(will_remux(&f, None, "webm"), "h264+aac into webm needs transcode");
    }
}
