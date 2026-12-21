//! Native console and message-box helpers used before/outside the egui UI.
//!
//! The release build is a GUI-subsystem executable, so stdout/stderr are only
//! available when the process was started with redirected handles or when it can
//! attach to the parent console (`AttachConsole(ATTACH_PARENT_PROCESS)`).

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{GetFileType, WriteFile, FILE_TYPE_UNKNOWN};
use windows_sys::Win32::System::Console::{
    AttachConsole, GetConsoleMode, GetStdHandle, WriteConsoleW, ATTACH_PARENT_PROCESS,
    STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, STD_HANDLE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
};

fn handle_is_usable(h: HANDLE) -> bool {
    if h.is_null() || h == INVALID_HANDLE_VALUE {
        return false;
    }
    let ty = unsafe { GetFileType(h) };
    ty != FILE_TYPE_UNKNOWN
}

fn usable_std_handle(id: STD_HANDLE) -> Option<HANDLE> {
    let first = unsafe { GetStdHandle(id) };
    if handle_is_usable(first) {
        return Some(first);
    }
    // GUI-subsystem processes launched from a console have no standard handles
    // until they attach to the parent console.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
    let second = unsafe { GetStdHandle(id) };
    if handle_is_usable(second) {
        Some(second)
    } else {
        None
    }
}

fn write_to_handle(h: HANDLE, text: &str) -> bool {
    let mut mode = 0u32;
    let is_console = unsafe { GetConsoleMode(h, &mut mode) } != 0;
    if is_console {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut offset = 0usize;
        while offset < units.len() {
            let end = units.len().min(offset + 8192);
            let mut written = 0u32;
            let ok = unsafe {
                WriteConsoleW(
                    h,
                    units[offset..end].as_ptr(),
                    (end - offset) as u32,
                    &mut written,
                    std::ptr::null(),
                )
            };
            if ok == 0 || written == 0 {
                return false;
            }
            offset += written as usize;
        }
        true
    } else {
        let bytes = text.as_bytes();
        let mut offset = 0usize;
        while offset < bytes.len() {
            let end = bytes.len().min(offset + 65536);
            let mut written = 0u32;
            let ok = unsafe {
                WriteFile(
                    h,
                    bytes[offset..end].as_ptr(),
                    (end - offset) as u32,
                    &mut written,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || written == 0 {
                return false;
            }
            offset += written as usize;
        }
        true
    }
}

/// Writes UTF-8-safe text to stdout (attaching to the parent console if needed).
/// Returns `false` when no usable stdout exists.
pub fn write_stdout(text: &str) -> bool {
    match usable_std_handle(STD_OUTPUT_HANDLE) {
        Some(h) => write_to_handle(h, text),
        None => false,
    }
}

/// Writes text to stderr when a usable stderr handle exists.
pub fn write_stderr(text: &str) -> bool {
    match usable_std_handle(STD_ERROR_HANDLE) {
        Some(h) => write_to_handle(h, text),
        None => false,
    }
}

/// Shows a modal native message box owned by no window.
pub fn message_box(text: &str, title: &str, error: bool) {
    let text_w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let icon = if error { MB_ICONERROR } else { MB_ICONINFORMATION };
    let style = MB_OK | icon | MB_SETFOREGROUND | MB_TOPMOST;
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text_w.as_ptr(),
            title_w.as_ptr(),
            style,
        );
    }
}

/// Holds the named `Local\MediaConverter.App` mutex while the app's windows are open
/// (used by the Inno Setup `AppMutex` check; does not limit multiple instances).
pub struct AppMutexGuard(HANDLE);

impl Drop for AppMutexGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

pub fn acquire_app_mutex() -> Option<AppMutexGuard> {
    let name: Vec<u16> = "Local\\MediaConverter.App"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe {
        windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 0, name.as_ptr())
    };
    if handle.is_null() {
        log::warn!("could not create the Local\\MediaConverter.App mutex");
        None
    } else {
        Some(AppMutexGuard(handle))
    }
}
