//! Download engine: cancellation, rate limiting, engine routing, yt-dlp
//! argument building and the native HTTP downloader.

pub mod args;
pub mod cancel;
pub mod checkpoint;
pub mod http;
pub mod plan;
pub mod rate_limit;

pub use args::{build_ytdlp_args, format_rate, selector_with_audio_lang, SubtitleMode, YtDlpPlan};
pub use cancel::CancelToken;
pub use http::{run_http_download, HttpDownloadResult, HttpDownloadSpec};
pub use plan::{choose_engine, will_remux, Engine};
pub use rate_limit::RateLimiter;
