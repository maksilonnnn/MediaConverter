//! Explorer integration helpers: association change notifications, opening folders,
//! revealing files and known-folder lookup.

use crate::wide::{from_wide_string, str_to_wide_null, to_wide_null};
use std::path::{Path, PathBuf};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{
    ILFree, ILCreateFromPathW, SHChangeNotify, SHGetKnownFolderPath, SHOpenFolderAndSelectItems,
    ShellExecuteW, FOLDERID_LocalAppData, FOLDERID_Profile, SHCNE_ASSOCCHANGED, SHCNF_IDLIST,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_sys::Win32::Foundation::HWND;

/// Error from a Shell operation.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum ShellError {
    #[error("Shell API call failed: {0}")]
    Api(String),
    #[error("no suitable Shell operation for path: {0}")]
    Unsupported(String),
}

/// Tells Explorer that file associations or context-menu verbs changed.
/// This only posts a notification; Explorer is never restarted.
pub fn notify_assoc_changed() {
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        );
    }
}

/// Returns the current user's `LocalAppData` known folder (`%LOCALAPPDATA%`).
pub fn local_app_data_dir() -> Result<PathBuf, ShellError> {
    known_folder(&FOLDERID_LocalAppData)
}

/// Returns the current user's profile folder (`%USERPROFILE%`).
pub fn profile_dir() -> Result<PathBuf, ShellError> {
    known_folder(&FOLDERID_Profile)
}

fn known_folder(folder_id: &windows_sys::core::GUID) -> Result<PathBuf, ShellError> {
    let mut raw: *mut u16 = std::ptr::null_mut();
    let hr = unsafe {
        SHGetKnownFolderPath(
            folder_id,
            0,
            std::ptr::null_mut(),
            &mut raw,
        )
    };
    if hr < 0 {
        return Err(ShellError::Api(format!("SHGetKnownFolderPath failed: 0x{hr:08X}")));
    }
    if raw.is_null() {
        return Err(ShellError::Api("SHGetKnownFolderPath returned null".into()));
    }
    let mut len = 0usize;
    unsafe {
        while *raw.add(len) != 0 {
            len += 1;
        }
        let units = std::slice::from_raw_parts(raw, len);
        let path = PathBuf::from(from_wide_string(units));
        CoTaskMemFree(raw as *const core::ffi::c_void);
        Ok(path)
    }
}

fn shell_execute_open(path: &Path) -> Result<(), ShellError> {
    let verb = str_to_wide_null("open");
    let file = to_wide_null(path.as_os_str());
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut::<core::ffi::c_void>() as HWND,
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result as isize) > 32 {
        Ok(())
    } else {
        Err(ShellError::Api(format!(
            "ShellExecuteW failed ({})",
            result as isize
        )))
    }
}

/// Opens a folder in Explorer.
pub fn open_folder(folder: &Path) -> Result<(), ShellError> {
    shell_execute_open(folder)
}

/// Opens the containing folder in Explorer and selects `file` when possible.
pub fn reveal_in_explorer(file: &Path) -> Result<(), ShellError> {
    let wide = to_wide_null(file.as_os_str());
    let pidl = unsafe { ILCreateFromPathW(wide.as_ptr()) };
    if !pidl.is_null() {
        let hr = unsafe { SHOpenFolderAndSelectItems(pidl, 0, std::ptr::null(), 0) };
        unsafe {
            ILFree(pidl as *const _);
        }
        if hr >= 0 {
            return Ok(());
        }
    }
    // Fallback: open the parent folder.
    let parent = file.parent().ok_or_else(|| {
        ShellError::Unsupported(format!("path has no parent folder: {}", file.display()))
    })?;
    shell_execute_open(parent)
}

/// Opens the folder containing the first successful output (selecting it when present),
/// or `fallback_dir` when there were no successful outputs.
pub fn open_output_location(first_output: Option<&Path>, fallback_dir: &Path) -> Result<(), ShellError> {
    match first_output {
        Some(file) => {
            if file.exists() {
                match reveal_in_explorer(file) {
                    Ok(()) => Ok(()),
                    Err(_) => {
                        let parent = file.parent().unwrap_or(fallback_dir);
                        open_folder(parent)
                    }
                }
            } else {
                let parent = file.parent().unwrap_or(fallback_dir);
                open_folder(parent)
            }
        }
        None => open_folder(fallback_dir),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_folders_exist_and_match_environment() {
        let local = local_app_data_dir().unwrap();
        assert!(local.is_absolute(), "{local:?}");
        assert!(local.is_dir(), "{local:?}");
        if let Some(expected) = std::env::var_os("LOCALAPPDATA") {
            assert!(
                local
                    .as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&expected.to_string_lossy()),
                "known folder {local:?} != LOCALAPPDATA {expected:?}"
            );
        }
        let profile = profile_dir().unwrap();
        assert!(profile.is_dir(), "{profile:?}");
        if let Some(expected) = std::env::var_os("USERPROFILE") {
            assert!(
                profile
                    .as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&expected.to_string_lossy()),
                "known folder {profile:?} != USERPROFILE {expected:?}"
            );
        }
    }

    #[test]
    fn open_nonexistent_folder_returns_error() {
        let path = Path::new(r"Z:\definitely-missing-folder-mc-win-test-12345");
        // Avoid opening a real Explorer window in unit tests when the path doesn't exist:
        // open_folder path itself is exercised only via error path.
        assert!(open_folder(path).is_err());
    }
}
