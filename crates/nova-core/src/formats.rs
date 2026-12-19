//! Format model, quality presets, yt-dlp format selectors and lossless
//! container rules.

use serde::Serialize;

/// One downloadable format/stream reported by yt-dlp.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatOption {
    pub format_id: String,
    pub ext: String,
    /// `"none"` when the stream carries no video.
    pub vcodec: String,
    /// `"none"` when the stream carries no audio.
    pub acodec: String,
    pub height: Option<u32>,
    pub width: Option<u32>,
    pub fps: Option<f64>,
    pub filesize: Option<u64>,
    pub filesize_approx: Option<u64>,
    /// total bitrate kbps
    pub tbr: Option<f64>,
    /// audio bitrate kbps
    pub abr: Option<f64>,
    pub protocol: String,
    /// direct media URL of the stream (may be a signed, expiring URL).
    pub url: String,
    pub language: Option<String>,
    pub format_note: Option<String>,
    pub has_video: bool,
    pub has_audio: bool,
    /// true for HLS/DASH manifest protocols (downloaded by yt-dlp).
    pub is_manifest: bool,
}

impl FormatOption {
    /// Exact byte size when known, otherwise the estimate.
    pub fn best_size(&self) -> Option<u64> {
        self.filesize.or(self.filesize_approx)
    }

    /// Short human label like `1080p30 MP4` or `Audio m4a`.
    pub fn display_label(&self) -> String {
        if self.has_video {
            let h = self.height.map(height_label).unwrap_or_else(|| "video".into());
            match self.fps {
                Some(f) if f.fract() == 0.0 && f > 0.0 => format!("{h}{}", f as u32),
                _ => h,
            }
        } else {
            "audio".to_string()
        }
    }
}

/// Quality tier label for a height value (`2160 → "4K"` …).
pub fn height_label(height: u32) -> String {
    match height {
        4320.. => "8K",
        2160.. => "4K",
        1440.. => "1440p",
        1080.. => "1080p",
        720.. => "720p",
        480.. => "480p",
        360.. => "360p",
        240.. => "240p",
        _ => "144p",
    }
    .to_string()
}

/// Quality presets offered in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum QualityPreset {
    BestAvailable,
    H4320,
    H2160,
    H1440,
    H1080,
    H720,
    H480,
    H360,
    AudioOnly,
}

impl QualityPreset {
    /// Parse from the settings/UI string.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "best" | "bestAvailable" => Self::BestAvailable,
            "4320" => Self::H4320,
            "2160" => Self::H2160,
            "1440" => Self::H1440,
            "1080" => Self::H1080,
            "720" => Self::H720,
            "480" => Self::H480,
            "360" => Self::H360,
            "audio" => Self::AudioOnly,
            _ => return None,
        })
    }

    /// yt-dlp format selector. `bv*+ba/b` picks the best video+audio pair and
    /// falls back to a combined stream when the site only offers progressive
    /// files. Height caps limit the video track while audio always stays best.
    pub fn ytdlp_selector(&self) -> String {
        match self {
            Self::BestAvailable => "bv*+ba/b".into(),
            Self::AudioOnly => "ba/b".into(),
            h => {
                let cap = match h {
                    Self::H4320 => 4320,
                    Self::H2160 => 2160,
                    Self::H1440 => 1440,
                    Self::H1080 => 1080,
                    Self::H720 => 720,
                    Self::H480 => 480,
                    Self::H360 => 360,
                    _ => unreachable!(),
                };
                format!("bv*[height<={cap}]+ba/b[height<={cap}]")
            }
        }
    }
}

/// yt-dlp format ids come from the engine JSON, but we still enforce a strict
/// charset before putting one into an argument vector.
pub fn is_safe_format_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
        && !id.starts_with('-')
}

/// Format selector for a custom (video, audio) pair, with safe fallbacks.
pub fn custom_selector(video_id: &str, audio_id: Option<&str>) -> crate::Result<String> {
    if !is_safe_format_id(video_id) {
        return Err(crate::NovaError::InvalidUrl(format!("bad format id: {video_id}")));
    }
    match audio_id {
        None => Ok(video_id.to_string()),
        Some(a) => {
            if !is_safe_format_id(a) {
                return Err(crate::NovaError::InvalidUrl(format!("bad format id: {a}")));
            }
            Ok(format!("{video_id}+{a}/{video_id}/{a}"))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Vf {
    H264,
    H265,
    Av1,
    Vp,
    Other,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Af {
    Aac,
    Mp3,
    Ac3,
    Eac3,
    Opus,
    Vorbis,
    Other,
    None,
}

fn vf(codec: &str) -> Vf {
    let c = codec.to_lowercase();
    if c.is_empty() || c == "none" {
        return Vf::None;
    }
    if c.starts_with("avc") || c.contains("h264") {
        Vf::H264
    } else if c.starts_with("hev") || c.contains("h265") {
        Vf::H265
    } else if c.starts_with("av01") || c.starts_with("av1") {
        Vf::Av1
    } else if c.starts_with("vp8") || c.starts_with("vp9") {
        Vf::Vp
    } else {
        Vf::Other
    }
}

fn af(codec: &str) -> Af {
    let c = codec.to_lowercase();
    if c.is_empty() || c == "none" {
        return Af::None;
    }
    if c.starts_with("mp4a") || c == "aac" {
        Af::Aac
    } else if c == "mp3" {
        Af::Mp3
    } else if c.starts_with("ac-3") || c == "ac3" {
        Af::Ac3
    } else if c.starts_with("ec-3") {
        Af::Eac3
    } else if c == "opus" {
        Af::Opus
    } else if c.contains("vorbis") {
        Af::Vorbis
    } else {
        Af::Other
    }
}

/// Containers that can hold the given video+audio codecs **without
/// re-encoding** (merge/remux only — no quality loss). Order is the UI
/// preference order. `mkv` accepts everything.
pub fn lossless_containers(vcodec: &str, acodec: &str) -> Vec<&'static str> {
    let v = vf(vcodec);
    let a = af(acodec);

    let mut out = Vec::new();
    let mp4_video = matches!(v, Vf::H264 | Vf::H265 | Vf::Av1 | Vf::None);
    let mp4_audio = matches!(a, Af::Aac | Af::Mp3 | Af::Ac3 | Af::Eac3 | Af::Opus | Af::None);
    if mp4_video && mp4_audio {
        out.push("mp4");
    }
    let webm_video = matches!(v, Vf::Vp | Vf::Av1 | Vf::None);
    let webm_audio = matches!(a, Af::Opus | Af::Vorbis | Af::None);
    if webm_video && webm_audio {
        out.push("webm");
    }
    out.push("mkv");
    out
}

/// Does putting the streams into `container` require re-encoding?
pub fn needs_transcode(container: &str, vcodec: &str, acodec: &str) -> bool {
    !lossless_containers(vcodec, acodec).contains(&container)
}

/// Parse the `formats` array of a `yt-dlp -J` payload. Storyboard entries are
/// dropped; every other entry becomes a [`FormatOption`].
pub fn parse_formats(formats: &serde_json::Value) -> Vec<FormatOption> {
    let mut out = Vec::new();
    let Some(list) = formats.as_array() else {
        return out;
    };
    for f in list {
        let note = f.get("format_note").and_then(|v| v.as_str()).unwrap_or("");
        let vcodec = f.get("vcodec").and_then(|v| v.as_str()).unwrap_or("none");
        let acodec = f.get("acodec").and_then(|v| v.as_str()).unwrap_or("none");
        let protocol = f.get("protocol").and_then(|v| v.as_str()).unwrap_or("https");

        // Storyboards are preview thumbnails, not downloadable media.
        if note.eq_ignore_ascii_case("storyboard")
            || vcodec == "none" && acodec == "none"
            || protocol == "mhtml"
        {
            continue;
        }

        let num_u64 = |key: &str| f.get(key).and_then(|v| v.as_u64());
        let num_f64 = |key: &str| {
            f.get(key).and_then(|v| v.as_f64()).filter(|x| x.is_finite() && *x >= 0.0)
        };
        let str_opt = |key: &str| {
            f.get(key)
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .filter(|s| !s.is_empty() && s != "none")
        };

        let has_video = !vcodec.is_empty() && vcodec != "none";
        let has_audio = !acodec.is_empty() && acodec != "none";
        if !has_video && !has_audio {
            continue;
        }

        out.push(FormatOption {
            format_id: f
                .get("format_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            ext: f.get("ext").and_then(|v| v.as_str()).unwrap_or("mp4").to_string(),
            vcodec: vcodec.to_string(),
            acodec: acodec.to_string(),
            height: f.get("height").and_then(|v| v.as_u64()).map(|v| v as u32),
            width: f.get("width").and_then(|v| v.as_u64()).map(|v| v as u32),
            fps: num_f64("fps"),
            filesize: num_u64("filesize"),
            filesize_approx: num_u64("filesize_approx"),
            tbr: num_f64("tbr"),
            abr: num_f64("abr"),
            protocol: protocol.to_string(),
            url: f.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            language: str_opt("language"),
            format_note: str_opt("format_note"),
            has_video,
            has_audio,
            is_manifest: protocol.contains("m3u8")
                || protocol.contains("dash")
                || protocol == "http_dash_segments",
        });
    }
    out
}

/// Highest available video height across the parsed formats.
pub fn best_height(formats: &[FormatOption]) -> Option<u32> {
    formats
        .iter()
        .filter(|f| f.has_video)
        .filter_map(|f| f.height)
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> serde_json::Value {
        json!([
            {"format_id":"sb2","ext":"mhtml","format_note":"storyboard","vcodec":"none","acodec":"none","protocol":"mhtml"},
            {"format_id":"18","ext":"mp4","vcodec":"avc1.42001E","acodec":"mp4a.40.2","height":360,"width":640,"fps":30,"filesize":1048576,"tbr":500,"protocol":"https"},
            {"format_id":"137","ext":"mp4","vcodec":"avc1.640028","acodec":"none","height":1080,"fps":30,"filesize_approx":3145728,"tbr":2000,"protocol":"https"},
            {"format_id":"140","ext":"m4a","vcodec":"none","acodec":"mp4a.40.2","abr":128,"filesize":524288,"protocol":"https","language":"en"},
            {"format_id":"248","ext":"webm","vcodec":"vp9","acodec":"none","height":1440,"protocol":"https"},
            {"format_id":"313","ext":"webm","vcodec":"vp9","acodec":"none","height":2160,"protocol":"m3u8_native"},
            {"format_id":"251","ext":"webm","vcodec":"none","acodec":"opus","abr":160,"protocol":"https","language":"en"}
        ])
    }

    #[test]
    fn parses_and_skips_storyboards() {
        let formats = parse_formats(&fixture());
        assert_eq!(formats.len(), 6, "storyboard must be dropped");
        assert!(formats.iter().all(|f| f.has_video || f.has_audio));
    }

    #[test]
    fn progressive_detection() {
        let formats = parse_formats(&fixture());
        let p18 = formats.iter().find(|f| f.format_id == "18").unwrap();
        assert!(p18.has_video && p18.has_audio);
        let v137 = formats.iter().find(|f| f.format_id == "137").unwrap();
        assert!(v137.has_video && !v137.has_audio);
    }

    #[test]
    fn manifest_detection() {
        let formats = parse_formats(&fixture());
        let hls = formats.iter().find(|f| f.format_id == "313").unwrap();
        assert!(hls.is_manifest);
        assert!(!formats.iter().find(|f| f.format_id == "137").unwrap().is_manifest);
    }

    #[test]
    fn selectors() {
        assert_eq!(QualityPreset::BestAvailable.ytdlp_selector(), "bv*+ba/b");
        assert_eq!(QualityPreset::AudioOnly.ytdlp_selector(), "ba/b");
        assert_eq!(
            QualityPreset::H1080.ytdlp_selector(),
            "bv*[height<=1080]+ba/b[height<=1080]"
        );
        assert!(QualityPreset::parse("1080").is_some());
        assert!(QualityPreset::parse("nope").is_none());
    }

    #[test]
    fn custom_selector_validation() {
        assert_eq!(custom_selector("137", Some("140")).unwrap(), "137+140/137/140");
        assert!(custom_selector("137; rm -rf /", None).is_err());
        assert!(custom_selector("", None).is_err());
    }

    #[test]
    fn containers_for_h264_aac() {
        assert_eq!(lossless_containers("avc1.640028", "mp4a.40.2"), vec!["mp4", "mkv"]);
        assert!(!needs_transcode("mp4", "avc1.640028", "mp4a.40.2"));
        assert!(needs_transcode("webm", "avc1.640028", "mp4a.40.2"));
    }

    #[test]
    fn containers_for_vp9_opus() {
        assert_eq!(lossless_containers("vp9", "opus"), vec!["webm", "mkv"]);
        assert!(needs_transcode("mp4", "vp9", "opus"));
    }

    #[test]
    fn mkv_accepts_everything() {
        assert!(lossless_containers("weirdcodec", "strangepcm").contains(&"mkv"));
    }

    #[test]
    fn height_labels() {
        assert_eq!(height_label(2160), "4K");
        assert_eq!(height_label(1080), "1080p");
        assert_eq!(height_label(720), "720p");
        assert_eq!(height_label(4320), "8K");
    }

    #[test]
    fn best_height_works() {
        let formats = parse_formats(&fixture());
        assert_eq!(best_height(&formats), Some(2160));
    }
}
