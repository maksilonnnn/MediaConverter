//! MediaConverter Explorer classic context-menu COM handler (IContextMenu/IShellExtInit).
//!
//! Primary registration is per-user under `HKCU\Software\Classes`:
//! `SystemFileAssociations\.<ext>\shellex\ContextMenuHandlers\MediaConverter`
//! has the default value `SHELL_HANDLER_CLSID` for each supported extension, and
//! `HKCU\Software\Classes\CLSID\{CLSID}\InprocServer32` points at
//! `MediaConverterShell.dll` with `ThreadingModel=Apartment`.
//!
//! Additionally, when the process has administrator rights, the same CLSID server is
//! mirrored best-effort under `HKLM\Software\Classes\CLSID\{CLSID}\InprocServer32`.
//! This optional fallback is needed on systems with UAC disabled (`EnableLUA=0`),
//! where high-integrity processes ignore per-user COM configuration. Without admin
//! rights the fallback step is skipped and HKCU registration remains primary.
//!
//! Legacy `...\.<ext>\shell\MediaConverter` verb keys written by older builds
//! (static cascades or `IExplorerCommand`) are removed on install/repair/uninstall.
//! Only MediaConverter's own subtrees are ever deleted; static cascade subcommands
//! and localized verb strings are not stored in the registry because the classic COM
//! handler builds the submenu dynamically from `mc-core`.

use mc_core::formats::EXTENSIONS;
use mc_core::i18n::Lang;
use std::collections::BTreeSet;
use std::path::Path;
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE,
    REG_SZ,
};

use crate::wide::{reg_sz_bytes, reg_sz_from_bytes, str_to_wide_null};

/// Fixed CLSID of the MediaConverter Explorer command handler.
pub const SHELL_HANDLER_CLSID: &str = "{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}";
/// Same CLSID as a `u128` for `GUID::from_u128` in the COM DLL.
pub const SHELL_HANDLER_CLSID_U128: u128 = 0x7B3E4C1A_5D2F_4A8B_9C6E_1F0A2D3B4C5D;

pub const CLASSES_ROOT: &str = r"Software\Classes";
pub const ASSOCIATIONS_ROOT: &str = r"Software\Classes\SystemFileAssociations";
pub const CLSID_KEY: &str =
    r"Software\Classes\CLSID\{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}";
pub const INPROC_SERVER_KEY: &str =
    r"Software\Classes\CLSID\{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}\InprocServer32";

const VALUE_DEFAULT: &str = "";
const VALUE_THREADING_MODEL: &str = "ThreadingModel";
const THREADING_APARTMENT: &str = "Apartment";
/// Name of MediaConverter's own menu key below `shell` (legacy) and
/// `shellex\ContextMenuHandlers` (current).
pub const SHELL_HANDLER_KEY_NAME: &str = "MediaConverter";

/// Registry operation errors.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum RegistryError {
    #[error("registry {op} failed for HKCU\\{path} (Win32 error {code})")]
    Win32 {
        op: &'static str,
        path: String,
        code: u32,
    },
    #[error("invalid extension or registry key name: {0}")]
    InvalidName(String),
    #[error("shell handler DLL path must not be empty")]
    EmptyDllPath,
}

impl RegistryError {
    /// Whether the failure was `ERROR_ACCESS_DENIED` (for example writing HKLM
    /// without administrator rights).
    pub fn is_access_denied(&self) -> bool {
        matches!(self, RegistryError::Win32 { code, .. } if *code == ERROR_ACCESS_DENIED)
    }
}

/// Registry backend interface (implemented by Win32 and by an in-memory mock in tests).
/// `*_machine` methods address `HKEY_LOCAL_MACHINE` (optional admin fallback); the
/// unprefixed methods address `HKEY_CURRENT_USER` and receive paths relative to it.
pub trait RegistryBackend {
    fn create_key(&self, path: &str) -> Result<(), RegistryError>;
    fn set_sz(&self, path: &str, name: &str, value: &str) -> Result<(), RegistryError>;
    fn delete_tree(&self, path: &str) -> Result<(), RegistryError>;
    fn get_sz(&self, path: &str, name: &str) -> Result<Option<String>, RegistryError>;
    fn create_machine_key(&self, path: &str) -> Result<(), RegistryError>;
    fn set_machine_sz(&self, path: &str, name: &str, value: &str) -> Result<(), RegistryError>;
    fn delete_machine_tree(&self, path: &str) -> Result<(), RegistryError>;
    fn get_machine_sz(&self, path: &str, name: &str) -> Result<Option<String>, RegistryError>;
}

fn win_err(op: &'static str, path: &str, code: u32) -> RegistryError {
    RegistryError::Win32 { op, path: path.to_string(), code }
}

/// Validates and normalizes an extension (ASCII alphanumerics only, 1..=16 chars).
pub fn normalize_registry_ext(ext: &str) -> Option<String> {
    let norm = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if norm.is_empty() || norm.len() > 16 || !norm.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    Some(norm)
}

/// Registry path of MediaConverter's classic context-menu handler key for an extension.
pub fn menu_key(ext: &str) -> Option<String> {
    let norm = normalize_registry_ext(ext)?;
    Some(format!(
        r"{ASSOCIATIONS_ROOT}\.{norm}\shellex\ContextMenuHandlers\{SHELL_HANDLER_KEY_NAME}"
    ))
}

/// Registry path of the legacy `shell\MediaConverter` verb key (older static cascade
/// or `IExplorerCommand` build) that is removed on install/repair/uninstall.
pub fn legacy_shell_key(ext: &str) -> Option<String> {
    let norm = normalize_registry_ext(ext)?;
    Some(format!(r"{ASSOCIATIONS_ROOT}\.{norm}\shell\{SHELL_HANDLER_KEY_NAME}"))
}

fn delete_own_keys(reg: &dyn RegistryBackend, ext: &str) -> Result<(), RegistryError> {
    if let Some(key) = menu_key(ext) {
        reg.delete_tree(&key)?;
    }
    if let Some(key) = legacy_shell_key(ext) {
        reg.delete_tree(&key)?;
    }
    Ok(())
}

fn supported_ext(ext: &str) -> bool {
    EXTENSIONS.iter().any(|e| e.ext == ext)
}

/// Real HKCU-backed registry backend.
#[derive(Debug, Default, Clone, Copy)]
pub struct WinRegistry;

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

impl WinRegistry {
    pub fn new() -> Self {
        Self
    }
}

fn create_key_in(root: HKEY, path: &str) -> Result<(), RegistryError> {
    let wide = str_to_wide_null(path);
    let mut hkey: HKEY = std::ptr::null_mut();
    let mut disposition: u32 = 0;
    let code = unsafe {
        RegCreateKeyExW(
            root,
            wide.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            std::ptr::null(),
            &mut hkey,
            &mut disposition,
        )
    };
    if code != ERROR_SUCCESS {
        return Err(win_err("create key", path, code));
    }
    drop(RegKey(hkey));
    Ok(())
}

fn set_sz_in(root: HKEY, path: &str, name: &str, value: &str) -> Result<(), RegistryError> {
    let path_w = str_to_wide_null(path);
    let mut hkey: HKEY = std::ptr::null_mut();
    let code = unsafe { RegOpenKeyExW(root, path_w.as_ptr(), 0, KEY_WRITE, &mut hkey) };
    if code != ERROR_SUCCESS {
        return Err(win_err("open key for write", path, code));
    }
    let _guard = RegKey(hkey);
    let name_w = str_to_wide_null(name);
    let bytes = reg_sz_bytes(value);
    let code = unsafe {
        RegSetValueExW(
            hkey,
            name_w.as_ptr(),
            0,
            REG_SZ,
            bytes.as_ptr(),
            bytes.len() as u32,
        )
    };
    if code != ERROR_SUCCESS {
        return Err(win_err("set value", path, code));
    }
    Ok(())
}

fn delete_tree_in(root: HKEY, path: &str) -> Result<(), RegistryError> {
    let wide = str_to_wide_null(path);
    let code = unsafe { RegDeleteTreeW(root, wide.as_ptr()) };
    if code == ERROR_SUCCESS || code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND {
        Ok(())
    } else {
        Err(win_err("delete tree", path, code))
    }
}

fn get_sz_in(root: HKEY, path: &str, name: &str) -> Result<Option<String>, RegistryError> {
    let path_w = str_to_wide_null(path);
    let mut hkey: HKEY = std::ptr::null_mut();
    let code = unsafe { RegOpenKeyExW(root, path_w.as_ptr(), 0, KEY_READ, &mut hkey) };
    if code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    if code != ERROR_SUCCESS {
        return Err(win_err("open key for read", path, code));
    }
    let _guard = RegKey(hkey);
    let name_w = str_to_wide_null(name);
    let mut ty: u32 = 0;
    let mut len: u32 = 0;
    let code = unsafe {
        RegQueryValueExW(
            hkey,
            name_w.as_ptr(),
            std::ptr::null(),
            &mut ty,
            std::ptr::null_mut(),
            &mut len,
        )
    };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if code != ERROR_SUCCESS {
        return Err(win_err("query value size", path, code));
    }
    let mut buf = vec![0u8; len as usize];
    let code = unsafe {
        RegQueryValueExW(
            hkey,
            name_w.as_ptr(),
            std::ptr::null(),
            &mut ty,
            buf.as_mut_ptr(),
            &mut len,
        )
    };
    if code != ERROR_SUCCESS {
        return Err(win_err("query value data", path, code));
    }
    buf.truncate(len as usize);
    if ty != REG_SZ {
        return Err(win_err("value is not REG_SZ", path, ty));
    }
    Ok(reg_sz_from_bytes(&buf))
}

impl RegistryBackend for WinRegistry {
    fn create_key(&self, path: &str) -> Result<(), RegistryError> {
        create_key_in(HKEY_CURRENT_USER, path)
    }

    fn set_sz(&self, path: &str, name: &str, value: &str) -> Result<(), RegistryError> {
        set_sz_in(HKEY_CURRENT_USER, path, name, value)
    }

    fn delete_tree(&self, path: &str) -> Result<(), RegistryError> {
        delete_tree_in(HKEY_CURRENT_USER, path)
    }

    fn get_sz(&self, path: &str, name: &str) -> Result<Option<String>, RegistryError> {
        get_sz_in(HKEY_CURRENT_USER, path, name)
    }

    fn create_machine_key(&self, path: &str) -> Result<(), RegistryError> {
        create_key_in(HKEY_LOCAL_MACHINE, path)
    }

    fn set_machine_sz(&self, path: &str, name: &str, value: &str) -> Result<(), RegistryError> {
        set_sz_in(HKEY_LOCAL_MACHINE, path, name, value)
    }

    fn delete_machine_tree(&self, path: &str) -> Result<(), RegistryError> {
        delete_tree_in(HKEY_LOCAL_MACHINE, path)
    }

    fn get_machine_sz(&self, path: &str, name: &str) -> Result<Option<String>, RegistryError> {
        get_sz_in(HKEY_LOCAL_MACHINE, path, name)
    }
}

/// Reads the CLSID registered under MediaConverter's handler key for an extension,
/// or `None` if the key/default value is missing.
pub fn read_menu_registration(
    reg: &dyn RegistryBackend,
    ext: &str,
) -> Result<Option<String>, RegistryError> {
    let Some(key) = menu_key(ext) else {
        return Ok(None);
    };
    reg.get_sz(&key, VALUE_DEFAULT)
}

/// Checks whether the COM server registration points at `dll_path` with the
/// apartment threading model and every supported extension references the handler CLSID.
pub fn is_shell_handler_registered(
    reg: &dyn RegistryBackend,
    dll_path: &str,
) -> Result<bool, RegistryError> {
    let server = reg.get_sz(INPROC_SERVER_KEY, VALUE_DEFAULT)?;
    let threading = reg.get_sz(INPROC_SERVER_KEY, VALUE_THREADING_MODEL)?;
    if server.as_deref() != Some(dll_path) || threading.as_deref() != Some(THREADING_APARTMENT) {
        return Ok(false);
    }
    for info in EXTENSIONS {
        let Some(key) = menu_key(info.ext) else {
            continue;
        };
        if reg.get_sz(&key, VALUE_DEFAULT)?.as_deref() != Some(SHELL_HANDLER_CLSID) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Best-effort machine-wide COM server registration under
/// `HKLM\Software\Classes\CLSID\{...}\InprocServer32`.
///
/// This is an optional compatibility fallback for Windows configurations with UAC
/// disabled, where high-integrity processes ignore per-user COM registrations. It is
/// non-fatal when the process lacks administrator rights (`ERROR_ACCESS_DENIED`) or
/// when another HKLM error occurs; the per-user HKCU registration remains primary.
fn register_machine_handler_best_effort(reg: &dyn RegistryBackend, dll_path: &str) {
    let result = (|| -> Result<(), RegistryError> {
        reg.delete_machine_tree(CLSID_KEY)?;
        reg.create_machine_key(CLSID_KEY)?;
        reg.create_machine_key(INPROC_SERVER_KEY)?;
        reg.set_machine_sz(INPROC_SERVER_KEY, VALUE_DEFAULT, dll_path)?;
        reg.set_machine_sz(INPROC_SERVER_KEY, VALUE_THREADING_MODEL, THREADING_APARTMENT)?;
        Ok(())
    })();
    match result {
        Ok(()) => log::info!(
            "machine-wide COM fallback registered: HKLM\\{INPROC_SERVER_KEY}"
        ),
        Err(e) if e.is_access_denied() => log::info!(
            "machine-wide COM fallback skipped (administrator rights required): {e}"
        ),
        Err(e) => log::warn!("machine-wide COM fallback could not be registered: {e}"),
    }
}

fn unregister_machine_handler_best_effort(reg: &dyn RegistryBackend) {
    match reg.delete_machine_tree(CLSID_KEY) {
        Ok(()) => log::info!("machine-wide COM fallback removed (if present)"),
        Err(e) if e.is_access_denied() => log::info!(
            "machine-wide COM fallback cleanup skipped (administrator rights required): {e}"
        ),
        Err(e) => log::warn!("machine-wide COM fallback could not be removed: {e}"),
    }
}

/// Registers the COM server (`CLSID\{…}\InprocServer32`) and recreates MediaConverter's
/// menu key for every supported extension. Returns the list of registered extensions.
///
/// With administrator rights the same COM server is also mirrored into HKLM as a
/// compatibility fallback for systems with UAC disabled; without them that step is
/// skipped and HKCU registration still succeeds.
pub fn register_all_with(
    reg: &dyn RegistryBackend,
    _lang: Lang,
    dll_path: &Path,
) -> Result<Vec<String>, RegistryError> {
    let dll_str = dll_path.to_string_lossy();
    if dll_str.trim().is_empty() {
        return Err(RegistryError::EmptyDllPath);
    }
    // Recreate our HKCU CLSID key from scratch.
    reg.delete_tree(CLSID_KEY)?;
    reg.create_key(CLSID_KEY)?;
    reg.create_key(INPROC_SERVER_KEY)?;
    reg.set_sz(INPROC_SERVER_KEY, VALUE_DEFAULT, &dll_str)?;
    reg.set_sz(INPROC_SERVER_KEY, VALUE_THREADING_MODEL, THREADING_APARTMENT)?;

    let mut registered = Vec::with_capacity(EXTENSIONS.len());
    for info in EXTENSIONS {
        delete_own_keys(reg, info.ext)?;
        let key = menu_key(info.ext).ok_or_else(|| RegistryError::InvalidName(info.ext.to_string()))?;
        reg.create_key(&key)?;
        reg.set_sz(&key, VALUE_DEFAULT, SHELL_HANDLER_CLSID)?;
        registered.push(info.ext.to_string());
    }

    // Optional mirror for elevated shells on machines where per-user COM is ignored.
    register_machine_handler_best_effort(reg, &dll_str);
    Ok(registered)
}

/// Removes MediaConverter's own menu key for every `ext` in `extensions` (unsupported
/// extensions from a previous installation are allowed here; invalid names are skipped)
/// and removes the COM server CLSID key. The HKLM fallback CLSID, if any, is also
/// removed on a best-effort basis (failure due to missing admin rights is not an
/// error). Idempotent.
pub fn unregister_with(
    reg: &dyn RegistryBackend,
    extensions: &[String],
) -> Result<(), RegistryError> {
    let mut all: BTreeSet<String> = EXTENSIONS.iter().map(|e| e.ext.to_string()).collect();
    for ext in extensions {
        if let Some(norm) = normalize_registry_ext(ext) {
            all.insert(norm);
        }
    }
    let mut first_err: Option<RegistryError> = None;
    for ext in all {
        if let Err(e) = delete_own_keys(reg, &ext) {
            if first_err.is_none() {
                first_err = Some(e);
            }
        }
    }
    if let Err(e) = reg.delete_tree(CLSID_KEY) {
        if first_err.is_none() {
            first_err = Some(e);
        }
    }
    unregister_machine_handler_best_effort(reg);
    match first_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Removes menu keys for extensions that were registered by an older version but are no
/// longer in the current format table. Extensions that are still supported are left alone
/// (the subsequent registration recreates them). Invalid names are ignored.
pub fn remove_stale_extensions_with(
    reg: &dyn RegistryBackend,
    previous_extensions: &[String],
) -> Result<Vec<String>, RegistryError> {
    let mut removed = Vec::new();
    let mut seen = BTreeSet::new();
    for ext in previous_extensions {
        let Some(norm) = normalize_registry_ext(ext) else {
            continue;
        };
        if supported_ext(&norm) || !seen.insert(norm.clone()) {
            continue;
        }
        delete_own_keys(reg, &norm)?;
        removed.push(norm);
    }
    Ok(removed)
}

/// Registers the COM handler and all extension menu keys in the real HKCU registry.
pub fn register_all(lang: Lang, dll_path: &Path) -> Result<Vec<String>, RegistryError> {
    register_all_with(&WinRegistry, lang, dll_path)
}

/// Removes the COM handler CLSID key and MediaConverter menu keys in the real HKCU registry.
pub fn unregister_all(previous_extensions: &[String]) -> Result<(), RegistryError> {
    unregister_with(&WinRegistry, previous_extensions)
}

/// Removes stale extension keys from a previous installation in the real HKCU registry.
pub fn remove_stale_extensions(previous_extensions: &[String]) -> Result<Vec<String>, RegistryError> {
    remove_stale_extensions_with(&WinRegistry, previous_extensions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct MockRegistry {
        /// normalized HKCU key path -> (value name, value)
        keys: Mutex<BTreeMap<String, BTreeMap<String, String>>>,
        /// normalized HKLM key path -> (value name, value)
        machine_keys: Mutex<BTreeMap<String, BTreeMap<String, String>>>,
        deny_machine: std::sync::atomic::AtomicBool,
    }

    fn norm_path(path: &str) -> String {
        path.trim_matches('\\').replace('/', "\\").to_ascii_lowercase()
    }

    fn norm_name(name: &str) -> String {
        name.to_ascii_lowercase()
    }

    impl MockRegistry {
        fn has_key(&self, path: &str) -> bool {
            self.keys.lock().unwrap().contains_key(&norm_path(path))
        }
        fn has_machine_key(&self, path: &str) -> bool {
            self.machine_keys.lock().unwrap().contains_key(&norm_path(path))
        }
        fn set_deny_machine(&self, deny: bool) {
            self.deny_machine.store(deny, std::sync::atomic::Ordering::SeqCst);
        }
        fn machine_denied(&self) -> Result<(), RegistryError> {
            if self.deny_machine.load(std::sync::atomic::Ordering::SeqCst) {
                Err(RegistryError::Win32 {
                    op: "machine access",
                    path: CLSID_KEY.to_string(),
                    code: ERROR_ACCESS_DENIED,
                })
            } else {
                Ok(())
            }
        }
        fn set_raw(&self, path: &str, name: &str, value: &str) {
            self.keys
                .lock()
                .unwrap()
                .entry(norm_path(path))
                .or_default()
                .insert(norm_name(name), value.to_string());
        }
        fn key_count(&self) -> usize {
            self.keys.lock().unwrap().len()
        }
    }

    impl RegistryBackend for MockRegistry {
        fn create_key(&self, path: &str) -> Result<(), RegistryError> {
            self.keys.lock().unwrap().entry(norm_path(path)).or_default();
            Ok(())
        }
        fn set_sz(&self, path: &str, name: &str, value: &str) -> Result<(), RegistryError> {
            let mut keys = self.keys.lock().unwrap();
            let key = keys
                .get_mut(&norm_path(path))
                .ok_or_else(|| RegistryError::Win32 { op: "set value", path: path.to_string(), code: 2 })?;
            key.insert(norm_name(name), value.to_string());
            Ok(())
        }
        fn delete_tree(&self, path: &str) -> Result<(), RegistryError> {
            let prefix = norm_path(path);
            let sub_prefix = format!("{prefix}\\");
            let mut keys = self.keys.lock().unwrap();
            keys.retain(|k, _| k != &prefix && !k.starts_with(&sub_prefix));
            Ok(())
        }
        fn get_sz(&self, path: &str, name: &str) -> Result<Option<String>, RegistryError> {
            let keys = self.keys.lock().unwrap();
            Ok(keys
                .get(&norm_path(path))
                .and_then(|k| k.get(&norm_name(name)))
                .cloned())
        }
        fn create_machine_key(&self, path: &str) -> Result<(), RegistryError> {
            self.machine_denied()?;
            self.machine_keys
                .lock()
                .unwrap()
                .entry(norm_path(path))
                .or_default();
            Ok(())
        }
        fn set_machine_sz(&self, path: &str, name: &str, value: &str) -> Result<(), RegistryError> {
            self.machine_denied()?;
            let mut keys = self.machine_keys.lock().unwrap();
            let key = keys
                .get_mut(&norm_path(path))
                .ok_or_else(|| RegistryError::Win32 { op: "set machine value", path: path.to_string(), code: 2 })?;
            key.insert(norm_name(name), value.to_string());
            Ok(())
        }
        fn delete_machine_tree(&self, path: &str) -> Result<(), RegistryError> {
            self.machine_denied()?;
            let prefix = norm_path(path);
            let sub_prefix = format!("{prefix}\\");
            let mut keys = self.machine_keys.lock().unwrap();
            keys.retain(|k, _| k != &prefix && !k.starts_with(&sub_prefix));
            Ok(())
        }
        fn get_machine_sz(&self, path: &str, name: &str) -> Result<Option<String>, RegistryError> {
            let keys = self.machine_keys.lock().unwrap();
            Ok(keys
                .get(&norm_path(path))
                .and_then(|k| k.get(&norm_name(name)))
                .cloned())
        }
    }

    fn dll() -> std::path::PathBuf {
        std::path::PathBuf::from(r"C:\Users\user\AppData\Local\Programs\MediaConverter\MediaConverterShell.dll")
    }

    #[test]
    fn constants_are_consistent() {
        let hex = format!("{SHELL_HANDLER_CLSID_U128:032X}");
        let g = windows::core::GUID::from_u128(SHELL_HANDLER_CLSID_U128);
        // `from_u128` maps the 128-bit value onto the canonical GUID string layout.
        assert_eq!(
            g,
            windows::core::GUID {
                data1: 0x7B3E4C1A,
                data2: 0x5D2F,
                data3: 0x4A8B,
                data4: [0x9C, 0x6E, 0x1F, 0x0A, 0x2D, 0x3B, 0x4C, 0x5D],
            }
        );
        assert_eq!(SHELL_HANDLER_CLSID, "{7B3E4C1A-5D2F-4A8B-9C6E-1F0A2D3B4C5D}");
        assert_eq!(CLSID_KEY, format!(r"Software\Classes\CLSID\{SHELL_HANDLER_CLSID}"));
        assert_eq!(INPROC_SERVER_KEY, format!(r"{CLSID_KEY}\InprocServer32"));
        assert_eq!(hex.len(), 32);
    }

    #[test]
    fn register_all_writes_classic_handler_layout() {
        let reg = MockRegistry::default();
        let registered = register_all_with(&reg, Lang::Ru, &dll()).unwrap();
        assert_eq!(registered.len(), 39);
        assert_eq!(registered.iter().filter(|e| *e == "jpg").count(), 1);
        assert_eq!(
            reg.get_sz(INPROC_SERVER_KEY, "").unwrap().as_deref(),
            Some(dll().to_string_lossy().as_ref())
        );
        assert_eq!(
            reg.get_sz(INPROC_SERVER_KEY, "ThreadingModel").unwrap().as_deref(),
            Some("Apartment")
        );
        // Optional HKLM mirror is written when the backend allows it (admin).
        assert_eq!(
            reg.get_machine_sz(INPROC_SERVER_KEY, "").unwrap().as_deref(),
            Some(dll().to_string_lossy().as_ref())
        );
        assert_eq!(
            reg.get_machine_sz(INPROC_SERVER_KEY, "ThreadingModel").unwrap().as_deref(),
            Some("Apartment")
        );
        assert!(is_shell_handler_registered(&reg, dll().to_string_lossy().as_ref()).unwrap());
        assert_eq!(
            menu_key("jpg").as_deref(),
            Some(r"Software\Classes\SystemFileAssociations\.jpg\shellex\ContextMenuHandlers\MediaConverter")
        );
        for info in EXTENSIONS {
            let key = menu_key(info.ext).unwrap();
            assert_eq!(
                reg.get_sz(&key, "").unwrap().as_deref(),
                Some(SHELL_HANDLER_CLSID),
                "{}",
                info.ext
            );
            // The old non-working `shell\MediaConverter` verb is not created.
            assert!(!reg.has_key(&legacy_shell_key(info.ext).unwrap()), "{}", info.ext);
        }
        assert_eq!(
            read_menu_registration(&reg, "png").unwrap().as_deref(),
            Some(SHELL_HANDLER_CLSID)
        );
        // Unsupported extension keys are never created.
        assert!(!reg.has_key(
            r"Software\Classes\SystemFileAssociations\.heic\shellex\ContextMenuHandlers\MediaConverter"
        ));
    }

    #[test]
    fn is_shell_handler_registered_checks_extension_links_and_server() {
        let reg = MockRegistry::default();
        let dll_str = dll().to_string_lossy().into_owned();
        register_all_with(&reg, Lang::Ru, &dll()).unwrap();
        assert!(is_shell_handler_registered(&reg, &dll_str).unwrap());
        assert!(!is_shell_handler_registered(&reg, r"C:\other\MediaConverterShell.dll").unwrap());

        // A tampered extension handler link must trigger re-registration on the next run.
        reg.set_raw(&menu_key("png").unwrap(), "", "Tampered");
        assert!(!is_shell_handler_registered(&reg, &dll_str).unwrap());
        register_all_with(&reg, Lang::Ru, &dll()).unwrap();
        assert!(is_shell_handler_registered(&reg, &dll_str).unwrap());

        // A missing extension key is also treated as not registered.
        reg.delete_tree(&menu_key("jpg").unwrap()).unwrap();
        assert!(!is_shell_handler_registered(&reg, &dll_str).unwrap());
    }

    #[test]
    fn machine_fallback_is_best_effort_and_cleaned_up() {
        let reg = MockRegistry::default();
        reg.set_deny_machine(true);
        // Without HKLM write access (normal non-admin install) HKCU registration succeeds.
        let registered = register_all_with(&reg, Lang::Ru, &dll()).unwrap();
        assert_eq!(registered.len(), 39);
        assert_eq!(
            reg.get_sz(INPROC_SERVER_KEY, "").unwrap().as_deref(),
            Some(dll().to_string_lossy().as_ref())
        );
        assert!(!reg.has_machine_key(INPROC_SERVER_KEY));

        // Uninstall also succeeds without HKLM write access.
        unregister_with(&reg, &registered).unwrap();
        assert!(!reg.has_key(CLSID_KEY));

        // With HKLM access the mirror is created; foreign machine keys are preserved,
        // and uninstall removes only MediaConverter's own machine CLSID subtree.
        let reg = MockRegistry::default();
        reg.create_machine_key(r"Software\Classes\CLSID\{00000000-0000-0000-0000-000000000000}")
            .unwrap();
        register_all_with(&reg, Lang::En, &dll()).unwrap();
        assert_eq!(
            reg.get_machine_sz(INPROC_SERVER_KEY, "").unwrap().as_deref(),
            Some(dll().to_string_lossy().as_ref())
        );
        assert_eq!(
            reg.get_machine_sz(INPROC_SERVER_KEY, "ThreadingModel").unwrap().as_deref(),
            Some("Apartment")
        );
        unregister_with(&reg, &[]).unwrap();
        assert!(!reg.has_machine_key(CLSID_KEY));
        assert!(!reg.has_machine_key(INPROC_SERVER_KEY));
        assert!(reg.has_machine_key(r"Software\Classes\CLSID\{00000000-0000-0000-0000-000000000000}"));
    }

    #[test]
    fn register_removes_legacy_shell_keys() {
        let reg = MockRegistry::default();
        let legacy = legacy_shell_key("jpeg").unwrap();
        reg.set_raw(&legacy, "MUIVerb", "Convert");
        reg.set_raw(&legacy, "ExplorerCommandHandler", "old-clsid");
        reg.set_raw(&legacy, "MultiSelectModel", "Player");
        reg.create_key(&format!(r"{legacy}\shell\01_fmt_jpg")).unwrap();
        // Another app's verb under the same extension is untouched.
        let foreign = format!(r"{ASSOCIATIONS_ROOT}\.jpeg\shell\OtherApp");
        reg.set_raw(&foreign, "", "keep");
        register_all_with(&reg, Lang::En, &dll()).unwrap();
        assert!(!reg.has_key(&legacy));
        assert!(!reg.has_key(&format!(r"{legacy}\shell\01_fmt_jpg")));
        assert_eq!(reg.get_sz(&foreign, "").unwrap().as_deref(), Some("keep"));
        assert_eq!(
            reg.get_sz(&menu_key("jpeg").unwrap(), "").unwrap().as_deref(),
            Some(SHELL_HANDLER_CLSID)
        );
    }

    #[test]
    fn repair_recreates_tampered_own_subtree_and_keeps_foreign_keys() {
        let reg = MockRegistry::default();
        register_all_with(&reg, Lang::En, &dll()).unwrap();
        let key = menu_key("png").unwrap();
        let legacy = legacy_shell_key("png").unwrap();
        // Foreign values and a bogus subkey inside our own keys, plus sibling keys we must not touch.
        reg.set_raw(&key, "", "Tampered");
        reg.create_key(&format!(r"{key}\bogus")).unwrap();
        reg.create_key(&legacy).unwrap();
        reg.create_key(&format!(r"{legacy}\shell\99_fmt_bogus")).unwrap();
        reg.create_key(&format!(r"{ASSOCIATIONS_ROOT}\.png\shell\OtherApp")).unwrap();
        reg.set_raw(&format!(r"{ASSOCIATIONS_ROOT}\.png\shell\OtherApp"), "", "keep");
        reg.create_key(&format!(r"{ASSOCIATIONS_ROOT}\.png\OpenWithProgids")).unwrap();
        reg.create_key(r"Software\Classes\CLSID\{00000000-0000-0000-0000-000000000000}\InprocServer32").unwrap();

        register_all_with(&reg, Lang::Ru, &dll()).unwrap();
        assert_eq!(
            reg.get_sz(&key, "").unwrap().as_deref(),
            Some(SHELL_HANDLER_CLSID)
        );
        assert!(!reg.has_key(&format!(r"{key}\bogus")));
        assert!(!reg.has_key(&legacy));
        assert!(!reg.has_key(&format!(r"{legacy}\shell\99_fmt_bogus")));
        assert_eq!(
            reg.get_sz(&format!(r"{ASSOCIATIONS_ROOT}\.png\shell\OtherApp"), "").unwrap().as_deref(),
            Some("keep")
        );
        assert!(reg.has_key(&format!(r"{ASSOCIATIONS_ROOT}\.png\OpenWithProgids")));
        assert!(reg.has_key(r"Software\Classes\CLSID\{00000000-0000-0000-0000-000000000000}\InprocServer32"));
    }

    #[test]
    fn stale_extensions_are_removed_but_current_and_foreign_are_kept() {
        let reg = MockRegistry::default();
        let old = vec!["png".to_string(), "HEIC".to_string(), ".heif".to_string(), "../evil".to_string(), "a\\b".to_string()];
        // Simulate a previous version that also registered .heic and .heif (both layouts).
        for ext in ["png", "heic", "heif"] {
            let key = menu_key(ext).unwrap();
            reg.create_key(&key).unwrap();
            reg.set_raw(&key, "", SHELL_HANDLER_CLSID);
            let legacy = legacy_shell_key(ext).unwrap();
            reg.create_key(&legacy).unwrap();
            reg.set_raw(&legacy, "MUIVerb", "Old");
            reg.create_key(&format!(r"{ASSOCIATIONS_ROOT}\.{ext}\shell\Other")).unwrap();
        }
        let removed = remove_stale_extensions_with(&reg, &old).unwrap();
        assert_eq!(removed, vec!["heic".to_string(), "heif".to_string()]);
        assert!(reg.has_key(&menu_key("png").unwrap()));
        assert!(reg.has_key(&legacy_shell_key("png").unwrap()));
        assert!(!reg.has_key(&menu_key("heic").unwrap()));
        assert!(!reg.has_key(&legacy_shell_key("heic").unwrap()));
        assert!(!reg.has_key(&menu_key("heif").unwrap()));
        assert!(!reg.has_key(&legacy_shell_key("heif").unwrap()));
        // Foreign sibling preserved.
        assert!(reg.has_key(&format!(r"{ASSOCIATIONS_ROOT}\.heic\shell\Other")));
        // Invalid entries were ignored without deleting anything unexpected.
        assert!(!reg.has_key(r"Software\Classes\SystemFileAssociations\..\evil\shell\MediaConverter"));
    }

    #[test]
    fn unregister_is_idempotent_and_limited_to_own_keys() {
        let reg = MockRegistry::default();
        // Empty registry: no error.
        unregister_with(&reg, &[]).unwrap();
        register_all_with(&reg, Lang::Ru, &dll()).unwrap();
        // Legacy keys from an older version (including unsupported extension) + foreign keys.
        let legacy = legacy_shell_key("heic").unwrap();
        let new_heic = menu_key("heic").unwrap();
        reg.create_key(&legacy).unwrap();
        reg.create_key(&new_heic).unwrap();
        reg.create_key(&format!(r"{ASSOCIATIONS_ROOT}\.png\shell\Other")).unwrap();
        reg.create_key(r"Software\Classes\CLSID\{00000000-0000-0000-0000-000000000000}").unwrap();
        let saved = vec!["png".to_string(), "heic".to_string(), "weird/../x".to_string()];
        unregister_with(&reg, &saved).unwrap();
        for info in EXTENSIONS {
            assert!(!reg.has_key(&menu_key(info.ext).unwrap()), "{}", info.ext);
            assert!(!reg.has_key(&legacy_shell_key(info.ext).unwrap()), "{}", info.ext);
        }
        assert!(!reg.has_key(&legacy));
        assert!(!reg.has_key(&new_heic));
        assert!(!reg.has_key(CLSID_KEY));
        assert!(!reg.has_key(INPROC_SERVER_KEY));
        assert!(!reg.has_machine_key(CLSID_KEY));
        assert!(!reg.has_machine_key(INPROC_SERVER_KEY));
        assert!(reg.has_key(&format!(r"{ASSOCIATIONS_ROOT}\.png\shell\Other")));
        assert!(reg.has_key(r"Software\Classes\CLSID\{00000000-0000-0000-0000-000000000000}"));
        // Second uninstall still succeeds.
        unregister_with(&reg, &saved).unwrap();
        // After uninstall only the foreign keys remain.
        assert_eq!(reg.key_count(), 2);
    }

    #[test]
    fn registry_key_validation_and_names() {
        assert_eq!(
            menu_key("PNG").as_deref(),
            Some(r"Software\Classes\SystemFileAssociations\.png\shellex\ContextMenuHandlers\MediaConverter")
        );
        assert_eq!(
            menu_key(".JpEg").as_deref(),
            Some(r"Software\Classes\SystemFileAssociations\.jpeg\shellex\ContextMenuHandlers\MediaConverter")
        );
        assert_eq!(
            legacy_shell_key("PNG").as_deref(),
            Some(r"Software\Classes\SystemFileAssociations\.png\shell\MediaConverter")
        );
        assert!(menu_key("").is_none());
        assert!(menu_key(".").is_none());
        assert!(menu_key("a\\b").is_none());
        assert!(menu_key("..").is_none());
        assert!(menu_key("a b").is_none());
        assert!(menu_key("ext_with_underscore").is_none());
        assert!(menu_key("abcdefghijklmnopq").is_none());
        assert!(menu_key("abcdefghijklmnop").is_some());
        let reg = MockRegistry::default();
        assert_eq!(read_menu_registration(&reg, "png").unwrap(), None);
        assert_eq!(read_menu_registration(&reg, "bad/ext").unwrap(), None);
        assert!(register_all_with(&reg, Lang::Ru, Path::new("")).is_err());
    }
}
