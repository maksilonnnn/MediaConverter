//! Classic Explorer context-menu COM handler (`IContextMenu`/`IShellExtInit`).
//!
//! Registered per-user under
//! `HKCU\Software\Classes\SystemFileAssociations\<ext>\shellex\ContextMenuHandlers\MediaConverter`
//! with the default value set to the handler CLSID, and the in-process server under
//! `HKCU\Software\Classes\CLSID\{CLSID}\InprocServer32` pointing at
//! `MediaConverterShell.dll` in the installation directory.
//!
//! The object implements the classic shell extension interfaces:
//! - `IShellExtInit`: receives the selection through `IDataObject` (`CF_HDROP`) and
//!   stores the file paths. Folders and non-file items invalidate the selection.
//! - `IContextMenu`: validates all selected files synchronously. If they are empty,
//!   unsupported, contain a folder, or mix alias families, nothing is added to the
//!   menu. Otherwise a cascading submenu "Конвертировать"/"Convert" is added with the
//!   visible target formats for the selection's alias family, followed by a separator
//!   and "С настройками…"/"With settings…".
//!
//! Invoking a format entry launches `MediaConverter.exe` from the directory containing
//! `MediaConverterShell.dll` (never from an arbitrary location) with `--fast --to <fmt>`
//! and the selected paths (or `--paths-file` when the command line would approach the
//! Win32 limit). The settings entry launches `MediaConverter.exe --settings <paths>`.
//! The handler itself never shows UI.

use crate::locale::system_lang;
use crate::menu::{
    needs_paths_file, selection_info_from_extensions, spawn_args, target_allowed_for_family,
    visible_targets_for_family, MenuCommand,
};
use crate::process::{module_path_from_address, spawn_detached};
use mc_core::formats::TargetFormat;
use mc_core::i18n::{tr, Lang};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::Mutex;
use windows::core::{implement, Ref, Result, HRESULT, PCSTR, PCWSTR, PSTR};
use windows::Win32::Foundation::{
    E_FAIL, E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, S_FALSE, S_OK,
};
use windows::Win32::System::Com::{
    CoTaskMemAlloc, IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL,
};
use windows::Win32::System::Ole::{ReleaseStgMedium, CF_HDROP};
use windows::Win32::System::Registry::HKEY;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    DragQueryFileW, IContextMenu, IContextMenu_Impl, IShellExtInit, IShellExtInit_Impl,
    CMINVOKECOMMANDINFO, GCS_HELPTEXTW, GCS_VALIDATEW, GCS_VERBW, HDROP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, InsertMenuW, HMENU, MF_BYPOSITION, MF_POPUP,
    MF_SEPARATOR, MF_STRING,
};

/// Number of live COM objects created by this module. Used by `DllCanUnloadNow`.
static LIVE_OBJECTS: AtomicIsize = AtomicIsize::new(0);

/// Returns how many COM objects from this module are currently alive.
pub fn live_object_count() -> isize {
    LIVE_OBJECTS.load(Ordering::SeqCst)
}

struct ObjectToken;

impl ObjectToken {
    fn new() -> Self {
        LIVE_OBJECTS.fetch_add(1, Ordering::SeqCst);
        ObjectToken
    }
}

impl Drop for ObjectToken {
    fn drop(&mut self) {
        LIVE_OBJECTS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// State shared between `IShellExtInit::Initialize` and `IContextMenu` calls.
#[derive(Default)]
struct HandlerState {
    /// Selected file-system files (empty when initialization failed or saw a folder).
    paths: Vec<PathBuf>,
    /// Command table built by the most recent `QueryContextMenu`: offset 0 is the
    /// submenu root (no direct action), offsets 1.. are format commands, then settings.
    commands: Vec<Option<MenuCommand>>,
}

/// Classic context-menu handler; implements both `IContextMenu` and `IShellExtInit`.
#[implement(IContextMenu, IShellExtInit)]
struct ContextMenuHandler {
    exe_path: Option<PathBuf>,
    state: Mutex<HandlerState>,
    _token: ObjectToken,
}

impl ContextMenuHandler {
    fn new(exe_path: Option<PathBuf>) -> Self {
        Self {
            exe_path,
            state: Mutex::new(HandlerState::default()),
            _token: ObjectToken::new(),
        }
    }
}

/// Pure helper: validates selected paths as a single supported alias family.
pub fn validate_selection_paths(paths: &[PathBuf]) -> Option<crate::menu::SelectionInfo> {
    if paths.is_empty() {
        return None;
    }
    let exts: Vec<String> = paths
        .iter()
        .map(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
        })
        .collect();
    selection_info_from_extensions(exts.iter().map(|s| s.as_str()))
}

/// Builds the command table for a selection: root slot, allowed target formats in
/// canonical family order (the source's own alias family is hidden), then settings.
/// Returns `None` for empty, unsupported, or mixed-family selections.
pub fn build_menu_commands(paths: &[PathBuf]) -> Option<Vec<Option<MenuCommand>>> {
    let info = validate_selection_paths(paths)?;
    let mut commands = Vec::new();
    // Offset 0 belongs to the root popup item itself.
    commands.push(None);
    for (_, target) in visible_targets_for_family(info.family) {
        commands.push(Some(MenuCommand::Fast(target)));
    }
    commands.push(Some(MenuCommand::Settings));
    Some(commands)
}

/// Title for a command offset in the table returned by [`build_menu_commands`].
fn command_title_for_offset(
    commands: &[Option<MenuCommand>],
    offset: usize,
    lang: Lang,
) -> Option<String> {
    if commands.is_empty() {
        return None;
    }
    match offset {
        0 => Some(tr(lang, "menu.convert").to_string()),
        i => commands
            .get(i)
            .and_then(|cmd| *cmd)
            .map(|cmd| cmd.verb(lang)),
    }
}

/// Whether `offset` is a valid menu command offset for the current command table.
fn offset_is_valid(commands: &[Option<MenuCommand>], offset: usize) -> bool {
    offset == 0 || commands.get(offset).map(|c| c.is_some()).unwrap_or(false)
}

/// Extracts `CF_HDROP` file paths from the shell data object without copying them
/// through the clipboard.
fn extract_paths(data_object: &IDataObject) -> Vec<PathBuf> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    let mut medium = match unsafe { data_object.GetData(&format) } {
        Ok(m) => m,
        Err(_) => return Vec::new(),
    };
    let hdrop = HDROP(unsafe { medium.u.hGlobal }.0);
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
    let mut paths = Vec::with_capacity(count as usize);
    for i in 0..count {
        let len = unsafe { DragQueryFileW(hdrop, i, None) };
        if len == 0 {
            continue;
        }
        let mut buf = vec![0u16; len as usize + 1];
        let copied = unsafe { DragQueryFileW(hdrop, i, Some(&mut buf)) };
        if copied == 0 {
            continue;
        }
        buf.truncate(copied as usize);
        paths.push(PathBuf::from(OsString::from_wide(&buf)));
    }
    unsafe {
        ReleaseStgMedium(&mut medium);
    }
    paths
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Appends the commands (formats, separator, settings) to `submenu`.
fn populate_submenu(
    submenu: HMENU,
    commands: &[Option<MenuCommand>],
    id_cmd_first: u32,
    lang: Lang,
) -> Result<()> {
    for (offset, command) in commands.iter().enumerate() {
        let Some(command) = command else {
            continue;
        };
        if *command == MenuCommand::Settings {
            unsafe {
                AppendMenuW(submenu, MF_SEPARATOR, 0, PCWSTR::null())?;
            }
        }
        let label = wide_null(&command.verb(lang));
        let id = id_cmd_first.wrapping_add(offset as u32) as usize;
        unsafe {
            AppendMenuW(submenu, MF_STRING, id, PCWSTR(label.as_ptr()))?;
        }
    }
    Ok(())
}

/// Copies `text` into a caller-supplied UTF-16 buffer (`cchmax` includes the NUL).
fn write_wide(pszname: PSTR, cchmax: u32, text: &str) -> Result<()> {
    if pszname.0.is_null() || cchmax == 0 {
        return Err(E_POINTER.into());
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let max = (cchmax as usize).saturating_sub(1);
    let n = units.len().min(max);
    unsafe {
        let dst = pszname.0 as *mut u16;
        for (i, unit) in units.iter().take(n).enumerate() {
            *dst.add(i) = *unit;
        }
        *dst.add(n) = 0;
    }
    Ok(())
}

/// Extracts the command offset from `lpVerb` when it is a `MAKEINTRESOURCE` atom.
/// String verbs (canonical shell verbs) are not used by this handler.
fn invoke_atom_offset(lp_verb: PCSTR) -> Option<usize> {
    let raw = lp_verb.0 as usize;
    // An atom fits in the low 16 bits; string pointers have a non-zero high word.
    (raw < 0x10000).then_some(raw)
}

/// Allocates a COM-task string (UTF-16 + NUL).
fn allocate_pwstr(s: &str) -> Result<windows::core::PWSTR> {
    let units: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = units.len() * std::mem::size_of::<u16>();
    let raw = unsafe { CoTaskMemAlloc(bytes) } as *mut u16;
    if raw.is_null() {
        return Err(E_OUTOFMEMORY.into());
    }
    unsafe {
        std::ptr::copy_nonoverlapping(units.as_ptr(), raw, units.len());
    }
    Ok(windows::core::PWSTR(raw))
}

impl IShellExtInit_Impl for ContextMenuHandler_Impl {
    fn Initialize(
        &self,
        _pidlfolder: *const ITEMIDLIST,
        pdtobj: Ref<IDataObject>,
        _hkeyprogid: HKEY,
    ) -> Result<()> {
        let raw = pdtobj
            .as_ref()
            .map(extract_paths)
            .unwrap_or_default();
        // Any non-file item (for example a folder selected together with a media file)
        // invalidates the whole selection so the menu stays hidden.
        let all_files = !raw.is_empty()
            && raw
                .iter()
                .all(|p| std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false));
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.commands.clear();
        state.paths = if all_files { raw } else { Vec::new() };
        Ok(())
    }
}

impl IContextMenu_Impl for ContextMenuHandler_Impl {
    fn QueryContextMenu(
        &self,
        hmenu: HMENU,
        indexmenu: u32,
        idcmdfirst: u32,
        idcmdlast: u32,
        _uflags: u32,
    ) -> HRESULT {
        if hmenu.0.is_null() {
            return E_INVALIDARG;
        }
        let lang = system_lang();
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.commands.clear();
        let Some(commands) = build_menu_commands(&state.paths) else {
            return S_OK;
        };
        // Explorer gives a large ID range; bail out cleanly if it is too small.
        let needed = commands.len() as u32;
        if needed > idcmdlast.saturating_sub(idcmdfirst).saturating_add(1) {
            return S_OK;
        }
        let submenu = match unsafe { CreatePopupMenu() } {
            Ok(menu) if !menu.0.is_null() => menu,
            _ => return E_FAIL,
        };
        if let Err(err) = populate_submenu(submenu, &commands, idcmdfirst, lang) {
            let _ = unsafe { DestroyMenu(submenu) };
            return err.code();
        }
        let title = wide_null(tr(lang, "menu.convert"));
        let inserted = unsafe {
            InsertMenuW(
                hmenu,
                indexmenu,
                MF_BYPOSITION | MF_POPUP | MF_STRING,
                submenu.0 as usize,
                PCWSTR(title.as_ptr()),
            )
        };
        if inserted.is_err() {
            let _ = unsafe { DestroyMenu(submenu) };
            return E_FAIL;
        }
        state.commands = commands;
        // Success HRESULT whose low word is the number of command IDs needed
        // (highest offset used + 1); Explorer uses this to size the ID range.
        HRESULT(state.commands.len() as i32)
    }

    fn InvokeCommand(&self, pici: *const CMINVOKECOMMANDINFO) -> Result<()> {
        if pici.is_null() {
            return Err(E_POINTER.into());
        }
        let info = unsafe { &*pici };
        if info.cbSize < std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32 {
            return Err(E_INVALIDARG.into());
        }
        let Some(offset) = invoke_atom_offset(info.lpVerb) else {
            return Err(E_INVALIDARG.into());
        };
        let (command, paths, exe) = {
            let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let Some(Some(command)) = state.commands.get(offset).copied() else {
                return Err(E_INVALIDARG.into());
            };
            let Some(selection) = validate_selection_paths(&state.paths) else {
                return Err(E_INVALIDARG.into());
            };
            if let MenuCommand::Fast(target) = command {
                if !target_allowed_for_family(selection.family, target) {
                    return Err(E_INVALIDARG.into());
                }
            }
            let Some(exe) = self.exe_path.clone() else {
                return Err(E_FAIL.into());
            };
            (command, state.paths.clone(), exe)
        };
        launch_converter(&exe, command, &paths);
        Ok(())
    }

    fn GetCommandString(
        &self,
        idcmd: usize,
        utype: u32,
        _preserved: *const u32,
        pszname: PSTR,
        cchmax: u32,
    ) -> Result<()> {
        let lang = system_lang();
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let title = command_title_for_offset(&state.commands, idcmd, lang);
        match utype {
            GCS_VERBW | GCS_HELPTEXTW => match title {
                Some(title) => write_wide(pszname, cchmax, &title),
                None => Err(E_INVALIDARG.into()),
            },
            GCS_VALIDATEW => {
                if offset_is_valid(&state.commands, idcmd) {
                    Ok(())
                } else {
                    Err(S_FALSE.into())
                }
            }
            _ => Err(E_NOTIMPL.into()),
        }
    }
}

/// Task-memory string for callers that need one (for example shell diagnostics).
pub fn allocate_title(s: &str) -> Result<windows::core::PWSTR> {
    allocate_pwstr(s)
}

static PATHS_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes a UTF-8 (no BOM) paths file for `--paths-file`, one path per line.
/// Returns `None` if a path cannot be represented as UTF-8 or contains CR/LF.
fn write_paths_file(paths: &[PathBuf]) -> Option<PathBuf> {
    let mut text = String::new();
    for path in paths {
        let s = path.to_str()?;
        if s.contains(['\r', '\n']) {
            return None;
        }
        text.push_str(s);
        text.push('\n');
    }
    let dir = std::env::temp_dir();
    for _ in 0..64 {
        let n = PATHS_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let file = dir.join(format!(
            "mediaconverter-paths-{}-{n}-{nanos}.txt",
            std::process::id()
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)
        {
            Ok(mut f) => {
                use std::io::Write;
                if f.write_all(text.as_bytes()).is_err() || f.flush().is_err() {
                    let _ = std::fs::remove_file(&file);
                    return None;
                }
                return Some(file);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

/// Launches `MediaConverter.exe` for the selected files. Uses `--paths-file` when the
/// direct command line would approach the Win32 length limit.
pub fn launch_converter(exe: &Path, command: MenuCommand, paths: &[PathBuf]) {
    let cwd = exe.parent();
    if needs_paths_file(exe, command, paths) {
        if let Some(pf) = write_paths_file(paths) {
            let args: Vec<OsString> = spawn_args(command, paths, Some(&pf));
            match spawn_detached(exe, &args, cwd) {
                Ok(()) => return,
                Err(e) => {
                    log::warn!("could not launch {}: {e}", exe.display());
                    let _ = std::fs::remove_file(&pf);
                }
            }
        }
    }
    let args = spawn_args(command, paths, None);
    if let Err(e) = spawn_detached(exe, &args, cwd) {
        log::warn!("could not launch {}: {e}", exe.display());
    }
}

fn current_dll_exe_path() -> Option<PathBuf> {
    let dll = module_path_from_address(create_context_menu as *const ()).ok()?;
    Some(dll.parent()?.join("MediaConverter.exe"))
}

/// Creates the classic context-menu handler for the DLL. The executable is resolved
/// relative to the DLL's own module path (the installation directory).
pub fn create_context_menu() -> IContextMenu {
    ContextMenuHandler::new(current_dll_exe_path()).into()
}

/// Creates a handler with an explicit executable path (tests/diagnostics).
pub fn create_context_menu_with_exe(exe_path: &Path) -> IContextMenu {
    ContextMenuHandler::new(Some(exe_path.to_path_buf())).into()
}

/// Target formats in the handler's submenu order, for documentation/tests.
pub fn target_commands_in_order() -> Vec<&'static str> {
    TargetFormat::ALL.iter().map(|t| t.id()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Interface;
    use windows::Win32::Foundation::S_OK;
    use windows::Win32::System::Com::CoTaskMemFree;

    /// Tests that create COM objects mutate the process-wide `LIVE_OBJECTS`
    /// counter, so serialize them just like the `mc-shell` lifetime tests.
    static COUNTER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    fn commands(paths: &[PathBuf]) -> Vec<Option<MenuCommand>> {
        build_menu_commands(paths).expect("valid selection")
    }

    fn fast(commands: &[Option<MenuCommand>]) -> Vec<TargetFormat> {
        commands
            .iter()
            .flatten()
            .filter_map(|c| match c {
                MenuCommand::Fast(t) => Some(*t),
                MenuCommand::Settings => None,
            })
            .collect()
    }

    #[test]
    fn selection_validation_matches_family_rules() {
        assert!(validate_selection_paths(&[]).is_none());
        assert_eq!(
            validate_selection_paths(&[p(r"C:\a\x.jpg"), p(r"C:\a\y.jpeg"), p(r"C:\a\z.JFIF")])
                .unwrap()
                .family,
            "JPG"
        );
        assert_eq!(
            validate_selection_paths(&[p(r"C:\a\a.mp4"), p(r"C:\a\b.m4v")]).unwrap().family,
            "MP4"
        );
        assert!(validate_selection_paths(&[p(r"C:\a\x.jpg"), p(r"C:\a\y.png")]).is_none());
        assert!(validate_selection_paths(&[p(r"C:\a\x.png"), p(r"C:\a\y.txt")]).is_none());
        assert!(validate_selection_paths(&[p(r"C:\a\noext")]).is_none());
        assert!(validate_selection_paths(&[p(r"C:\a\x.exe")]).is_none());
    }

    #[test]
    fn menu_commands_follow_family_rules_and_hide_source_format() {
        let png = commands(&[p(r"C:\a\x.png")]);
        assert_eq!(fast(&png), vec![TargetFormat::Jpg, TargetFormat::Webp, TargetFormat::Bmp]);
        let jpg = commands(&[p(r"C:\a\x.jpg")]);
        assert_eq!(fast(&jpg), vec![TargetFormat::Png, TargetFormat::Webp, TargetFormat::Bmp]);
        // Alias family members share the same hidden source format and target list.
        let jpeg = commands(&[p(r"C:\a\x.jpeg")]);
        assert_eq!(fast(&jpeg), fast(&jpg));
        let mixed_same_family = commands(&[p(r"C:\a\x.jpg"), p(r"C:\a\y.jpeg")]);
        assert_eq!(mixed_same_family, jpg);
        let mp4 = commands(&[p(r"C:\a\x.mp4")]);
        assert_eq!(
            fast(&mp4),
            vec![
                TargetFormat::Mkv,
                TargetFormat::Webm,
                TargetFormat::Avi,
                TargetFormat::Gif,
                TargetFormat::Mp3
            ]
        );
        let mp4_alias = commands(&[p(r"C:\a\x.m4v")]);
        assert_eq!(mp4_alias, mp4);
        let mp3 = commands(&[p(r"C:\a\x.mp3")]);
        assert_eq!(
            fast(&mp3),
            vec![TargetFormat::Wav, TargetFormat::Flac, TargetFormat::M4a, TargetFormat::Ogg]
        );
        // Every command table is root slot, formats..., settings (separator is drawn
        // before settings, not stored as a command).
        for table in [&png, &jpg, &mp4, &mp3] {
            assert_eq!(table[0], None);
            assert_eq!(table.last().copied().flatten(), Some(MenuCommand::Settings));
            assert!(table[1..table.len() - 1].iter().all(|c| matches!(c, Some(MenuCommand::Fast(_)))));
        }
    }

    #[test]
    fn mixed_or_unsupported_selections_hide_the_menu() {
        assert!(build_menu_commands(&[]).is_none());
        assert!(build_menu_commands(&[p(r"C:\a\x.jpg"), p(r"C:\a\y.png")]).is_none());
        assert!(build_menu_commands(&[p(r"C:\a\x.png"), p(r"C:\a\y.txt")]).is_none());
        assert!(build_menu_commands(&[p(r"C:\a\folder")]).is_none());
    }

    #[test]
    fn command_titles_and_offsets_match_the_table() {
        let jpg = commands(&[p(r"C:\a\x.jpg")]);
        // Root is offset 0; formats start at 1; settings is last.
        assert_eq!(
            command_title_for_offset(&jpg, 0, Lang::Ru).as_deref(),
            Some("Конвертировать")
        );
        assert_eq!(
            command_title_for_offset(&jpg, 0, Lang::En).as_deref(),
            Some("Convert")
        );
        assert_eq!(
            command_title_for_offset(&jpg, 1, Lang::Ru).as_deref(),
            Some("PNG")
        );
        let last = jpg.len() - 1;
        assert_eq!(
            command_title_for_offset(&jpg, last, Lang::Ru).as_deref(),
            Some("С настройками…")
        );
        assert_eq!(
            command_title_for_offset(&jpg, last, Lang::En).as_deref(),
            Some("With settings…")
        );
        assert!(command_title_for_offset(&jpg, last + 1, Lang::Ru).is_none());
        assert!(command_title_for_offset(&[], 0, Lang::Ru).is_none());
        assert!(offset_is_valid(&jpg, 0));
        assert!(offset_is_valid(&jpg, last));
        assert!(!offset_is_valid(&jpg, last + 1));
    }

    #[test]
    fn invoke_atom_offsets_accept_only_integer_resource_verbs() {
        assert_eq!(invoke_atom_offset(PCSTR(0 as *const u8)), Some(0));
        assert_eq!(invoke_atom_offset(PCSTR(3 as *const u8)), Some(3));
        let text = b"open\0";
        assert_eq!(invoke_atom_offset(PCSTR(text.as_ptr())), None);
    }

    #[test]
    fn write_wide_copies_and_truncates_utf16_titles() {
        let mut buf = vec![0u16; 16];
        write_wide(PSTR(buf.as_mut_ptr() as *mut u8), buf.len() as u32, "PNG").unwrap();
        let end = buf.iter().position(|&u| u == 0).unwrap();
        assert_eq!(String::from_utf16(&buf[..end]).unwrap(), "PNG");

        let mut small = vec![0u16; 3];
        write_wide(PSTR(small.as_mut_ptr() as *mut u8), 3, "Конвертировать").unwrap();
        let end = small.iter().position(|&u| u == 0).unwrap();
        assert_eq!(end, 2);
        assert_eq!(String::from_utf16(&small[..end]).unwrap(), "Ко");
        assert!(write_wide(PSTR(std::ptr::null_mut()), 10, "x").is_err());
        assert!(write_wide(PSTR(buf.as_mut_ptr() as *mut u8), 0, "x").is_err());
    }

    #[test]
    fn handler_object_lifetime_and_interfaces() {
        let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let before = live_object_count();
        let handler = create_context_menu_with_exe(Path::new(r"C:\nowhere\MediaConverter.exe"));
        assert!(live_object_count() > before);
        let raw = handler.as_raw();
        assert!(!raw.is_null());
        // The same COM object implements both classic shell extension interfaces.
        let shell_init: IShellExtInit = handler.cast().unwrap();
        assert!(!shell_init.as_raw().is_null());
        drop(shell_init);
        drop(handler);
        assert_eq!(live_object_count(), before);
    }

    #[test]
    fn allocating_com_title_uses_task_memory() {
        let pw = allocate_title("Конвертировать").unwrap();
        unsafe {
            let mut len = 0;
            while *pw.0.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(pw.0, len));
            CoTaskMemFree(Some(pw.0 as *const core::ffi::c_void));
            assert_eq!(s, "Конвертировать");
        }
    }

    #[test]
    fn target_command_specs_cover_all_formats() {
        let specs = target_commands_in_order();
        assert_eq!(specs.len(), 14);
        let expected: Vec<&str> = TargetFormat::ALL.iter().map(|t| t.id()).collect();
        assert_eq!(specs, expected);
    }

    #[test]
    fn query_and_invoke_reject_null_menu() {
        let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let handler = create_context_menu_with_exe(Path::new(r"C:\nowhere\MediaConverter.exe"));
        let hr = unsafe { handler.QueryContextMenu(HMENU::default(), 0, 1, 0x7FFF, 0) };
        assert_eq!(hr, E_INVALIDARG);
        let err = unsafe { handler.InvokeCommand(std::ptr::null()) }.unwrap_err();
        assert_eq!(err.code(), E_POINTER);
        let _ = S_OK;
    }
}
