//! Download orchestration: queue scheduling, pause/resume/cancel, conflict
//! resolution, and the two engines (yt-dlp process / native HTTP).

pub mod manager;
pub mod ytdlp;
