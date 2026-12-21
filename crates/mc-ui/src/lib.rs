//! MediaConverter egui user interface: settings dialog, progress window and the
//! root eframe application. The UI never calls FFmpeg or touches the file system
//! directly (opening a folder goes through a callback supplied by `mc-app`).

pub mod app;
pub mod fmt;
pub mod fonts;
pub mod progress_view;
pub mod settings_view;
