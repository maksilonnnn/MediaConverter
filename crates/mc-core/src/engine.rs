//! FFmpeg engine management: `engine.lock.json`, SHA-256 verification with a metadata
//! cache, version/capability checks, `engine-info.json` persistence and diagnostic
//! detection of external FFmpeg installations (never used for conversion).

use crate::i18n::Lang;
use crate::paths::FsOps;
use crate::runner::{run_capture, CancelFlag, ProcessApi};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Version of the `engine-info.json` format written by this build.
pub const ENGINE_INFO_SCHEMA: u32 = 1;

const VERSION_TIMEOUT: Duration = Duration::from_secs(10);
const CAPABILITY_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct EngineLock {
    pub schema: u32,
    pub ffmpeg_version: String,
    pub version_major_minor: String,
    pub build_date: String,
    pub source_url: String,
    pub source_commit: String,
    pub license: String,
    pub archive: LockArchive,
    pub files: BTreeMap<String, LockFile>,
    pub required: RequiredCapabilities,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct LockArchive {
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct LockFile {
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct RequiredCapabilities {
    #[serde(default)]
    pub encoders: Vec<String>,
    #[serde(default)]
    pub muxers: Vec<String>,
    #[serde(default)]
    pub filters: Vec<String>,
    #[serde(default)]
    pub configuration: Vec<String>,
}

/// Cached per-file verification data stored in `engine-info.json`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct CachedFile {
    pub sha256: String,
    pub size: u64,
    /// Last modification time as milliseconds since the Unix epoch.
    pub modified_ms: u64,
}

/// Diagnostic record about an external FFmpeg found on the machine.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct ExternalFfmpeg {
    pub path: String,
    pub version: String,
}

/// Contents of `%LOCALAPPDATA%\MediaConverter\engine-info.json`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct EngineInfo {
    #[serde(default)]
    pub schema: u32,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub menu_lang: String,
    #[serde(default)]
    pub exe_path: String,
    #[serde(default)]
    pub registered_extensions: Vec<String>,
    #[serde(default)]
    pub first_launch_pending: bool,
    #[serde(default)]
    pub capabilities_ok: bool,
    #[serde(default)]
    pub ffmpeg_version: String,
    #[serde(default)]
    pub verified_at: String,
    #[serde(default)]
    pub files: BTreeMap<String, CachedFile>,
    #[serde(default)]
    pub external_ffmpeg: Option<ExternalFfmpeg>,
}

impl Default for EngineInfo {
    fn default() -> Self {
        EngineInfo {
            schema: ENGINE_INFO_SCHEMA,
            app_version: String::new(),
            menu_lang: String::new(),
            exe_path: String::new(),
            registered_extensions: Vec::new(),
            first_launch_pending: true,
            capabilities_ok: false,
            ffmpeg_version: String::new(),
            verified_at: String::new(),
            files: BTreeMap::new(),
            external_ffmpeg: None,
        }
    }
}

impl EngineInfo {
    /// Fills engine-related fields from a successful probe; keeps registration fields.
    pub fn apply_probe(&mut self, probe: &EngineProbeResult, app_version: &str, verified_at: &str, first_launch_pending: bool) {
        self.schema = ENGINE_INFO_SCHEMA;
        self.app_version = app_version.to_string();
        self.first_launch_pending = first_launch_pending;
        self.capabilities_ok = probe.capabilities_ok;
        self.ffmpeg_version = probe.ffmpeg_version_line.clone();
        self.verified_at = verified_at.to_string();
        self.files = probe.files.clone();
    }
}

/// Reads and validates `engine.lock.json` from `exe_dir`.
pub fn load_engine_lock(exe_dir: &Path) -> Result<EngineLock, EngineError> {
    let path = exe_dir.join("engine.lock.json");
    let text = std::fs::read_to_string(&path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            EngineError::LockMissing(path.clone())
        } else {
            EngineError::LockInvalid(format!("{}: {e}", path.display()))
        }
    })?;
    let lock: EngineLock = serde_json::from_str(&text)
        .map_err(|e| EngineError::LockInvalid(format!("{}: {e}", path.display())))?;
    if lock.schema != 1 {
        return Err(EngineError::LockInvalid(format!("unsupported lock schema {}", lock.schema)));
    }
    for required in ["ffmpeg.exe", "ffprobe.exe"] {
        if !lock.files.contains_key(required) {
            return Err(EngineError::LockInvalid(format!("lock file does not list {required}")));
        }
    }
    Ok(lock)
}

/// Paths of the bundled engine binaries for a given installation directory.
pub fn engine_binary_paths(exe_dir: &Path) -> (PathBuf, PathBuf) {
    let dir = exe_dir.join("engine");
    (dir.join("ffmpeg.exe"), dir.join("ffprobe.exe"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineProbeResult {
    pub ffmpeg_path: PathBuf,
    pub ffprobe_path: PathBuf,
    pub ffmpeg_version_line: String,
    pub ffprobe_version_line: String,
    pub files: BTreeMap<String, CachedFile>,
    pub capabilities_ok: bool,
    /// True when at least one binary had to be hashed (cache miss or forced full check).
    pub full_hash_performed: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("engine.lock.json not found: {0}")]
    LockMissing(PathBuf),
    #[error("engine.lock.json is invalid: {0}")]
    LockInvalid(String),
    #[error("engine binary is missing: {0}")]
    BinaryMissing(String),
    #[error("engine binary {file} failed integrity check (expected {expected}, got {actual})")]
    HashMismatch { file: String, expected: String, actual: String },
    #[error("engine binary {file} has unexpected size {actual} (expected {expected})")]
    SizeMismatch { file: String, expected: u64, actual: u64 },
    #[error("could not read engine binary {file}: {message}")]
    Io { file: String, message: String },
    #[error("could not run {program}: {message}")]
    Process { program: String, message: String },
    #[error("version check failed for {program}: {detail}")]
    VersionCheck { program: String, detail: String },
    #[error("required engine capability is missing: {kind} '{name}'")]
    MissingCapability { kind: &'static str, name: String },
}

/// Computes the lower-case hex SHA-256 of a file by streaming.
pub fn sha256_file(path: &Path) -> io::Result<(String, u64)> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(hex, "{b:02x}");
    }
    Ok((hex, total))
}

fn modified_ms(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn verify_binaries(
    exe_dir: &Path,
    lock: &EngineLock,
    cached: Option<&EngineInfo>,
    force_full_hash: bool,
) -> Result<(BTreeMap<String, CachedFile>, bool), EngineError> {
    let mut files = BTreeMap::new();
    let mut full_hash = false;
    for (name, expected) in &lock.files {
        let path = exe_dir.join("engine").join(name);
        let meta = std::fs::metadata(&path).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                EngineError::BinaryMissing(format!("{}", path.display()))
            } else {
                EngineError::Io { file: name.clone(), message: e.to_string() }
            }
        })?;
        if !meta.is_file() {
            return Err(EngineError::BinaryMissing(format!("{}", path.display())));
        }
        let size = meta.len();
        let mtime = modified_ms(&meta);
        let cached_entry = cached.and_then(|c| c.files.get(name));
        let cache_usable = !force_full_hash
            && cached_entry
                .map(|c| c.size == size && c.modified_ms == mtime && c.sha256 == expected.sha256)
                .unwrap_or(false);
        if cache_usable {
            let c = cached_entry.unwrap();
            files.insert(name.clone(), c.clone());
            continue;
        }
        full_hash = true;
        let (sha, actual_size) = sha256_file(&path).map_err(|e| EngineError::Io { file: name.clone(), message: e.to_string() })?;
        if actual_size != expected.size {
            return Err(EngineError::SizeMismatch { file: name.clone(), expected: expected.size, actual: actual_size });
        }
        if !sha.eq_ignore_ascii_case(&expected.sha256) {
            return Err(EngineError::HashMismatch {
                file: name.clone(),
                expected: expected.sha256.clone(),
                actual: sha,
            });
        }
        files.insert(name.clone(), CachedFile { sha256: sha, size, modified_ms: mtime });
    }
    Ok((files, full_hash))
}

/// Extracts the version token from a `ffmpeg -version` style first line
/// (`ffmpeg version 9.1-essentials_build-www.gyan.dev Copyright ...`).
pub fn version_token(first_line: &str) -> Option<&str> {
    let mut words = first_line.split_whitespace();
    while let Some(w) = words.next() {
        if w == "version" {
            return words.next();
        }
    }
    None
}

/// Checks that `token` starts with `major_minor` and continues with a non-digit separator.
pub fn version_matches(token: &str, major_minor: &str) -> bool {
    match token.strip_prefix(major_minor) {
        Some(rest) => rest.chars().next().map(|c| !c.is_ascii_digit()).unwrap_or(true),
        None => false,
    }
}

/// Parses `ffmpeg -encoders` output into encoder names.
/// Real lines look like ` V....D libx264              libx264 H.264 ...`.
pub fn parse_encoders(output: &str) -> HashSet<String> {
    let mut set = HashSet::new();
    for line in output.lines() {
        let mut tokens = line.split_whitespace();
        let Some(flags) = tokens.next() else { continue };
        let Some(name) = tokens.next() else { continue };
        if name == "=" {
            continue;
        }
        if flags.len() == 6 && flags.chars().all(|c| c.is_ascii_uppercase() || c == '.') {
            set.insert(name.to_string());
        }
    }
    set
}

/// Parses `ffmpeg -muxers` output into muxer names.
/// Real lines look like `  E   mp4             MP4 ...` or ` DE  mov ...`.
pub fn parse_muxers(output: &str) -> HashSet<String> {
    let mut set = HashSet::new();
    for line in output.lines() {
        let mut tokens = line.split_whitespace();
        let Some(flags) = tokens.next() else { continue };
        let Some(name) = tokens.next() else { continue };
        if name == "=" {
            continue;
        }
        if (1..=3).contains(&flags.len())
            && flags.chars().all(|c| matches!(c, 'D' | 'E' | 'd'))
        {
            set.insert(name.to_string());
        }
    }
    set
}

/// Parses `ffmpeg -filters` output into filter names.
/// Real lines look like ` .. scale             V->V       Scale the input ...`;
/// flags are 1–3 chars from `T`, `S`, `C`, `.` (dotted lines are valid filters).
pub fn parse_filters(output: &str) -> HashSet<String> {
    let mut set = HashSet::new();
    for line in output.lines() {
        let mut tokens = line.split_whitespace();
        let Some(flags) = tokens.next() else { continue };
        let Some(name) = tokens.next() else { continue };
        if name == "=" {
            continue;
        }
        if (1..=3).contains(&flags.len())
            && flags.chars().all(|c| matches!(c, 'T' | 'S' | 'C' | '.'))
        {
            let clean = name.trim_end_matches("->");
            if !clean.is_empty() {
                set.insert(clean.to_string());
            }
        }
    }
    set
}

fn run_tool(
    api: &dyn ProcessApi,
    program: &Path,
    args: &[&str],
    cwd: Option<&Path>,
    timeout: Duration,
) -> Result<String, EngineError> {
    let args: Vec<std::ffi::OsString> = args.iter().map(std::ffi::OsString::from).collect();
    let cancel = CancelFlag::new();
    let outcome = run_capture(api, program, &args, cwd, &cancel, Some(timeout)).map_err(|e| {
        EngineError::Process { program: program.display().to_string(), message: e.to_string() }
    })?;
    if outcome.timed_out {
        return Err(EngineError::VersionCheck {
            program: program.display().to_string(),
            detail: "process timed out".to_string(),
        });
    }
    if outcome.exit_code != Some(0) {
        return Err(EngineError::VersionCheck {
            program: program.display().to_string(),
            detail: format!("exit code {:?}: {}", outcome.exit_code, outcome.stderr_string().trim()),
        });
    }
    Ok(outcome.stdout_string())
}

/// Runs the full engine verification (integrity, version/configuration, capabilities).
///
/// When `force_full_hash` is false and the optional cache from `engine-info.json` matches
/// file size and modification time, SHA-256 values are reused instead of re-hashing.
pub fn probe_engine(
    api: &dyn ProcessApi,
    exe_dir: &Path,
    lock: &EngineLock,
    cached: Option<&EngineInfo>,
    force_full_hash: bool,
) -> Result<EngineProbeResult, EngineError> {
    let (ffmpeg_path, ffprobe_path) = engine_binary_paths(exe_dir);
    for (label, p) in [("ffmpeg.exe", &ffmpeg_path), ("ffprobe.exe", &ffprobe_path)] {
        if !p.is_file() {
            return Err(EngineError::BinaryMissing(format!("{label}: {}", p.display())));
        }
    }
    let (files, full_hash_performed) = verify_binaries(exe_dir, lock, cached, force_full_hash)?;

    // Version and build configuration from ffmpeg -version / ffprobe -version.
    let ffmpeg_out = run_tool(api, &ffmpeg_path, &["-version"], Some(exe_dir), VERSION_TIMEOUT)?;
    let ffprobe_out = run_tool(api, &ffprobe_path, &["-version"], Some(exe_dir), VERSION_TIMEOUT)?;
    let ffmpeg_first = ffmpeg_out.lines().next().unwrap_or("").trim().to_string();
    let ffprobe_first = ffprobe_out.lines().next().unwrap_or("").trim().to_string();
    let ffmpeg_tok = version_token(&ffmpeg_first).unwrap_or("");
    let ffprobe_tok = version_token(&ffprobe_first).unwrap_or("");
    if !version_matches(ffmpeg_tok, &lock.version_major_minor) {
        return Err(EngineError::VersionCheck {
            program: "ffmpeg.exe".to_string(),
            detail: format!(
                "expected version {}, got '{}'",
                lock.version_major_minor, ffmpeg_tok
            ),
        });
    }
    if !version_matches(ffprobe_tok, &lock.version_major_minor) {
        return Err(EngineError::VersionCheck {
            program: "ffprobe.exe".to_string(),
            detail: format!(
                "expected version {}, got '{}'",
                lock.version_major_minor, ffprobe_tok
            ),
        });
    }
    let config_ok = ffmpeg_out
        .lines()
        .any(|l| l.trim_start().starts_with("configuration:"));
    if !config_ok {
        return Err(EngineError::VersionCheck {
            program: "ffmpeg.exe".to_string(),
            detail: "build configuration line is missing".to_string(),
        });
    }
    for flag in &lock.required.configuration {
        if !ffmpeg_out.contains(flag) {
            return Err(EngineError::MissingCapability { kind: "configuration", name: flag.clone() });
        }
    }

    // Capability lists.
    let encoders_out = run_tool(api, &ffmpeg_path, &["-hide_banner", "-encoders"], Some(exe_dir), CAPABILITY_TIMEOUT)?;
    let encoders = parse_encoders(&encoders_out);
    for name in &lock.required.encoders {
        if !encoders.contains(name) {
            return Err(EngineError::MissingCapability { kind: "encoder", name: name.clone() });
        }
    }
    let muxers_out = run_tool(api, &ffmpeg_path, &["-hide_banner", "-muxers"], Some(exe_dir), CAPABILITY_TIMEOUT)?;
    let muxers = parse_muxers(&muxers_out);
    for name in &lock.required.muxers {
        if !muxers.contains(name) {
            return Err(EngineError::MissingCapability { kind: "muxer", name: name.clone() });
        }
    }
    let filters_out = run_tool(api, &ffmpeg_path, &["-hide_banner", "-filters"], Some(exe_dir), CAPABILITY_TIMEOUT)?;
    let filters = parse_filters(&filters_out);
    for name in &lock.required.filters {
        if !filters.contains(name) {
            return Err(EngineError::MissingCapability { kind: "filter", name: name.clone() });
        }
    }

    Ok(EngineProbeResult {
        ffmpeg_path,
        ffprobe_path,
        ffmpeg_version_line: ffmpeg_first,
        ffprobe_version_line: ffprobe_first,
        files,
        capabilities_ok: true,
        full_hash_performed,
    })
}

/// Reads `engine-info.json`. Missing, unreadable or corrupted files are treated as absent
/// cache (a warning is logged for corruption) and recreated by the next verification.
pub fn read_engine_info(path: &Path) -> Option<EngineInfo> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            log::warn!("engine-info.json unreadable ({}): {e}", path.display());
            return None;
        }
    };
    match serde_json::from_str::<EngineInfo>(&text) {
        Ok(info) if info.schema == ENGINE_INFO_SCHEMA => Some(info),
        Ok(info) => {
            log::warn!("engine-info.json has unsupported schema {}; treating as absent", info.schema);
            None
        }
        Err(e) => {
            log::warn!("engine-info.json is corrupted ({e}); treating as absent");
            None
        }
    }
}

/// Atomically writes `engine-info.json` (temp file in the same folder + replace).
pub fn write_engine_info(fs: &dyn FsOps, path: &Path, info: &EngineInfo) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs.create_dir_all(parent)?;
    }
    let mut data = serde_json::to_vec_pretty(info)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    data.push(b'\n');
    fs.atomic_write_replace(path, &data)
}

/// Returns whether a cached `engine-info.json` permits skipping SHA-256 recomputation for
/// the normal (non-forced) verification path.
pub fn cache_allows_fast_check(info: &EngineInfo) -> bool {
    info.capabilities_ok && !info.first_launch_pending && info.schema == ENGINE_INFO_SCHEMA
}

/// Attempts to reuse a cached, successful engine verification without spawning any
/// subprocesses or hashing binaries.
///
/// The cached record is accepted only when it allows the fast check (successful
/// capabilities, schema match, not first launch) and every locked binary still has the
/// same size, modification time and expected digest. Any mismatch or missing data returns
/// `None` so the caller can fall back to the full [`probe_engine`] path.
pub fn fast_probe_from_cache(
    exe_dir: &Path,
    lock: &EngineLock,
    cached: Option<&EngineInfo>,
) -> Option<EngineProbeResult> {
    let info = cached?;
    if !cache_allows_fast_check(info) || info.files.is_empty() || info.ffmpeg_version.is_empty() {
        return None;
    }
    let (ffmpeg_path, ffprobe_path) = engine_binary_paths(exe_dir);
    for path in [&ffmpeg_path, &ffprobe_path] {
        if !path.is_file() {
            return None;
        }
    }
    for (name, expected) in &lock.files {
        let entry = info.files.get(name)?;
        if entry.size != expected.size
            || !entry.sha256.eq_ignore_ascii_case(&expected.sha256)
        {
            return None;
        }
        let path = exe_dir.join("engine").join(name);
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() != entry.size || modified_ms(&meta) != entry.modified_ms {
            return None;
        }
    }
    Some(EngineProbeResult {
        ffmpeg_path,
        ffprobe_path,
        ffmpeg_version_line: info.ffmpeg_version.clone(),
        ffprobe_version_line: info.ffmpeg_version.clone(),
        files: info.files.clone(),
        capabilities_ok: true,
        full_hash_performed: false,
    })
}

/// Detects an external FFmpeg installation for diagnostics only (PATH + common folders).
/// The bundled engine is never replaced by it.
pub fn detect_external_ffmpeg(
    api: &dyn ProcessApi,
    our_ffmpeg: &Path,
    path_env: Option<&OsStr>,
    extra_candidates: &[PathBuf],
) -> Option<ExternalFfmpeg> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = path_env {
        for dir in std::env::split_paths(p) {
            if !dir.as_os_str().is_empty() {
                candidates.push(dir.join("ffmpeg.exe"));
            }
        }
    }
    let mut typical: Vec<PathBuf> = vec![PathBuf::from(r"C:\ffmpeg\bin\ffmpeg.exe")];
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        typical.push(PathBuf::from(pf).join(r"ffmpeg\bin\ffmpeg.exe"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        typical.push(PathBuf::from(&local).join(r"Microsoft\WinGet\Links\ffmpeg.exe"));
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        typical.push(PathBuf::from(&profile).join(r"scoop\shims\ffmpeg.exe"));
    }
    if let Some(pd) = std::env::var_os("ProgramData") {
        typical.push(PathBuf::from(pd).join(r"chocolatey\bin\ffmpeg.exe"));
    }
    candidates.extend(typical);
    candidates.extend(extra_candidates.iter().cloned());

    let our_key = our_ffmpeg.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    let mut seen = HashSet::new();
    for cand in candidates {
        let key = cand.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
        if key == our_key || !seen.insert(key) {
            continue;
        }
        if !cand.is_file() {
            continue;
        }
        let cancel = CancelFlag::new();
        let args = [std::ffi::OsString::from("-version")];
        let Ok(outcome) = run_capture(api, &cand, &args, None, &cancel, Some(Duration::from_secs(5))) else {
            continue;
        };
        if outcome.exit_code == Some(0) && !outcome.timed_out {
            let first = outcome.stdout_string().lines().next().unwrap_or("").trim().to_string();
            if first.to_ascii_lowercase().contains("ffmpeg version") {
                log::info!("external FFmpeg detected for diagnostics only: {} ({first})", cand.display());
                return Some(ExternalFfmpeg { path: cand.to_string_lossy().into_owned(), version: first });
            }
        }
    }
    None
}

/// Default list of supported extensions recorded in `engine-info.json`.
pub fn all_supported_extensions() -> Vec<String> {
    crate::formats::EXTENSIONS.iter().map(|e| e.ext.to_string()).collect()
}

/// Records the menu language code ("ru"/"en") in engine info.
pub fn menu_lang_code(lang: Lang) -> &'static str {
    lang.code()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_token_and_matching() {
        assert_eq!(
            version_token("ffmpeg version 9.1-essentials_build-www.gyan.dev Copyright (c) 2000-2026"),
            Some("9.1-essentials_build-www.gyan.dev")
        );
        assert_eq!(version_token("no token here"), None);
        assert!(version_matches("9.1-essentials_build-www.gyan.dev", "9.1"));
        assert!(version_matches("9.1", "9.1"));
        assert!(!version_matches("9.10-essentials", "9.1"));
        assert!(!version_matches("8.0-essentials", "9.1"));
        assert_eq!(version_token("ffprobe version 9.1-essentials_build-www.gyan.dev Copyright"), Some("9.1-essentials_build-www.gyan.dev"));
    }

    #[test]
    fn parses_capability_lists_from_real_ffmpeg_format() {
        let enc = "Encoders:\n V..... = Video\n A..... = Audio\n S..... = Subtitle\n ------ \n V....D libx264              libx264 H.264\n A....D aac                  AAC\n A....D libmp3lame           libmp3lame\n";
        let set = parse_encoders(enc);
        assert!(set.contains("libx264") && set.contains("aac") && set.contains("libmp3lame"));
        assert!(!set.contains("Video") && !set.contains("Encoders:") && !set.contains("------") && !set.contains("="));
        assert_eq!(set.len(), 3);
        let mux = "Formats:\n D.. = Demuxing supported\n .E. = Muxing supported\n ..d = Is a device\n ---\n  E   mp4             MP4\n  E  matroska        Matroska\n DE  mov             QuickTime\n";
        let set = parse_muxers(mux);
        assert!(set.contains("mp4") && set.contains("matroska") && set.contains("mov"));
        assert!(!set.contains("formats:") && !set.contains("E") && !set.contains("=") && set.len() == 3);
        let flt = "Filters:\n  T.. = Timeline support\n  .S. = Slice threading\n  ..C = Command support\n  A = Audio input/output\n  V = Video input/output\n  | = Source or sink filter\n  ------\n .. scale             V->V       Scale the input video\n TS palettegen        V->V       Generate palette\n .S fps               V->V       FPS\n";
        let set = parse_filters(flt);
        assert!(set.contains("scale") && set.contains("palettegen") && set.contains("fps"));
        assert!(!set.contains("Filters:") && !set.contains("=") && set.len() == 3);
    }

    #[test]
    fn engine_lock_file_parses() {
        let text = include_str!("../../../engine.lock.json");
        let lock: EngineLock = serde_json::from_str(text).unwrap();
        assert_eq!(lock.schema, 1);
        assert_eq!(lock.version_major_minor, "9.1");
        assert!(lock.files.contains_key("ffmpeg.exe"));
        assert!(lock.files.contains_key("ffprobe.exe"));
        assert!(lock.required.encoders.contains(&"libx264".to_string()));
        assert!(lock.required.muxers.contains(&"webp".to_string()));
        assert!(lock.required.filters.contains(&"palettegen".to_string()));
        assert!(lock.required.configuration.contains(&"--enable-gpl".to_string()));
        assert_eq!(lock.files["ffmpeg.exe"].size, 110_590_976);
        assert_eq!(lock.files["ffprobe.exe"].size, 110_374_912);
    }

    #[test]
    fn engine_info_roundtrip_and_corruption_handling() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("engine-info.json");
        assert_eq!(read_engine_info(&path), None);
        std::fs::write(&path, "{ broken").unwrap();
        assert_eq!(read_engine_info(&path), None);
        let mut info = EngineInfo::default();
        info.menu_lang = "ru".into();
        info.registered_extensions = vec!["png".into(), "jpg".into()];
        info.files.insert(
            "ffmpeg.exe".into(),
            CachedFile { sha256: "abc".into(), size: 10, modified_ms: 20 },
        );
        std::fs::write(&path, serde_json::to_vec(&info).unwrap()).unwrap();
        let mut back = read_engine_info(&path).unwrap();
        assert_eq!(back, info);
        assert_eq!(back.schema, ENGINE_INFO_SCHEMA);
        assert!(back.first_launch_pending);
        assert!(!cache_allows_fast_check(&back));
        back.capabilities_ok = true;
        // Still pending first launch -> no fast check.
        assert!(!cache_allows_fast_check(&back));
        let mut ready = back.clone();
        ready.first_launch_pending = false;
        assert!(cache_allows_fast_check(&ready));
    }

    #[test]
    fn fast_probe_reuses_valid_cache_and_rejects_stale_entries() {
        let dir = tempfile::tempdir().unwrap();
        let engine_dir = dir.path().join("engine");
        std::fs::create_dir_all(&engine_dir).unwrap();
        let ffmpeg = engine_dir.join("ffmpeg.exe");
        let ffprobe = engine_dir.join("ffprobe.exe");
        std::fs::write(&ffmpeg, b"fake ffmpeg binary").unwrap();
        std::fs::write(&ffprobe, b"fake ffprobe binary").unwrap();
        let mut files = BTreeMap::new();
        for (name, path) in [("ffmpeg.exe", &ffmpeg), ("ffprobe.exe", &ffprobe)] {
            let (sha, size) = sha256_file(path).unwrap();
            files.insert(name.to_string(), LockFile { sha256: sha, size });
        }
        let lock = EngineLock {
            schema: 1,
            ffmpeg_version: "9.1".into(),
            version_major_minor: "9.1".into(),
            build_date: String::new(),
            source_url: String::new(),
            source_commit: String::new(),
            license: String::new(),
            archive: LockArchive { name: String::new(), sha256: String::new(), size: 0 },
            files: files.clone(),
            required: RequiredCapabilities::default(),
        };
        let mut info = EngineInfo::default();
        info.capabilities_ok = true;
        info.first_launch_pending = false;
        info.ffmpeg_version = "ffmpeg version 9.1-test".into();
        for (name, path) in [("ffmpeg.exe", &ffmpeg), ("ffprobe.exe", &ffprobe)] {
            let meta = std::fs::metadata(path).unwrap();
            let expected = files.get(name).unwrap();
            info.files.insert(
                name.to_string(),
                CachedFile {
                    sha256: expected.sha256.clone(),
                    size: expected.size,
                    modified_ms: modified_ms(&meta),
                },
            );
        }
        let probe = fast_probe_from_cache(dir.path(), &lock, Some(&info)).unwrap();
        assert!(!probe.full_hash_performed);
        assert_eq!(probe.ffmpeg_path, ffmpeg);
        assert_eq!(probe.ffprobe_path, ffprobe);

        let mut pending = info.clone();
        pending.first_launch_pending = true;
        assert!(fast_probe_from_cache(dir.path(), &lock, Some(&pending)).is_none());

        let mut bad_hash = info.clone();
        bad_hash.files.get_mut("ffmpeg.exe").unwrap().sha256 = "00".repeat(32);
        assert!(fast_probe_from_cache(dir.path(), &lock, Some(&bad_hash)).is_none());

        let mut changed_size = info.clone();
        changed_size.files.get_mut("ffprobe.exe").unwrap().size += 1;
        assert!(fast_probe_from_cache(dir.path(), &lock, Some(&changed_size)).is_none());

        std::fs::write(&ffprobe, b"changed size now").unwrap();
        assert!(fast_probe_from_cache(dir.path(), &lock, Some(&info)).is_none());
    }
}
