//! Application directories, filesystem abstraction and long-path helpers.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Application data directories (normally `%LOCALAPPDATA%\MediaConverter`).
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub engine_info: PathBuf,
    pub log_file: PathBuf,
}

impl AppPaths {
    pub fn new(data_dir: PathBuf) -> Self {
        let logs_dir = data_dir.join("logs");
        let engine_info = data_dir.join("engine-info.json");
        let log_file = logs_dir.join("app.log");
        AppPaths { data_dir, logs_dir, engine_info, log_file }
    }

    /// Builds the standard layout under `<local_app_data>\MediaConverter`.
    pub fn from_local_app_data(local_app_data: &Path) -> Self {
        Self::new(local_app_data.join("MediaConverter"))
    }
}

/// Result of an atomic no-overwrite rename.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameOutcome {
    Ok,
    AlreadyExists,
}

/// Filesystem operations used by the core (abstracted for unit tests).
pub trait FsOps: Send + Sync {
    /// Whether a file or directory exists at `path` (case-insensitive on Windows).
    fn exists(&self, path: &Path) -> bool;
    fn is_dir(&self, path: &Path) -> bool;
    /// Atomically renames `from` to `to`; never overwrites an existing destination.
    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<RenameOutcome>;
    /// Removes a file; missing files are not an error.
    fn remove_file(&self, path: &Path) -> io::Result<()>;
    /// Writes `bytes` to `path` atomically (temp file in the same directory + replace).
    fn atomic_write_replace(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    /// Writes a regular file at `path` directly (used for temp files written before a
    /// no-overwrite rename, e.g. the subtitle sidecar).
    fn write_file(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    fn create_dir_all(&self, path: &Path) -> io::Result<()>;
}

/// Case-folding key used for name collision checks (Windows semantics, case-insensitive).
pub fn name_key(name: &OsStr) -> String {
    name.to_string_lossy().to_lowercase()
}

/// Converts an absolute path to the extended-length (`\\?\`) form.
/// Already-verbatim paths and relative paths are returned unchanged.
pub fn to_verbatim(path: &Path) -> PathBuf {
    let s = path.as_os_str().to_string_lossy();
    if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") {
        return path.to_path_buf();
    }
    if let Some(rest) = s.strip_prefix(r"\\") {
        // UNC path: \\server\share -> \\?\UNC\server\share
        return PathBuf::from(format!(r"\\?\UNC\{rest}"));
    }
    if s.len() >= 2 && s.as_bytes()[1] == b':' && path.is_absolute() {
        return PathBuf::from(format!(r"\\?\{s}"));
    }
    path.to_path_buf()
}

/// Returns the argument form of a path for FFmpeg: extended-length form for long paths.
pub fn arg_path(path: &Path) -> OsString {
    use std::os::windows::ffi::OsStrExt;
    let units = path.as_os_str().encode_wide().count();
    if units >= 240 {
        to_verbatim(path).into_os_string()
    } else {
        path.as_os_str().to_os_string()
    }
}

/// In-memory filesystem for unit tests (case-insensitive names, forward-slash normalized keys).
#[derive(Default)]
pub struct MemFs {
    inner: Mutex<MemFsInner>,
}

#[derive(Default)]
struct MemFsInner {
    entries: HashMap<String, MemEntry>,
    next_temp: u64,
}

#[derive(Clone)]
struct MemEntry {
    path: PathBuf,
    is_dir: bool,
    #[allow(dead_code)]
    bytes: Vec<u8>,
}

fn mem_key(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/").to_lowercase();
    s.trim_end_matches('/').to_string()
}

impl MemFs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Test helper: inserts a file (creating parent directories implicitly).
    pub fn add_file(&self, path: impl AsRef<Path>) {
        let mut g = self.inner.lock().unwrap();
        let path = path.as_ref().to_path_buf();
        g.entries.insert(mem_key(&path), MemEntry { path, is_dir: false, bytes: Vec::new() });
    }

    pub fn add_dir(&self, path: impl AsRef<Path>) {
        let mut g = self.inner.lock().unwrap();
        let path = path.as_ref().to_path_buf();
        g.entries.insert(mem_key(&path), MemEntry { path, is_dir: true, bytes: Vec::new() });
    }

    pub fn names_in(&self, dir: &Path) -> Vec<String> {
        let g = self.inner.lock().unwrap();
        let d = mem_key(dir);
        g.entries
            .iter()
            .filter_map(|(k, e)| {
                let parent = k.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
                if parent == d {
                    Some(e.path.file_name().unwrap_or_default().to_string_lossy().into_owned())
                } else {
                    None
                }
            })
            .collect()
    }
}

impl FsOps for MemFs {
    fn exists(&self, path: &Path) -> bool {
        let g = self.inner.lock().unwrap();
        let key = mem_key(path);
        if g.entries.contains_key(&key) {
            return true;
        }
        // Treat a path as existing if it is an implicit parent directory of an entry.
        let prefix = format!("{key}/");
        g.entries.keys().any(|k| k.starts_with(&prefix))
    }

    fn is_dir(&self, path: &Path) -> bool {
        let g = self.inner.lock().unwrap();
        let key = mem_key(path);
        if let Some(e) = g.entries.get(&key) {
            return e.is_dir;
        }
        let prefix = format!("{key}/");
        g.entries.keys().any(|k| k.starts_with(&prefix))
    }

    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<RenameOutcome> {
        let mut g = self.inner.lock().unwrap();
        let from_key = mem_key(from);
        let to_key = mem_key(to);
        let Some(entry) = g.entries.get(&from_key).cloned() else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "source missing"));
        };
        if g.entries.contains_key(&to_key) {
            return Ok(RenameOutcome::AlreadyExists);
        }
        g.entries.remove(&from_key);
        g.entries.insert(to_key, MemEntry { path: to.to_path_buf(), ..entry });
        Ok(RenameOutcome::Ok)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        let mut g = self.inner.lock().unwrap();
        g.entries.remove(&mem_key(path));
        Ok(())
    }

    fn atomic_write_replace(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut g = self.inner.lock().unwrap();
        g.next_temp += 1;
        g.entries.insert(
            mem_key(path),
            MemEntry { path: path.to_path_buf(), is_dir: false, bytes: bytes.to_vec() },
        );
        Ok(())
    }

    fn write_file(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.atomic_write_replace(path, bytes)
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        self.add_dir(path);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_paths_layout() {
        let p = AppPaths::from_local_app_data(Path::new(r"C:\Users\u\AppData\Local"));
        assert_eq!(p.data_dir, PathBuf::from(r"C:\Users\u\AppData\Local\MediaConverter"));
        assert_eq!(p.log_file, PathBuf::from(r"C:\Users\u\AppData\Local\MediaConverter\logs\app.log"));
        assert_eq!(p.engine_info, PathBuf::from(r"C:\Users\u\AppData\Local\MediaConverter\engine-info.json"));
    }

    #[test]
    fn verbatim_paths() {
        assert_eq!(to_verbatim(Path::new(r"C:\a\b")), PathBuf::from(r"\\?\C:\a\b"));
        assert_eq!(to_verbatim(Path::new(r"\\srv\share\x")), PathBuf::from(r"\\?\UNC\srv\share\x"));
        assert_eq!(to_verbatim(Path::new(r"\\?\C:\a")), PathBuf::from(r"\\?\C:\a"));
        assert_eq!(to_verbatim(Path::new(r"rel\path")), PathBuf::from(r"rel\path"));
        let long = format!(r"C:\{}\file.mp4", "d".repeat(300));
        assert_eq!(arg_path(Path::new(&long)), OsString::from(format!(r"\\?\{}", long)));
        assert_eq!(arg_path(Path::new(r"C:\a.mp4")), OsString::from(r"C:\a.mp4"));
    }

    #[test]
    fn memfs_case_insensitive_and_no_overwrite() {
        let fs = MemFs::new();
        fs.add_file(r"C:\d\A.txt");
        assert!(fs.exists(Path::new(r"C:\d\a.TXT")));
        fs.add_file(r"C:\d\b.part");
        assert_eq!(fs.rename_noreplace(Path::new(r"C:\d\b.part"), Path::new(r"C:\D\A.TXT")).unwrap(), RenameOutcome::AlreadyExists);
        assert_eq!(fs.rename_noreplace(Path::new(r"C:\d\b.part"), Path::new(r"C:\d\c.txt")).unwrap(), RenameOutcome::Ok);
        assert!(!fs.exists(Path::new(r"C:\d\b.part")));
        assert!(fs.exists(Path::new(r"C:\d\c.txt")));
        assert!(fs.is_dir(Path::new(r"C:\d")));
    }
}
