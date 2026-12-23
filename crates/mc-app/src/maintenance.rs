//! Service commands: `--install`, `--repair` and `--uninstall` (spec §5.5, §6.3, §7.2).
//!
//! None of these commands creates a window, launches Explorer or requires admin
//! rights: they touch `engine-info.json`, the per-user registry keys
//! (`HKCU\Software\Classes\SystemFileAssociations\.<ext>\shellex\ContextMenuHandlers\MediaConverter`,
//! the legacy `...\.<ext>\shell\MediaConverter` key removed on install/repair, and
//! `HKCU\Software\Classes\CLSID\{...}\InprocServer32`), optionally mirror the same
//! CLSID under `HKLM\Software\Classes\CLSID\{...}\InprocServer32` on a best-effort
//! basis when administrator rights are available (needed when UAC is disabled), and
//! post `SHChangeNotify`.

use crate::error::AppError;
use mc_core::engine::{
    detect_external_ffmpeg, load_engine_lock, menu_lang_code, probe_engine, read_engine_info,
    write_engine_info, EngineError, EngineInfo,
};
use mc_core::i18n::{tr, trf, Lang};
use mc_core::paths::FsOps;
use mc_core::runner::ProcessApi;
use mc_core::APP_VERSION;
use mc_win::registry::{
    register_all_with, remove_stale_extensions_with, unregister_with, RegistryBackend,
    RegistryError,
};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Dependencies injected into the service commands (real Win32 in `main`, mocks in tests).
pub struct ServiceDeps<'a> {
    pub reg: &'a dyn RegistryBackend,
    pub fs: &'a dyn FsOps,
    pub api: &'a dyn ProcessApi,
    /// `PATH` value used only for diagnostic external-FFmpeg detection.
    pub path_env: Option<&'a OsStr>,
    /// Usually `SHChangeNotify`.
    pub notify: &'a dyn Fn(),
}

/// Normalizes an install directory to a plain absolute path (no `\\?\` prefix, since
/// it is also written into the registry as the COM server DLL path).
pub fn plain_absolute_dir(dir: &Path) -> PathBuf {
    let abs = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(dir),
            Err(_) => dir.to_path_buf(),
        }
    };
    strip_verbatim(abs)
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
    if let Some(s) = path.to_str() {
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            if rest.len() >= 2 && rest.as_bytes()[1] == b':' {
                return PathBuf::from(rest);
            }
        }
    }
    path
}

fn engine_error(lang: Lang, err: &EngineError) -> AppError {
    log::error!("engine verification failed: {err}");
    AppError::new(4, tr(lang, "err.engine")).with_detail(err.to_string())
}

fn registry_error(lang: Lang, action: &str, err: &RegistryError) -> AppError {
    log::error!("registry error ({action}): {err}");
    AppError::new(1, tr(lang, "err.registry")).with_detail(format!("{action}: {err}"))
}

fn fs_error(lang: Lang, action: &str, path: &Path, err: &std::io::Error) -> AppError {
    log::error!("file system error ({action}) for {}: {err}", path.display());
    AppError::new(1, tr(lang, "err.service_fs"))
        .with_detail(format!("{action} {}: {err}", path.display()))
}

/// `--install` and `--repair`: verify the installation directory and the engine
/// (always hashing the binaries), remove stale menu keys, recreate the menu and
/// COM server keys, write `engine-info.json` with `first_launch_pending=true` and
/// notify the shell.
pub fn install(
    install_dir: &Path,
    lang: Lang,
    engine_info_path: &Path,
    deps: &ServiceDeps<'_>,
) -> Result<(), AppError> {
    let dir = plain_absolute_dir(install_dir);
    if !dir.is_dir() {
        let msg = trf(
            lang,
            "err.app_dir_missing",
            &[("path", &install_dir.display().to_string())],
        );
        log::error!("install directory not found: {}", install_dir.display());
        return Err(AppError::new(1, msg)
            .with_detail(format!("install directory missing: {}", install_dir.display())));
    }
    let exe_path = dir.join("MediaConverter.exe");
    if !exe_path.is_file() {
        let msg = trf(
            lang,
            "err.file_not_found",
            &[("path", &exe_path.display().to_string())],
        );
        log::error!("MediaConverter.exe not found in {}", dir.display());
        return Err(AppError::new(1, msg)
            .with_detail(format!("MediaConverter.exe missing: {}", exe_path.display())));
    }
    let dll_path = dir.join("MediaConverterShell.dll");
    if !dll_path.is_file() {
        log::warn!(
            "MediaConverterShell.dll is missing in {}; the Explorer handler will not load until it is restored",
            dir.display()
        );
    }

    log::info!(
        "verifying engine in {} for installation (menu lang={})",
        dir.display(),
        menu_lang_code(lang)
    );
    let lock = load_engine_lock(&dir).map_err(|e| engine_error(lang, &e))?;
    let probe = probe_engine(deps.api, &dir, &lock, None, true)
        .map_err(|e| engine_error(lang, &e))?;
    log::info!(
        "engine check ok: \"{}\" (full sha256 verification performed)",
        probe.ffmpeg_version_line
    );
    let external = detect_external_ffmpeg(deps.api, &probe.ffmpeg_path, deps.path_env, &[]);

    // Remove keys of extensions registered by an older version that are no longer supported.
    let previous = read_engine_info(engine_info_path);
    if let Some(prev) = &previous {
        if !prev.registered_extensions.is_empty() {
            match remove_stale_extensions_with(deps.reg, &prev.registered_extensions) {
                Ok(removed) if !removed.is_empty() => {
                    log::info!("removed stale context-menu keys for: {}", removed.join(", "));
                }
                Ok(_) => {}
                Err(e) => return Err(registry_error(lang, "remove stale menu keys", &e)),
            }
        }
    }

    let registered = register_all_with(deps.reg, lang, &dll_path)
        .map_err(|e| registry_error(lang, "register context menu and COM handler", &e))?;
    log::info!(
        "context menu registered: lang={} extensions={} handler_dll={}",
        menu_lang_code(lang),
        registered.len(),
        dll_path.display()
    );

    let mut info = EngineInfo::default();
    info.schema = mc_core::engine::ENGINE_INFO_SCHEMA;
    info.app_version = APP_VERSION.to_string();
    info.menu_lang = menu_lang_code(lang).to_string();
    info.exe_path = exe_path.to_string_lossy().into_owned();
    info.registered_extensions = registered;
    let verified_at = crate::logging::now_iso8601_local();
    info.apply_probe(&probe, APP_VERSION, &verified_at, true);
    info.external_ffmpeg = external;
    write_engine_info(deps.fs, engine_info_path, &info)
        .map_err(|e| fs_error(lang, "write engine-info.json", engine_info_path, &e))?;
    log::info!(
        "engine-info.json written ({}): first_launch_pending=true, verified_at={}",
        engine_info_path.display(),
        verified_at
    );

    (deps.notify)();
    log::info!("installation checks complete");
    Ok(())
}

/// `--uninstall`: remove MediaConverter menu keys for the union of the current
/// extension table and the previously recorded `registered_extensions`, remove the
/// COM server CLSID key, delete `engine-info.json`, notify the shell. Idempotent.
pub fn uninstall(
    lang: Lang,
    engine_info_path: &Path,
    deps: &ServiceDeps<'_>,
) -> Result<(), AppError> {
    let previous = read_engine_info(engine_info_path);
    let prev_exts = previous
        .map(|i| i.registered_extensions)
        .unwrap_or_default();
    log::info!(
        "removing context menu registration ({} previously registered extension(s))",
        prev_exts.len()
    );
    unregister_with(deps.reg, &prev_exts)
        .map_err(|e| registry_error(lang, "remove menu keys and COM handler", &e))?;
    deps.fs
        .remove_file(engine_info_path)
        .map_err(|e| fs_error(lang, "remove engine-info.json", engine_info_path, &e))?;
    (deps.notify)();
    log::info!(
        "context menu removed; engine-info.json deleted: {}",
        engine_info_path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_core::paths::MemFs;
    use mc_core::runner::{ChildProcess, ProcessApi};
    use mc_win::registry::{
        legacy_shell_key, menu_key, RegistryError, CLSID_KEY, INPROC_SERVER_KEY,
    };
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    /// Minimal in-memory registry backend for maintenance tests.
    #[derive(Default)]
    struct MockRegistry {
        keys: Mutex<BTreeMap<String, BTreeMap<String, String>>>,
        machine_keys: Mutex<BTreeMap<String, BTreeMap<String, String>>>,
    }

    fn norm(path: &str) -> String {
        path.trim_matches('\\').replace('/', "\\").to_ascii_lowercase()
    }

    impl MockRegistry {
        fn has(&self, path: &str) -> bool {
            self.keys.lock().unwrap().contains_key(&norm(path))
        }
        fn has_machine(&self, path: &str) -> bool {
            self.machine_keys.lock().unwrap().contains_key(&norm(path))
        }
        fn seed_menu(&self, ext: &str) {
            let key = menu_key(ext).unwrap();
            let legacy = legacy_shell_key(ext).unwrap();
            let mut g = self.keys.lock().unwrap();
            g.entry(norm(&key))
                .or_default()
                .insert("".into(), "{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}".into());
            g.entry(norm(&legacy))
                .or_default()
                .insert("MUIVerb".into(), "old".into());
        }
        fn seed_machine_handler(&self) {
            let mut g = self.machine_keys.lock().unwrap();
            g.entry(norm(CLSID_KEY)).or_default();
            g.entry(norm(INPROC_SERVER_KEY))
                .or_default()
                .insert("".into(), r"C:\x\MediaConverterShell.dll".into());
        }
    }

    impl RegistryBackend for MockRegistry {
        fn create_key(&self, path: &str) -> Result<(), RegistryError> {
            self.keys.lock().unwrap().entry(norm(path)).or_default();
            Ok(())
        }
        fn set_sz(&self, path: &str, name: &str, value: &str) -> Result<(), RegistryError> {
            self.keys
                .lock()
                .unwrap()
                .entry(norm(path))
                .or_default()
                .insert(name.to_string(), value.to_string());
            Ok(())
        }
        fn delete_tree(&self, path: &str) -> Result<(), RegistryError> {
            let key = norm(path);
            let prefix = format!("{key}\\");
            self.keys
                .lock()
                .unwrap()
                .retain(|k, _| k != &key && !k.starts_with(&prefix));
            Ok(())
        }
        fn get_sz(&self, path: &str, name: &str) -> Result<Option<String>, RegistryError> {
            Ok(self
                .keys
                .lock()
                .unwrap()
                .get(&norm(path))
                .and_then(|m| m.get(name).cloned()))
        }
        fn create_machine_key(&self, path: &str) -> Result<(), RegistryError> {
            self.machine_keys.lock().unwrap().entry(norm(path)).or_default();
            Ok(())
        }
        fn set_machine_sz(&self, path: &str, name: &str, value: &str) -> Result<(), RegistryError> {
            self.machine_keys
                .lock()
                .unwrap()
                .entry(norm(path))
                .or_default()
                .insert(name.to_string(), value.to_string());
            Ok(())
        }
        fn delete_machine_tree(&self, path: &str) -> Result<(), RegistryError> {
            let key = norm(path);
            let prefix = format!("{key}\\");
            self.machine_keys
                .lock()
                .unwrap()
                .retain(|k, _| k != &key && !k.starts_with(&prefix));
            Ok(())
        }
        fn get_machine_sz(&self, path: &str, name: &str) -> Result<Option<String>, RegistryError> {
            Ok(self
                .machine_keys
                .lock()
                .unwrap()
                .get(&norm(path))
                .and_then(|m| m.get(name).cloned()))
        }
    }

    /// Process API that cannot spawn anything: enough for missing-engine error paths.
    struct NeverProcess;

    impl ProcessApi for NeverProcess {
        fn spawn(
            &self,
            _program: &Path,
            _args: &[OsString],
            _cwd: Option<&Path>,
        ) -> std::io::Result<Box<dyn ChildProcess>> {
            Err(std::io::Error::other("not available in tests"))
        }
    }

    fn temp_engine_info(dir: &Path) -> PathBuf {
        dir.join("data").join("engine-info.json")
    }

    #[test]
    fn install_missing_dir_is_exit_1() {
        let reg = MockRegistry::default();
        let fs = MemFs::new();
        let notified = AtomicUsize::new(0);
        let deps = ServiceDeps {
            reg: &reg,
            fs: &fs,
            api: &NeverProcess,
            path_env: None,
            notify: &|| {
                notified.fetch_add(1, Ordering::SeqCst);
            },
        };
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("does-not-exist");
        let info = temp_engine_info(dir.path());
        let err = install(&missing, Lang::Ru, &info, &deps).unwrap_err();
        assert_eq!(err.exit_code, 1);
        assert!(err.message.contains("не найден") || err.message.contains("not found"));
        assert_eq!(notified.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn install_without_exe_is_exit_1() {
        let reg = MockRegistry::default();
        let fs = MemFs::new();
        let deps = ServiceDeps {
            reg: &reg,
            fs: &fs,
            api: &NeverProcess,
            path_env: None,
            notify: &|| {},
        };
        let dir = tempfile::tempdir().unwrap();
        let info = temp_engine_info(dir.path());
        let err = install(dir.path(), Lang::En, &info, &deps).unwrap_err();
        assert_eq!(err.exit_code, 1);
        assert!(err.message.contains("File not found"));
    }

    #[test]
    fn install_without_engine_lock_is_exit_4() {
        let reg = MockRegistry::default();
        let fs = MemFs::new();
        let deps = ServiceDeps {
            reg: &reg,
            fs: &fs,
            api: &NeverProcess,
            path_env: None,
            notify: &|| {},
        };
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("MediaConverter.exe"), b"stub").unwrap();
        let info = temp_engine_info(dir.path());
        let err = install(dir.path(), Lang::En, &info, &deps).unwrap_err();
        assert_eq!(err.exit_code, 4);
        assert!(err.message.contains("FFmpeg engine"));
    }

    #[test]
    fn uninstall_removes_all_known_keys_clsid_and_info_file() {
        let reg = MockRegistry::default();
        let fs = mc_win::process::WinFs::new();
        let notified = AtomicUsize::new(0);
        let deps = ServiceDeps {
            reg: &reg,
            fs: &fs,
            api: &NeverProcess,
            path_env: None,
            notify: &|| {
                notified.fetch_add(1, Ordering::SeqCst);
            },
        };
        let dir = tempfile::tempdir().unwrap();
        let info_path = temp_engine_info(dir.path());
        std::fs::create_dir_all(info_path.parent().unwrap()).unwrap();
        let info = EngineInfo {
            registered_extensions: vec!["png".into(), "oldext".into()],
            ..EngineInfo::default()
        };
        write_engine_info(&fs, &info_path, &info).unwrap();
        assert!(info_path.exists());

        reg.seed_menu("jpg");
        reg.seed_menu("oldext");
        reg.seed_menu("mp4");
        reg.create_key(CLSID_KEY).unwrap();
        reg.create_key(INPROC_SERVER_KEY).unwrap();
        reg.set_sz(INPROC_SERVER_KEY, "", r"C:\x\MediaConverterShell.dll").unwrap();
        reg.seed_machine_handler();

        uninstall(Lang::Ru, &info_path, &deps).unwrap();
        assert!(!reg.has(&menu_key("jpg").unwrap()));
        assert!(!reg.has(&menu_key("oldext").unwrap()));
        assert!(!reg.has(&menu_key("mp4").unwrap()));
        assert!(!reg.has(&legacy_shell_key("jpg").unwrap()));
        assert!(!reg.has(&legacy_shell_key("oldext").unwrap()));
        assert!(!reg.has(&legacy_shell_key("mp4").unwrap()));
        assert!(!reg.has(CLSID_KEY));
        assert!(!reg.has(INPROC_SERVER_KEY));
        assert!(!reg.has_machine(CLSID_KEY));
        assert!(!reg.has_machine(INPROC_SERVER_KEY));
        assert!(!info_path.exists());
        assert_eq!(notified.load(Ordering::SeqCst), 1);

        // Second run without keys or engine-info.json is still successful (idempotent).
        uninstall(Lang::Ru, &info_path, &deps).unwrap();
        assert_eq!(notified.load(Ordering::SeqCst), 2);
    }
}
