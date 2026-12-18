//! Parsing of yt-dlp `--progress-template` output lines.

use serde::Serialize;

/// Prefix of every progress line we asked yt-dlp to print.
pub const YTDLP_PROGRESS_PREFIX: &str = "NOVAPROG|";
/// Prefix of the final-file line (`--print after_move:…`).
pub const YTDLP_FILE_PREFIX: &str = "NOVAFILE|";

/// The exact `--progress-template` value used by the downloader.
///
/// `%(progress._percent_str)s` is used instead of `%(progress.progress)s`:
/// recent yt-dlp releases print `NA` for the raw float on several extractors
/// while the formatted percent string is always populated.
pub const YTDLP_PROGRESS_TEMPLATE: &str = "download:NOVAPROG|%(progress._percent_str)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s|%(progress.fragment_index)s|%(progress.fragment_count)s";

/// One progress sample parsed from a yt-dlp line.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressSample {
    /// 0–100
    pub percent: f64,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed_bps: Option<f64>,
    pub eta_secs: Option<u64>,
    pub fragment_index: Option<u64>,
    pub fragment_count: Option<u64>,
}

/// Download phase derived from yt-dlp log lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Downloading,
    Merging,
    Converting,
}

/// Parse one `NOVAPROG|…` line. Unknown fields print as `NA`.
pub fn parse_ytdlp_progress(line: &str) -> Option<ProgressSample> {
    let rest = line.strip_prefix(YTDLP_PROGRESS_PREFIX)?;
    let parts: Vec<&str> = rest.split('|').collect();
    if parts.len() < 8 {
        return None;
    }
    let downloaded: u64 = parts[1].trim().parse().unwrap_or(0);
    let total: Option<u64> = parts[2]
        .trim()
        .parse()
        .ok()
        .or_else(|| parts[3].trim().parse().ok())
        .filter(|t| *t > 0);
    let speed_bps: Option<f64> = parts[4].trim().parse().ok().filter(|s| *s >= 0.0);
    let eta_secs: Option<u64> = parts[5].trim().parse().ok().filter(|e| *e > 0);
    let fragment_index: Option<u64> = parts[6].trim().parse().ok();
    let fragment_count: Option<u64> = parts[7].trim().parse().ok();

    // Accept both raw numbers (`45.5`) and yt-dlp's formatted `_percent_str`
    // (`  45.5%`). When the field is `NA`, derive it from the byte counts or
    // the fragment counters; reject the line only if nothing is usable.
    let raw_percent = parse_percent(parts[0]);
    if parts[0].trim().eq_ignore_ascii_case("NA")
        && downloaded == 0
        && total.is_none()
        && fragment_index.is_none()
    {
        // Not a single recognizable progress value on this line.
        return None;
    }
    let mut percent = raw_percent.unwrap_or_else(|| match total {
        Some(t) if t > 0 => (downloaded as f64 / t as f64) * 100.0,
        _ => 0.0,
    });
    if percent <= 0.0 {
        if let (Some(fi), Some(fc)) = (fragment_index, fragment_count) {
            if fc > 0 {
                percent = (fi as f64 / fc as f64) * 100.0;
            }
        }
    }

    Some(ProgressSample {
        percent: percent.clamp(0.0, 100.0),
        downloaded,
        total,
        speed_bps,
        eta_secs,
        fragment_index,
        fragment_count,
    })
}

/// Parse a yt-dlp percent field (`" 45.5%"`, `"45.5"`, `"100.0%"`). Returns
/// `None` for `NA` / empty / malformed values.
fn parse_percent(raw: &str) -> Option<f64> {
    let s = raw.trim().trim_end_matches('%').trim();
    if s.is_empty() || s.eq_ignore_ascii_case("NA") {
        return None;
    }
    s.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Extract the final file path from a `NOVAFILE|…` line.
pub fn parse_ytdlp_final_file(line: &str) -> Option<String> {
    line.strip_prefix(YTDLP_FILE_PREFIX)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Map a yt-dlp log line to a download phase, if it announces one.
pub fn parse_phase(line: &str) -> Option<Phase> {
    let l = line.trim();
    if l.starts_with("[Merger]") || l.contains("Merging formats into") {
        Some(Phase::Merging)
    } else if l.starts_with("[ExtractAudio]")
        || l.starts_with("[VideoRemuxer]")
        || l.starts_with("[VideoConvertor]")
    {
        Some(Phase::Converting)
    } else if l.starts_with("[download]") {
        Some(Phase::Downloading)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_line() {
        let s = parse_ytdlp_progress("NOVAPROG|45.5|1024|2048|NA|104857.6|9|3|10").unwrap();
        assert!((s.percent - 45.5).abs() < f64::EPSILON);
        assert_eq!(s.downloaded, 1024);
        assert_eq!(s.total, Some(2048));
        assert_eq!(s.speed_bps, Some(104857.6));
        assert_eq!(s.eta_secs, Some(9));
        assert_eq!(s.fragment_index, Some(3));
        assert_eq!(s.fragment_count, Some(10));
    }

    #[test]
    fn uses_estimate_when_total_na() {
        let s = parse_ytdlp_progress("NOVAPROG|10.0|512|NA|4096|NA|NA|NA|NA").unwrap();
        assert_eq!(s.total, Some(4096));
        assert_eq!(s.speed_bps, None);
        assert_eq!(s.eta_secs, None);
    }

    #[test]
    fn parses_percent_string_from_current_ytdlp() {
        let s = parse_ytdlp_progress("NOVAPROG|  0.1%|1024|788493|NA|NA|NA|NA|NA").unwrap();
        assert!((s.percent - 0.1).abs() < 1e-9);
        assert_eq!(s.downloaded, 1024);
        assert_eq!(s.total, Some(788493));

        let s = parse_ytdlp_progress("NOVAPROG| 66.4%|523264|788493|NA|4307028.66|0|NA|NA").unwrap();
        assert!((s.percent - 66.4).abs() < 1e-9);
        assert_eq!(s.speed_bps, Some(4307028.66));
    }

    #[test]
    fn percent_na_falls_back_to_bytes_or_fragments() {
        let s = parse_ytdlp_progress("NOVAPROG|NA|512|2048|NA|NA|NA|NA|NA").unwrap();
        assert!((s.percent - 25.0).abs() < 1e-9);
        let s = parse_ytdlp_progress("NOVAPROG|NA|0|NA|NA|NA|NA|3|10").unwrap();
        assert!((s.percent - 30.0).abs() < 1e-9);
    }

    #[test]
    fn rejects_non_progress_lines() {
        assert!(parse_ytdlp_progress("[download] Destination: x.mp4").is_none());
        assert!(parse_ytdlp_progress("NOVAPROG|broken").is_none());
    }

    #[test]
    fn final_file_line() {
        assert_eq!(
            parse_ytdlp_final_file("NOVAFILE|C:\\Videos\\a.mp4"),
            Some("C:\\Videos\\a.mp4".to_string())
        );
        assert!(parse_ytdlp_final_file("NOVAFILE|").is_none());
    }

    #[test]
    fn phases() {
        assert_eq!(parse_phase("[Merger] Merging formats into \"a.mp4\""), Some(Phase::Merging));
        assert_eq!(parse_phase("[ExtractAudio] Destination: a.m4a"), Some(Phase::Converting));
        assert_eq!(parse_phase("[download] 1.0%"), Some(Phase::Downloading));
        assert_eq!(parse_phase("random text"), None);
    }
}
