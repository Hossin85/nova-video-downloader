//! nova-core — the core library of NOVA Video Downloader.
//!
//! This crate contains every piece of logic that does **not** depend on the
//! GUI framework, so it can be built and unit-tested on any platform:
//!
//! * [`security`]  — URL validation, Windows-safe filenames, path confinement.
//! * [`formats`]   — video/audio format model, quality presets, yt-dlp
//!   format selectors and lossless container rules.
//! * [`extractor`] — parsing of `yt-dlp -J` JSON into [`extractor::VideoInfo`].
//! * [`progress`]  — parsing of yt-dlp progress-template output lines.
//! * [`downloader`] — the native HTTP download engine (resume, multi
//!   connections, speed limiting) plus the yt-dlp argument builder.
//! * [`database`]  — SQLite schema, download history repository, key/value
//!   settings store, engine registry.
//! * [`settings`]  — the application settings model with defaults.
//! * [`utils`]     — formatting helpers (bytes, speed, ETA), time and ids.

pub mod database;
pub mod downloader;
pub mod error;
pub mod extractor;
pub mod formats;
pub mod progress;
pub mod security;
pub mod settings;
pub mod utils;

pub use error::{NovaError, Result};
