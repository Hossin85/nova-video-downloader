//! yt-dlp argument builder — pure and unit-tested, no process spawning here.

use crate::progress::{YTDLP_PROGRESS_TEMPLATE, YTDLP_FILE_PREFIX};

/// How subtitles should be handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleMode {
    None,
    Embed,
    SeparateFile,
}

impl SubtitleMode {
    pub fn parse(s: &str) -> Self {
        match s {
            "embed" => Self::Embed,
            "file" => Self::SeparateFile,
            _ => Self::None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Embed => "embed",
            Self::SeparateFile => "file",
        }
    }
}

/// Everything needed to turn one download record into a yt-dlp invocation.
#[derive(Debug, Clone)]
pub struct YtDlpPlan {
    /// `-f` selector (quality preset or custom `id+audio` chain).
    pub selector: String,
    /// Requested container: `None` = keep source container.
    pub container: Option<String>,
    /// true when the selector pairs separate video+audio tracks (merge phase).
    pub needs_merge: bool,
    pub subtitle_mode: SubtitleMode,
    /// ISO codes for `--sub-langs`, default `all`.
    pub subtitle_langs: Option<String>,
    /// preferred audio track language, injected into the selector.
    pub audio_lang: Option<String>,
    pub rate_limit_kbps: u32,
    pub fragment_concurrency: u32,
    pub retries: u32,
    /// Path to a QuickJS (`qjs`) runtime for yt-dlp's YouTube JS challenges.
    pub js_runtime: Option<String>,
    /// aria2c multi-connection accelerator for plain HTTP(S) streams.
    pub accelerator: Option<Accelerator>,
    /// Persistent yt-dlp cache folder (solved player signatures live here).
    pub cache_dir: Option<String>,
}

/// aria2c settings handed to yt-dlp as its external downloader.
#[derive(Debug, Clone)]
pub struct Accelerator {
    pub path: String,
    /// connections per file (1–16)
    pub connections: u32,
}

impl Default for YtDlpPlan {
    fn default() -> Self {
        Self {
            selector: crate::formats::QualityPreset::BestAvailable.ytdlp_selector(),
            container: None,
            needs_merge: false,
            subtitle_mode: SubtitleMode::None,
            subtitle_langs: None,
            audio_lang: None,
            rate_limit_kbps: 0,
            fragment_concurrency: 16,
            retries: 5,
            js_runtime: None,
            accelerator: None,
            cache_dir: None,
        }
    }
}

/// Inject an audio-language preference into a selector produced by
/// [`crate::formats::QualityPreset::ytdlp_selector`] / `custom_selector`.
pub fn selector_with_audio_lang(selector: &str, lang: &str) -> String {
    let lang = sanitize_language_tag(lang);
    if lang.is_empty() {
        return selector.to_string();
    }
    // Every `ba` token gets a language filter; the `/b` fallback stays generic.
    let mut out = String::with_capacity(selector.len() + 16);
    let mut rest = selector;
    while let Some(i) = rest.find("ba") {
        // Only replace standalone `ba` occurrences (start or preceded by +/[/).
        let before_ok = i == 0
            || matches!(
                rest.as_bytes()[i - 1],
                b'+' | b'/' | b'[' | b'('
            );
        let after = rest.get(i + 2..).unwrap_or("");
        let after_ok = !after
            .chars()
            .next()
            .map(|c| c.is_ascii_alphanumeric())
            .unwrap_or(false);
        if before_ok && after_ok {
            out.push_str(&rest[..i]);
            out.push_str(&format!("ba[language={lang}]"));
            rest = &rest[i + 2..];
        } else {
            out.push_str(&rest[..i + 2]);
            rest = &rest[i + 2..];
        }
    }
    out.push_str(rest);
    out
}

/// Allow only simple ISO language tags (`ar`, `en-US`, `pt_BR` …).
/// Returns empty when the tag contains anything else — an altered tag is
/// rejected rather than silently rewritten.
fn sanitize_language_tag(lang: &str) -> String {
    let ok = !lang.is_empty()
        && lang.len() <= 16
        && lang
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    if ok {
        lang.to_string()
    } else {
        String::new()
    }
}

/// Format a KB/s limit the way yt-dlp understands (`500K`, `5M`, `0` = off).
pub fn format_rate(kbps: u32) -> String {
    match kbps {
        0 => String::new(),
        k if k >= 1024 => format!("{}M", k / 1024),
        k => format!("{k}K"),
    }
}

/// True for hosts where YouTube's per-request throttling applies. Only there
/// is the 10 MiB ranged-request trick useful; for every other site it just
/// adds round-trips and slows the transfer down.
pub fn is_throttled_host(url: &str) -> bool {
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    ["youtube.com", "youtu.be", "youtube-nocookie.com", "googlevideo.com"]
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// aria2c flags tuned for maximum single-file throughput.
fn aria2c_args(a: &Accelerator, retries: u32) -> String {
    let n = a.connections.clamp(1, 16);
    format!(
        "-x{n} -s{n} -k1M -j{n} --file-allocation=none --disk-cache=64M \
         --max-tries={t} --retry-wait=2 --connect-timeout=15 --timeout=30 \
         --min-split-size=1M --allow-piece-length-change=true \
         --console-log-level=warn --summary-interval=0",
        t = retries.clamp(1, 10)
    )
}

/// Build the complete yt-dlp argument vector.
///
/// The URL is **never** passed through a shell — the caller spawns
/// `tokio::process::Command` with this vector directly. `out_path_no_ext`
/// must end before the extension; `%(ext)s` is appended so yt-dlp picks the
/// real container.
pub fn build_ytdlp_args(
    plan: &YtDlpPlan,
    out_path_no_ext: &std::path::Path,
    ffmpeg_dir: Option<&std::path::Path>,
    url: &str,
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "--ignore-config".into(),
        "--no-playlist".into(),
        "--no-warnings".into(),
        "--no-color".into(),
        "--newline".into(),
        "--windows-filenames".into(),
        // `--print` implies quiet mode, which suppresses the progress bar on
        // piped stdout unless `--progress` is passed explicitly. `--no-quiet`
        // keeps phase log lines (`[Merger]`, `[ExtractAudio]`, …) available.
        "--no-quiet".into(),
        "--progress".into(),
        "--progress-delta".into(),
        "0.25".into(),
        "--continue".into(),
        "--socket-timeout".into(),
        "30".into(),
        "--retries".into(),
        plan.retries.to_string(),
        "--fragment-retries".into(),
        plan.retries.to_string(),
        "--extractor-retries".into(),
        plan.retries.min(5).to_string(),
        "--file-access-retries".into(),
        "3".into(),
        "--concurrent-fragments".into(),
        plan.fragment_concurrency.clamp(1, 16).to_string(),
        "--buffer-size".into(),
        "1M".into(),
        // Re-extract automatically when a CDN throttles the connection.
        "--throttled-rate".into(),
        "100K".into(),
        "--progress-template".into(),
        YTDLP_PROGRESS_TEMPLATE.into(),
        "--print".into(),
        format!("after_move:{YTDLP_FILE_PREFIX}%(filepath)s"),
        "-o".into(),
        format!("{}.%(ext)s", out_path_no_ext.display()),
        "-f".into(),
        selector_with_audio_lang(&plan.selector, plan.audio_lang.as_deref().unwrap_or("")),
    ];

    if let Some(dir) = ffmpeg_dir {
        args.push("--ffmpeg-location".into());
        args.push(dir.display().to_string());
    }

    if let Some(rt) = plan.js_runtime.as_deref() {
        args.push("--js-runtimes".into());
        args.push(format!("quickjs:{rt}"));
    }

    if let Some(dir) = plan.cache_dir.as_deref() {
        args.push("--cache-dir".into());
        args.push(dir.to_string());
    }

    match plan.accelerator.as_ref() {
        // aria2c opens many connections per file. It is limited to plain
        // http/https streams; HLS/DASH fragments keep yt-dlp's own parallel
        // fragment downloader, which is faster for many tiny segments.
        Some(acc) => {
            args.push("--downloader".into());
            // yt-dlp's protocol key is `http` (it covers https too). The
            // explicit prefix is also required so a Windows path such as
            // `C:\x\aria2c.exe` is not mistaken for `PROTOCOL:NAME`.
            args.push(format!("http:{}", acc.path));
            args.push("--downloader-args".into());
            args.push(format!("aria2c:{}", aria2c_args(acc, plan.retries)));
        }
        None => {
            if is_throttled_host(url) {
                args.push("--http-chunk-size".into());
                args.push("10M".into());
            }
        }
    }

    if plan.rate_limit_kbps > 0 {
        args.push("--limit-rate".into());
        args.push(format_rate(plan.rate_limit_kbps));
    }

    match plan.container.as_deref() {
        Some(c) if plan.needs_merge => {
            args.push("--merge-output-format".into());
            args.push(c.to_string());
        }
        Some(c) => {
            // No merge needed but a different container was requested:
            // remux only — no re-encode, no quality loss.
            args.push("--remux-video".into());
            args.push(c.to_string());
        }
        None => {}
    }

    match plan.subtitle_mode {
        crate::downloader::args::SubtitleMode::None => {}
        SubtitleMode::Embed => {
            args.push("--write-subs".into());
            args.push("--sub-langs".into());
            args.push(plan.subtitle_langs.clone().unwrap_or_else(|| "all".into()));
            args.push("--convert-subs".into());
            args.push("vtt".into());
            args.push("--embed-subs".into());
        }
        SubtitleMode::SeparateFile => {
            args.push("--write-subs".into());
            args.push("--sub-langs".into());
            args.push(plan.subtitle_langs.clone().unwrap_or_else(|| "all".into()));
            args.push("--convert-subs".into());
            args.push("vtt".into());
        }
    }

    args.push(url.to_string());
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn plan() -> YtDlpPlan {
        YtDlpPlan::default()
    }

    #[test]
    fn js_runtime_is_passed_when_available() {
        let mut p = plan();
        assert!(!build_ytdlp_args(&p, &PathBuf::from("/t/x"), None, "u")
            .iter()
            .any(|a| a == "--js-runtimes"));
        p.js_runtime = Some("C:\\engines\\qjs.exe".into());
        let j = build_ytdlp_args(&p, &PathBuf::from("/t/x"), None, "u").join(" ");
        assert!(j.contains("--js-runtimes quickjs:C:\\engines\\qjs.exe"));
    }

    #[test]
    fn youtube_keeps_chunk_workaround_without_accelerator() {
        let p = plan();
        for u in [
            "https://www.youtube.com/watch?v=abc",
            "https://youtu.be/abc",
            "https://m.youtube.com/watch?v=abc",
        ] {
            let j = build_ytdlp_args(&p, &PathBuf::from("/t/x"), None, u).join(" ");
            assert!(j.contains("--http-chunk-size 10M"), "{u}");
        }
        let j = build_ytdlp_args(&p, &PathBuf::from("/t/x"), None, "https://notyoutube.com/v").join(" ");
        assert!(!j.contains("--http-chunk-size"));
        assert!(!is_throttled_host("https://evil.com/?u=youtube.com"));
        assert!(!is_throttled_host("https://youtube.com.evil.net/x"));
    }

    #[test]
    fn accelerator_uses_aria2c_for_http_only() {
        let mut p = plan();
        p.accelerator = Some(Accelerator { path: "C:\\e\\aria2c.exe".into(), connections: 16 });
        let args = build_ytdlp_args(&p, &PathBuf::from("/t/x"), None, "https://www.youtube.com/watch?v=a");
        let j = args.join(" ");
        assert!(j.contains("--downloader http:C:\\e\\aria2c.exe"));
        assert!(j.contains("--downloader-args aria2c:-x16 -s16 -k1M"));
        // aria2c replaces the chunked-range workaround
        assert!(!j.contains("--http-chunk-size"));
        // the URL stays one atomic last argument
        assert_eq!(args.last().unwrap(), "https://www.youtube.com/watch?v=a");
    }

    #[test]
    fn accelerator_connections_are_clamped() {
        let mut p = plan();
        p.accelerator = Some(Accelerator { path: "a".into(), connections: 99 });
        let j = build_ytdlp_args(&p, &PathBuf::from("/t/x"), None, "u").join(" ");
        assert!(j.contains("-x16 -s16"));
        p.accelerator = Some(Accelerator { path: "a".into(), connections: 0 });
        let j = build_ytdlp_args(&p, &PathBuf::from("/t/x"), None, "u").join(" ");
        assert!(j.contains("-x1 -s1"));
    }

    #[test]
    fn cache_dir_is_passed() {
        let mut p = plan();
        p.cache_dir = Some("C:\\cache".into());
        let j = build_ytdlp_args(&p, &PathBuf::from("/t/x"), None, "u").join(" ");
        assert!(j.contains("--cache-dir C:\\cache"));
    }

    #[test]
    fn rate_formatting() {
        assert_eq!(format_rate(0), "");
        assert_eq!(format_rate(500), "500K");
        assert_eq!(format_rate(1024), "1M");
        assert_eq!(format_rate(10240), "10M");
    }

    #[test]
    fn args_contain_essentials() {
        let out = PathBuf::from("C:\\Videos\\video_1080p");
        let args = build_ytdlp_args(&plan(), &out, None, "https://example.com/v");
        let joined = args.join(" ");
        assert!(joined.contains("--windows-filenames"));
        assert!(joined.contains("--newline"));
        assert!(joined.contains("-o C:\\Videos\\video_1080p.%(ext)s"));
        assert!(joined.contains("-f bv*+ba/b"));
        assert!(joined.contains("NOVAPROG|"));
        assert!(joined.contains("NOVAFILE|%(filepath)s"));
        // Progress must be forced on: `--print` implies quiet mode.
        assert!(args.iter().any(|a| a == "--progress"));
        assert!(args.iter().any(|a| a == "--no-quiet"));
        assert!(args.iter().any(|a| a == "--progress-delta"));
        assert!(joined.contains("--buffer-size 1M"));
        assert!(joined.contains("--throttled-rate 100K"));
        // generic site: no ranged-chunk throttling workaround
        assert!(!joined.contains("--http-chunk-size"));
        assert!(joined.ends_with("https://example.com/v"));
        // The URL must be one atomic argument, never split for a shell.
        assert!(args.iter().any(|a| a == "https://example.com/v"));
    }

    #[test]
    fn merge_uses_merge_flag_and_ffmpeg() {
        let mut p = plan();
        p.needs_merge = true;
        p.container = Some("mp4".into());
        let args = build_ytdlp_args(&p, &PathBuf::from("/t/x"), Some(std::path::Path::new("/engines")), "u");
        let j = args.join(" ");
        assert!(j.contains("--merge-output-format mp4"));
        assert!(j.contains("--ffmpeg-location /engines"));
        assert!(!j.contains("--remux-video"));
    }

    #[test]
    fn no_merge_uses_remux() {
        let mut p = plan();
        p.container = Some("mkv".into());
        let args = build_ytdlp_args(&p, &PathBuf::from("/t/x"), None, "u");
        let j = args.join(" ");
        assert!(j.contains("--remux-video mkv"));
        assert!(!j.contains("--merge-output-format"));
    }

    #[test]
    fn subtitle_modes() {
        let mut p = plan();
        p.subtitle_mode = SubtitleMode::Embed;
        let j = build_ytdlp_args(&p, &PathBuf::from("/t/x"), None, "u").join(" ");
        assert!(j.contains("--embed-subs"));
        assert!(j.contains("--write-subs"));

        p.subtitle_mode = SubtitleMode::SeparateFile;
        let j = build_ytdlp_args(&p, &PathBuf::from("/t/x"), None, "u").join(" ");
        assert!(j.contains("--write-subs"));
        assert!(!j.contains("--embed-subs"));
    }

    #[test]
    fn audio_language_injection() {
        assert_eq!(selector_with_audio_lang("bv*+ba/b", "ar"), "bv*+ba[language=ar]/b");
        assert_eq!(selector_with_audio_lang("ba/b", "en-US"), "ba[language=en-US]/b");
        assert_eq!(selector_with_audio_lang("137+140/137/140", "fr"), "137+140/137/140");
        // evil input is sanitized away
        assert_eq!(selector_with_audio_lang("ba/b", "x'; rm"), "ba/b");
    }
}
