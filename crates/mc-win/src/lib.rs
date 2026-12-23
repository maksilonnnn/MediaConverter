//! MediaConverter Windows integration library (classic COM context-menu handler).
//!
//! Modules:
//! - [`wide`]: UTF-16 / UTF-8 helpers for Win32 and registry APIs
//! - [`locale`]: Windows UI language detection
//! - [`menu`]: shared Explorer menu model derived from `mc_core::formats`
//! - [`registry`]: HKCU context-menu + COM server registration with optional HKLM CLSID fallback
//! - [`shell`]: `SHChangeNotify`, known folders, Explorer reveal helpers
//! - [`process`]: job-object-backed process spawning (`ProcessApi`) and `FsOps`
//! - [`com_handler`]: classic `IContextMenu` / `IShellExtInit` implementation

pub mod com_handler;
pub mod locale;
pub mod menu;
pub mod process;
pub mod registry;
pub mod shell;
pub mod wide;

pub use registry::{
    register_all, remove_stale_extensions, unregister_all, RegistryBackend, RegistryError,
    WinRegistry, SHELL_HANDLER_CLSID, SHELL_HANDLER_CLSID_U128,
};
