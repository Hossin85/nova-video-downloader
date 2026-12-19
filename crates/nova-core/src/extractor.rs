//! Parsing of `yt-dlp -J` JSON payloads into [`VideoInfo`].

use serde::Serialize;

use crate::formats::{best_height, parse_formats, FormatOption};

/// Everything the UI needs about a analyzed video.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoInfo {
    pub id: String,
    pub title: String,
    pub uploader: Option<String>,
    pub channel: Option<String>,
    pub duration_secs: Option<f64>,
    pub webpage_url: String,
    /// Extractor name, e.g. `Youtube` — the "source site".
    pub source_site: String,
    /// Host of the original page URL.
    pub source_url_host: String,
    pub thumbnail: Option<String>,
    pub is_live: bool,
    pub formats: Vec<FormatOption>,
    /// Human subtitle tracks available at the source.
    pub subtitle_langs: Vec<String>,
    /// Distinct audio-track languages found among audio formats.
    pub audio_languages: Vec<String>,
    pub best_height: Option<u32>,
    /// Best known combined size (video + audio) from real format metadata.
    pub estimated_best_size: Option<u64>,
}

/// Parse the JSON emitted by `yt-dlp -J`.
pub fn parse_video_info(json: &serde_json::Value) -> crate::Result<VideoInfo> {
    let obj = json
        .as_object()
        .ok_or_else(|| crate::NovaError::Engine("engine did not return a JSON object".into()))?;

    let id = obj.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let title = obj
        .get("title")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(if id.is_empty() { "video" } else { &id })
        .to_string();

    let webpage_url = obj
        .get("webpage_url")
        .or_else(|| obj.get("original_url"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let source_site = obj
        .get("extractor_key")
        .or_else(|| obj.get("extractor"))
        .and_then(|v| v.as_str())
        .unwrap_or("generic")
        .to_string();

    // Pick the largest thumbnail by declared width; fall back to the last one
    // (yt-dlp lists thumbnails roughly in ascending size).
    let thumbnail = obj
        .get("thumbnails")
        .and_then(|v| v.as_array())
        .and_then(|list| {
            list.iter()
                .filter_map(|t| t.get("url").and_then(|u| u.as_str()))
                .map(|u| {
                    (
                        t_width(u).unwrap_or(0),
                        u.to_string(),
                    )
                })
                .last()
                .map(|(_, u)| u)
                .or_else(|| list.last().and_then(|t| t.get("url")).and_then(|u| u.as_str()).map(String::from))
        })
        .map(String::from)
        .or_else(|| obj.get("thumbnail").and_then(|v| v.as_str()).map(String::from));

    let mut formats = parse_formats(obj.get("formats").unwrap_or(&serde_json::Value::Null));

    // Ensure deterministic ordering: video formats by height desc, then audio.
    formats.sort_by(|a, b| {
        let av = a.height.unwrap_or(0);
        let bv = b.height.unwrap_or(0);
        bv.cmp(&av).then_with(|| b.abr.unwrap_or(0.0).total_cmp(&a.abr.unwrap_or(0.0)))
    });

    let subtitle_langs = obj
        .get("subtitles")
        .and_then(|v| v.as_object())
        .map(|m| {
            let mut v: Vec<String> = m.keys().cloned().collect();
            v.sort();
            v
        })
        .unwrap_or_default();

    let audio_languages: Vec<String> = {
        let mut v: Vec<String> = formats
            .iter()
            .filter(|f| f.has_audio)
            .filter_map(|f| f.language.clone())
            .filter(|l| !l.is_empty() && l != "und" && l != "none")
            .collect();
        v.sort();
        v.dedup();
        v
    };

    let estimated_best_size = estimate_best_size(&formats);
    let best = best_height(&formats);

    let host = webpage_url
        .split("//")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .unwrap_or("")
        .to_string();

    Ok(VideoInfo {
        id,
        title,
        uploader: obj.get("uploader").and_then(|v| v.as_str()).map(String::from),
        channel: obj.get("channel").and_then(|v| v.as_str()).map(String::from),
        duration_secs: obj.get("duration").and_then(|v| v.as_f64()),
        webpage_url,
        source_site: source_site,
        source_url_host: host,
        thumbnail,
        is_live: obj.get("is_live").and_then(|v| v.as_bool()).unwrap_or(false),
        formats,
        subtitle_langs,
        audio_languages,
        best_height: best,
        estimated_best_size,
    })
}

fn t_width(url: &str) -> Option<u32> {
    // yt-dlp thumbnails often carry width in the JSON entry; when only the URL
    // is present we try common query keys. Not critical — best effort.
    url.split('&')
        .find(|p| p.contains("w="))
        .and_then(|p| p.split('=').nth(1))
        .and_then(|w| w.parse::<u32>().ok())
}

fn estimate_best_size(formats: &[FormatOption]) -> Option<u64> {
    // Only dedicated audio tracks count as the audio side of a pair;
    // a progressive stream's audio is already inside its own size.
    let audios: Vec<&FormatOption> = formats
        .iter()
        .filter(|f| f.has_audio && !f.has_video)
        .collect();
    let mut best: Option<u64> = None;
    for v in formats.iter().filter(|f| f.has_video) {
        let vs = v.best_size();
        let candidate = if v.has_audio {
            vs
        } else {
            let asz = audios.iter().filter_map(|a| a.best_size()).max();
            match (vs, asz) {
                (Some(a), Some(b)) => Some(a + b),
                (Some(a), None) => Some(a),
                _ => None,
            }
        };
        if let Some(c) = candidate {
            best = Some(best.map_or(c, |b: u64| b.max(c)));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> serde_json::Value {
        json!({
            "id": "dQw4w9WgXcQ",
            "title": "Sample Video",
            "uploader": "Uploader",
            "channel": "Sample Channel",
            "duration": 213.0,
            "webpage_url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "extractor_key": "Youtube",
            "is_live": false,
            "thumbnails": [
                {"url": "https://i.ytimg.com/vi/x/sd.jpg"},
                {"url": "https://i.ytimg.com/vi/x/hd.jpg"}
            ],
            "subtitles": {"en": [], "ar": []},
            "formats": [
                {"format_id":"18","ext":"mp4","vcodec":"avc1.42001E","acodec":"mp4a.40.2","height":360,"fps":30,"filesize":1048576,"protocol":"https"},
                {"format_id":"137","ext":"mp4","vcodec":"avc1.640028","acodec":"none","height":1080,"filesize_approx":3145728,"protocol":"https"},
                {"format_id":"140","ext":"m4a","vcodec":"none","acodec":"mp4a.40.2","abr":128,"filesize":524288,"protocol":"https","language":"en"},
                {"format_id":"sb0","ext":"mhtml","format_note":"storyboard","vcodec":"none","acodec":"none","protocol":"mhtml"}
            ]
        })
    }

    #[test]
    fn parses_full_info() {
        let info = parse_video_info(&fixture()).unwrap();
        assert_eq!(info.title, "Sample Video");
        assert_eq!(info.source_site, "Youtube");
        assert_eq!(info.best_height, Some(1080));
        assert_eq!(info.formats.len(), 3, "storyboards skipped");
        assert_eq!(info.subtitle_langs, vec!["ar", "en"]);
        assert_eq!(info.audio_languages, vec!["en"]);
        assert_eq!(info.estimated_best_size, Some(3145728 + 524288));
        assert!(info.thumbnail.is_some());
    }

    #[test]
    fn formats_sorted_by_height() {
        let info = parse_video_info(&fixture()).unwrap();
        let heights: Vec<u32> = info.formats.iter().filter_map(|f| f.height).collect();
        let mut sorted = heights.clone();
        sorted.sort_unstable();
        sorted.reverse();
        assert_eq!(heights, sorted);
    }

    #[test]
    fn falls_back_on_missing_title() {
        let mut v = fixture();
        v.as_object_mut().unwrap().remove("title");
        let info = parse_video_info(&v).unwrap();
        assert_eq!(info.title, "dQw4w9WgXcQ");
    }
}
