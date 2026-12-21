//! MediaConverter core library: formats, probing, planning, FFmpeg argument
//! construction, naming, subtitles, progress parsing, engine verification and the
//! sequential conversion queue. All OS interaction goes through the traits in
//! [`runner`] and [`paths`] so the logic is unit-testable without FFmpeg.

pub mod args;
pub mod engine;
pub mod error;
pub mod formats;
pub mod i18n;
pub mod naming;
pub mod paths;
pub mod plan;
pub mod probe;
pub mod progress;
pub mod queue;
pub mod runner;
pub mod subtitles;

/// Application version reported by `--version` and recorded in `engine-info.json`.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Application name used for window titles and messages.
pub const APP_NAME: &str = "MediaConverter";
