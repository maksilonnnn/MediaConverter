//! Per-user Explorer context-menu registration under `HKCU`.
//!
//! Plan B (COM `IExplorerCommand`):
//! - `HKCU\Software\Classes\SystemFileAssociations\<ext>\shell\MediaConverter`
//!   gets `MUIVerb`, `ExplorerCommandHandler={CLSID}` and `MultiSelectModel=Player`.
//! - `HKCU\Software\Classes\CLSID\{CLSID}\InprocServer32` gets the DLL path and
//!   `ThreadingModel=Apartment`.
//!
//! Only MediaConverter's own subtree is ever deleted. Static cascade subcommands are not
//! written (the COM handler builds them dynamically).

use mc_core::formats::EXTENSIONS;
use mc_core::i18n::{tr, Lang};
use std::collections::BTreeSet;
use std::path::Path;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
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
const VALUE_MUIVERB: &str = "MUIVerb";
const VALUE_EXPLORER_COMMAND_HANDLER: &str = "ExplorerCommandHandler";
const VALUE_MULTI_SELECT_MODEL: &str = "MultiSelectModel";
const VALUE_THREADING_MODEL: &str = "ThreadingModel";
const MULTI_SELECT_PLAYER: &str = "Player";
const THREADING_APARTMENT: &str = "Apartment";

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

/// Minimal registry backend interface (implemented by Win32 and by an in-memory mock in tests).
/// All paths are relative to `HKEY_CURRENT_USER`.
pub trait RegistryBackend {
    fn create_key(&self, path: &str) -> Result<(), RegistryError>;
    fn set_sz(&self, path: &str, name: &str, value: &str) -> Result<(), RegistryError>;
    fn delete_tree(&self, path: &str) -> Result<(), RegistryError>;
    fn get_sz(&self, path: &str, name: &str) -> Result<Option<String>, RegistryError>;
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

/// Registry path of MediaConverter's own menu key for an extension.
pub fn menu_key(ext: &str) -> Option<String> {
    let norm = normalize_registry_ext(ext)?;
    Some(format!(r"{ASSOCIATIONS_ROOT}\.{norm}\shell\MediaConverter"))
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

impl RegistryBackend for WinRegistry {
    fn create_key(&self, path: &str) -> Result<(), RegistryError> {
        let wide = str_to_wide_null(path);
        let mut hkey: HKEY = std::ptr::null_mut();
        let mut disposition: u32 = 0;
        let code = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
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

    fn set_sz(&self, path: &str, name: &str, value: &str) -> Result<(), RegistryError> {
        let path_w = str_to_wide_null(path);
        let mut hkey: HKEY = std::ptr::null_mut();
        let code = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                path_w.as_ptr(),
                0,
                KEY_WRITE,
                &mut hkey,
            )
        };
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

    fn delete_tree(&self, path: &str) -> Result<(), RegistryError> {
        let wide = str_to_wide_null(path);
        let code = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide.as_ptr()) };
        if code == ERROR_SUCCESS
            || code == ERROR_FILE_NOT_FOUND
            || code == ERROR_PATH_NOT_FOUND
        {
            Ok(())
        } else {
            Err(win_err("delete tree", path, code))
        }
    }

    fn get_sz(&self, path: &str, name: &str) -> Result<Option<String>, RegistryError> {
        let path_w = str_to_wide_null(path);
        let mut hkey: HKEY = std::ptr::null_mut();
        let code = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                path_w.as_ptr(),
                0,
                KEY_READ,
                &mut hkey,
            )
        };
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
}

/// Result of reading MediaConverter's own menu key for an extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuRegistration {
    pub muiverb: Option<String>,
    pub explorer_command_handler: Option<String>,
    pub multi_select_model: Option<String>,
}

/// Reads the root menu registration for an extension, or `None` if the key/values are missing.
pub fn read_menu_registration(
    reg: &dyn RegistryBackend,
    ext: &str,
) -> Result<Option<MenuRegistration>, RegistryError> {
    let Some(key) = menu_key(ext) else {
        return Ok(None);
    };
    let muiverb = reg.get_sz(&key, VALUE_MUIVERB)?;
    let handler = reg.get_sz(&key, VALUE_EXPLORER_COMMAND_HANDLER)?;
    let multi = reg.get_sz(&key, VALUE_MULTI_SELECT_MODEL)?;
    if muiverb.is_none() && handler.is_none() && multi.is_none() {
        return Ok(None);
    }
    Ok(Some(MenuRegistration {
        muiverb,
        explorer_command_handler: handler,
        multi_select_model: multi,
    }))
}

/// Pseudo-classification for the CLSID registration.
pub fn is_shell_handler_registered(
    reg: &dyn RegistryBackend,
    dll_path: &str,
) -> Result<bool, RegistryError> {
    let server = reg.get_sz(INPROC_SERVER_KEY, VALUE_DEFAULT)?;
    let threading = reg.get_sz(INPROC_SERVER_KEY, VALUE_THREADING_MODEL)?;
    Ok(server.as_deref() == Some(dll_path) && threading.as_deref() == Some(THREADING_APARTMENT))
}

/// Registers the COM server (`CLSID\{…}\InprocServer32`) and recreates MediaConverter's
/// menu key for every supported extension. Returns the list of registered extensions.
pub fn register_all_with(
    reg: &dyn RegistryBackend,
    lang: Lang,
    dll_path: &Path,
) -> Result<Vec<String>, RegistryError> {
    let dll_str = dll_path.to_string_lossy();
    if dll_str.trim().is_empty() {
        return Err(RegistryError::EmptyDllPath);
    }
    // Recreate our CLSID key from scratch.
    reg.delete_tree(CLSID_KEY)?;
    reg.create_key(CLSID_KEY)?;
    reg.create_key(INPROC_SERVER_KEY)?;
    reg.set_sz(INPROC_SERVER_KEY, VALUE_DEFAULT, &dll_str)?;
    reg.set_sz(INPROC_SERVER_KEY, VALUE_THREADING_MODEL, THREADING_APARTMENT)?;

    let title = tr(lang, "menu.convert");
    let mut registered = Vec::with_capacity(EXTENSIONS.len());
    for info in EXTENSIONS {
        let key = menu_key(info.ext).ok_or_else(|| RegistryError::InvalidName(info.ext.to_string()))?;
        reg.delete_tree(&key)?;
        reg.create_key(&key)?;
        reg.set_sz(&key, VALUE_MUIVERB, title)?;
        reg.set_sz(&key, VALUE_EXPLORER_COMMAND_HANDLER, SHELL_HANDLER_CLSID)?;
        reg.set_sz(&key, VALUE_MULTI_SELECT_MODEL, MULTI_SELECT_PLAYER)?;
        registered.push(info.ext.to_string());
    }
    Ok(registered)
}

/// Removes MediaConverter's own menu key for every `ext` in `extensions` (unsupported
/// extensions from a previous installation are allowed here; invalid names are skipped)
/// and removes the COM server CLSID key. Idempotent.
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
        if let Some(key) = menu_key(&ext) {
            if let Err(e) = reg.delete_tree(&key) {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
    }
    if let Err(e) = reg.delete_tree(CLSID_KEY) {
        if first_err.is_none() {
            first_err = Some(e);
        }
    }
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
        if let Some(key) = menu_key(&norm) {
            reg.delete_tree(&key)?;
            removed.push(norm);
        }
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
        /// normalized key path -> (value name, value)
        keys: Mutex<BTreeMap<String, BTreeMap<String, String>>>,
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
        fn all_keys(&self) -> Vec<String> {
            self.keys.lock().unwrap().keys().cloned().collect()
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
    fn register_all_writes_expected_plan_b_layout() {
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
        assert!(is_shell_handler_registered(&reg, dll().to_string_lossy().as_ref()).unwrap());
        for info in EXTENSIONS {
            let key = menu_key(info.ext).unwrap();
            assert_eq!(reg.get_sz(&key, "MUIVerb").unwrap().as_deref(), Some("Конвертировать"), "{}", info.ext);
            assert_eq!(
                reg.get_sz(&key, "ExplorerCommandHandler").unwrap().as_deref(),
                Some(SHELL_HANDLER_CLSID),
                "{}",
                info.ext
            );
            assert_eq!(reg.get_sz(&key, "MultiSelectModel").unwrap().as_deref(), Some("Player"));
            // No static cascade subcommands are written under Plan B.
            let subkeys: Vec<String> = reg
                .all_keys()
                .into_iter()
                .filter(|k| k.starts_with(&format!("{}\\", norm_path(&key))))
                .collect();
            assert!(subkeys.is_empty(), "{subkeys:?}");
        }
        let reg_info = read_menu_registration(&reg, "png").unwrap().unwrap();
        assert_eq!(reg_info.muiverb.as_deref(), Some("Конвертировать"));
        assert_eq!(reg_info.explorer_command_handler.as_deref(), Some(SHELL_HANDLER_CLSID));
        assert_eq!(reg_info.multi_select_model.as_deref(), Some("Player"));
        // Unsupported extension keys are never created.
        assert!(!reg.has_key(&format!(r"{ASSOCIATIONS_ROOT}\.heic\shell\MediaConverter")));
    }

    #[test]
    fn register_uses_english_verb() {
        let reg = MockRegistry::default();
        register_all_with(&reg, Lang::En, &dll()).unwrap();
        let key = menu_key("jpeg").unwrap();
        assert_eq!(reg.get_sz(&key, "MUIVerb").unwrap().as_deref(), Some("Convert"));
    }

    #[test]
    fn repair_recreates_tampered_own_subtree_and_keeps_foreign_keys() {
        let reg = MockRegistry::default();
        register_all_with(&reg, Lang::En, &dll()).unwrap();
        let key = menu_key("png").unwrap();
        // Foreign values and a bogus subkey inside our own key, plus sibling keys we must not touch.
        reg.set_raw(&key, "MUIVerb", "Tampered");
        reg.create_key(&format!(r"{key}\shell\99_fmt_bogus")).unwrap();
        reg.create_key(&format!(r"{ASSOCIATIONS_ROOT}\.png\shell\OtherApp")).unwrap();
        reg.set_raw(&format!(r"{ASSOCIATIONS_ROOT}\.png\shell\OtherApp"), "", "keep");
        reg.create_key(&format!(r"{ASSOCIATIONS_ROOT}\.png\OpenWithProgids")).unwrap();
        reg.create_key(r"Software\Classes\CLSID\{00000000-0000-0000-0000-000000000000}\InprocServer32").unwrap();

        register_all_with(&reg, Lang::Ru, &dll()).unwrap();
        assert_eq!(reg.get_sz(&key, "MUIVerb").unwrap().as_deref(), Some("Конвертировать"));
        assert!(!reg.has_key(&format!(r"{key}\shell\99_fmt_bogus")));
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
        // Simulate a previous version that also registered .heic and .heif.
        for ext in ["png", "heic", "heif"] {
            let key = format!(r"{ASSOCIATIONS_ROOT}\.{ext}\shell\MediaConverter");
            reg.create_key(&key).unwrap();
            reg.set_raw(&key, "MUIVerb", "Old");
            reg.create_key(&format!(r"{ASSOCIATIONS_ROOT}\.{ext}\shell\Other")).unwrap();
        }
        let removed = remove_stale_extensions_with(&reg, &old).unwrap();
        assert_eq!(removed, vec!["heic".to_string(), "heif".to_string()]);
        assert!(reg.has_key(&menu_key("png").unwrap()));
        assert!(!reg.has_key(&menu_key("heic").unwrap()));
        assert!(!reg.has_key(&menu_key("heif").unwrap()));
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
        // Legacy key from an older version + foreign keys.
        let legacy = format!(r"{ASSOCIATIONS_ROOT}\.heic\shell\MediaConverter");
        reg.create_key(&legacy).unwrap();
        reg.create_key(&format!(r"{ASSOCIATIONS_ROOT}\.png\shell\Other")).unwrap();
        reg.create_key(r"Software\Classes\CLSID\{00000000-0000-0000-0000-000000000000}").unwrap();
        let saved = vec!["png".to_string(), "heic".to_string(), "weird/../x".to_string()];
        unregister_with(&reg, &saved).unwrap();
        for info in EXTENSIONS {
            assert!(!reg.has_key(&menu_key(info.ext).unwrap()), "{}", info.ext);
        }
        assert!(!reg.has_key(&legacy));
        assert!(!reg.has_key(CLSID_KEY));
        assert!(!reg.has_key(INPROC_SERVER_KEY));
        assert!(reg.has_key(&format!(r"{ASSOCIATIONS_ROOT}\.png\shell\Other")));
        assert!(reg.has_key(r"Software\Classes\CLSID\{00000000-0000-0000-0000-000000000000}"));
        // Second uninstall still succeeds.
        unregister_with(&reg, &saved).unwrap();
        // After uninstall only the foreign keys remain.
        assert_eq!(reg.key_count(), 2);
    }

    #[test]
    fn registry_key_validation_and_names() {
        assert_eq!(menu_key("PNG").as_deref(), Some(r"Software\Classes\SystemFileAssociations\.png\shell\MediaConverter"));
        assert_eq!(menu_key(".JpEg").as_deref(), Some(r"Software\Classes\SystemFileAssociations\.jpeg\shell\MediaConverter"));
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
