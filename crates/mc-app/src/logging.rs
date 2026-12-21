//! File logger for `%LOCALAPPDATA%\MediaConverter\logs\app.log`.
//!
//! Requirements (spec §8.2): UTF-8 without BOM, one physical line per event in the
//! format `time (ISO 8601 local with offset) | level | module | message`, rotation over
//! 2 MB through `app.log.1`..`app.log.3` under the named mutex `Local\MediaConverter.Log`.
//! If another process holds the mutex, records are still appended without rotation.

use mc_core::paths::AppPaths;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{
    CloseHandle, SYSTEMTIME, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::SystemInformation::GetSystemTime;
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime;

/// Rotate when the log file would grow beyond 2 MiB.
pub const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
/// Number of rotated generations kept (`app.log.1` .. `app.log.3`).
pub const ROTATION_GENERATIONS: u8 = 3;
/// Named mutex guarding rotation and writes (per-session `Local\`).
pub const LOG_MUTEX_NAME: &str = "Local\\MediaConverter.Log";

fn zeroed_systemtime() -> SYSTEMTIME {
    unsafe { std::mem::zeroed() }
}

fn serial_minutes(t: &SYSTEMTIME) -> i64 {
    let days = (t.wYear as i64 * 12 + (t.wMonth.saturating_sub(1)) as i64) * 31
        + t.wDay.saturating_sub(1) as i64;
    (days * 24 + t.wHour as i64) * 60 + t.wMinute as i64
}

/// Formats a local `SYSTEMTIME` and UTC offset (minutes) as ISO 8601 with offset.
pub fn format_stamp(t: &SYSTEMTIME, offset_minutes: i32) -> String {
    let sign = if offset_minutes < 0 { '-' } else { '+' };
    let abs = offset_minutes.unsigned_abs();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}:{:02}",
        t.wYear,
        t.wMonth,
        t.wDay,
        t.wHour,
        t.wMinute,
        t.wSecond,
        sign,
        abs / 60,
        abs % 60
    )
}

/// Current local time and UTC offset in minutes (DST-aware via the OS).
fn local_now() -> (SYSTEMTIME, i32) {
    let mut utc = zeroed_systemtime();
    unsafe {
        GetSystemTime(&mut utc);
    }
    let mut local = utc;
    let ok = unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) };
    if ok == 0 {
        return (utc, 0);
    }
    let offset = (serial_minutes(&local) - serial_minutes(&utc)) as i32;
    (local, offset)
}

/// Returns the current local time formatted as `YYYY-MM-DDTHH:MM:SS+HH:MM`.
pub fn now_iso8601_local() -> String {
    let (t, offset) = local_now();
    format_stamp(&t, offset)
}

fn level_name(level: log::Level) -> &'static str {
    match level {
        log::Level::Error => "ERROR",
        log::Level::Warn => "WARN",
        log::Level::Info => "INFO",
        log::Level::Debug => "DEBUG",
        log::Level::Trace => "TRACE",
    }
}

fn rotated_path(path: &Path, generation: u8) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(format!(".{generation}"));
    PathBuf::from(s)
}

/// Single-instance lock guard for the log mutex.
struct MutexGuard(isize);

impl Drop for MutexGuard {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0 as _);
            CloseHandle(self.0 as _);
        }
    }
}

/// Tries to acquire the log mutex without waiting. Returns `None` if another
/// process/thread holds it or it cannot be created.
fn try_lock_log_mutex() -> Option<MutexGuard> {
    let name: Vec<u16> = LOG_MUTEX_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if handle.is_null() {
        return None;
    }
    let wait = unsafe { WaitForSingleObject(handle, 0) };
    if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
        Some(MutexGuard(handle as isize))
    } else {
        unsafe {
            CloseHandle(handle);
        }
        None
    }
}

/// Writes application log records to a single rotating file.
#[derive(Debug, Clone)]
pub struct FileLogger {
    log_dir: PathBuf,
    log_path: PathBuf,
}

impl FileLogger {
    pub fn new(paths: &AppPaths) -> Self {
        Self {
            log_dir: paths.logs_dir.clone(),
            log_path: paths.log_file.clone(),
        }
    }

    /// Creates a logger for an explicit log file path (used by tests).
    #[cfg(test)]
    pub fn with_log_path(log_path: PathBuf) -> Self {
        let log_dir = log_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        Self { log_dir, log_path }
    }

    #[cfg(test)]
    pub fn log_path(&self) -> &Path {
        &self.log_path
    }

    /// Formats and writes one event (multi-line messages become one physical line per
    /// message line, each with the same timestamp/level/module prefix).
    pub fn log_line(&self, level: log::Level, target: &str, message: &str) {
        let stamp = now_iso8601_local();
        let normalized = message.replace("\r\n", "\n").replace('\r', "\n");
        let mut buf = String::with_capacity(message.len() + 96);
        for line in normalized.split('\n') {
            buf.push_str(&stamp);
            buf.push_str(" | ");
            buf.push_str(level_name(level));
            buf.push_str(" | ");
            buf.push_str(target);
            buf.push_str(" | ");
            buf.push_str(line);
            buf.push('\n');
        }
        self.append_bytes(buf.as_bytes());
    }

    fn append_bytes(&self, bytes: &[u8]) {
        if fs::create_dir_all(&self.log_dir).is_err() {
            return;
        }
        match try_lock_log_mutex() {
            Some(_guard) => {
                self.rotate_if_needed(bytes.len() as u64);
                self.append_raw(bytes);
            }
            None => {
                // Another instance is writing/rotating: append without rotation.
                self.append_raw(bytes);
            }
        }
    }

    fn rotate_if_needed(&self, incoming: u64) {
        let len = fs::metadata(&self.log_path).map(|m| m.len()).unwrap_or(0);
        if len == 0 || len.saturating_add(incoming) <= MAX_LOG_BYTES {
            return;
        }
        let oldest = rotated_path(&self.log_path, ROTATION_GENERATIONS);
        if let Err(e) = fs::remove_file(&oldest) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return;
            }
        }
        for gen in (1..ROTATION_GENERATIONS).rev() {
            let from = rotated_path(&self.log_path, gen);
            let to = rotated_path(&self.log_path, gen + 1);
            if let Err(e) = fs::rename(&from, &to) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    return;
                }
            }
        }
        if let Err(e) = fs::rename(&self.log_path, rotated_path(&self.log_path, 1)) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return;
            }
        }
    }

    fn append_raw(&self, bytes: &[u8]) {
        let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
        else {
            return;
        };
        let _ = file.write_all(bytes);
    }
}

static GLOBAL_LOGGER: OnceLock<FileLogger> = OnceLock::new();

struct LogBridge;

impl log::Log for LogBridge {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        if let Some(logger) = GLOBAL_LOGGER.get() {
            logger.log_line(record.level(), record.target(), &record.args().to_string());
        }
    }

    fn flush(&self) {}
}

static LOG_BRIDGE: LogBridge = LogBridge;

/// Initializes the global `log` backend writing into `paths.log_file`.
/// Safe to call multiple times; subsequent calls are ignored. Returns the log path.
pub fn init(paths: &AppPaths) -> PathBuf {
    if GLOBAL_LOGGER.set(FileLogger::new(paths)).is_ok() {
        if log::set_logger(&LOG_BRIDGE).is_ok() {
            log::set_max_level(log::LevelFilter::Info);
        }
    }
    paths.log_file.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_systemtime() -> SYSTEMTIME {
        let mut t = zeroed_systemtime();
        t.wYear = 2026;
        t.wMonth = 12;
        t.wDay = 21;
        t.wHour = 9;
        t.wMinute = 5;
        t.wSecond = 7;
        t
    }

    #[test]
    fn stamp_format_is_iso8601_with_offset() {
        assert_eq!(
            format_stamp(&sample_systemtime(), 180),
            "2026-12-21T09:05:07+03:00"
        );
        assert_eq!(
            format_stamp(&sample_systemtime(), -330),
            "2026-12-21T09:05:07-05:30"
        );
    }

    #[test]
    fn log_line_format_utf8_no_bom_and_cyrillic() {
        let dir = tempfile::tempdir().unwrap();
        let logger = FileLogger::with_log_path(dir.path().join("logs").join("app.log"));
        logger.log_line(log::Level::Info, "mc_app::test", "Привет, мир");
        logger.log_line(log::Level::Warn, "mc_app::test", "line1\nline2");
        let bytes = fs::read(logger.log_path()).unwrap();
        assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        let text = String::from_utf8(bytes).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        let parts: Vec<&str> = lines[0].splitn(4, " | ").collect();
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[1], "INFO");
        assert_eq!(parts[2], "mc_app::test");
        assert_eq!(parts[3], "Привет, мир");
        // Timestamp: YYYY-MM-DDTHH:MM:SS+HH:MM
        let ts = parts[0];
        assert_eq!(ts.len(), 25);
        assert_eq!(&ts[4..5], "-");
        assert_eq!(&ts[10..11], "T");
        assert!(ts.ends_with(":00") || ts.ends_with(":30") || ts.ends_with(":45"));
        assert_eq!(lines[1].splitn(4, " | ").nth(3), Some("line1"));
        assert_eq!(lines[2].splitn(4, " | ").nth(3), Some("line2"));
    }

    #[test]
    fn rotation_keeps_three_generations() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.log");
        let logger = FileLogger::with_log_path(path.clone());
        // Three small generations already present.
        fs::write(rotated_path(&path, 1), b"gen1").unwrap();
        fs::write(rotated_path(&path, 2), b"gen2").unwrap();
        fs::write(rotated_path(&path, 3), b"gen3").unwrap();
        // Current log is already above the limit.
        let big = vec![b'x'; (MAX_LOG_BYTES as usize) + 10];
        fs::write(&path, &big).unwrap();
        logger.log_line(log::Level::Info, "mc_app", "after rotation");
        assert_eq!(fs::read(rotated_path(&path, 1)).unwrap(), big);
        assert_eq!(fs::read(rotated_path(&path, 2)).unwrap(), b"gen1");
        assert_eq!(fs::read(rotated_path(&path, 3)).unwrap(), b"gen2");
        let current = fs::read_to_string(&path).unwrap();
        assert!(current.contains("after rotation"));
        assert!(current.len() < 1024);
        // A small log below the threshold is not rotated.
        let before = fs::read_to_string(&path).unwrap();
        logger.log_line(log::Level::Info, "mc_app", "small addition");
        let after = fs::read_to_string(&path).unwrap();
        assert!(after.starts_with(&before));
        assert_eq!(fs::read(rotated_path(&path, 1)).unwrap(), big);
    }
}
