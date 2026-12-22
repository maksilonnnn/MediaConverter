//! Explorer context-menu COM handler (Plan B, §5.2).
//!
//! The handler is registered per-user under
//! `HKCU\Software\Classes\SystemFileAssociations\<ext>\shell\MediaConverter` via
//! `ExplorerCommandHandler={CLSID}` and exposes a root `IExplorerCommand` with format
//! subcommands and the "With settings…" action. `GetState` validates the current
//! Explorer selection synchronously and cheaply: it returns `ECS_HIDDEN` for mixed
//! alias families, unsupported extensions, folders and empty selections, and
//! `ECS_ENABLED` for a valid single-family selection. `Invoke` launches
//! `MediaConverter.exe` from the directory containing `MediaConverterShell.dll`
//! (never from an arbitrary location) and never shows UI itself.

use crate::locale::system_lang;
use crate::menu::{
    all_format_subcommands, needs_paths_file, selection_info_from_extensions, spawn_args,
    target_allowed_for_family, MenuCommand, SelectionInfo,
};
use crate::process::{module_path_from_address, spawn_detached};
use mc_core::formats::TargetFormat;
use mc_core::i18n::tr;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::Mutex;
use windows::core::{implement, Ref, Result, GUID, HRESULT, PWSTR};
use windows::Win32::Foundation::E_NOTIMPL;
use windows::Win32::System::Com::{CoTaskMemAlloc, CoTaskMemFree};
use windows::Win32::System::SystemServices::{SFGAO_FILESYSTEM, SFGAO_FOLDER};
use windows::Win32::UI::Shell::{
    IEnumExplorerCommand, IEnumExplorerCommand_Impl, IExplorerCommand, IExplorerCommand_Impl,
    IShellItemArray, ECF_HASSUBCOMMANDS, ECF_ISSEPARATOR, ECS_ENABLED, ECS_HIDDEN, SIGDN_FILESYSPATH,
};

/// Number of live COM objects created by this DLL. Used by `DllCanUnloadNow`.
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

/// Kind of command implemented by [`ExplorerCommand`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommandKind {
    Root,
    Fast(TargetFormat),
    Settings,
    Separator,
}

impl CommandKind {
    fn menu_command(self) -> Option<MenuCommand> {
        match self {
            CommandKind::Fast(t) => Some(MenuCommand::Fast(t)),
            CommandKind::Settings => Some(MenuCommand::Settings),
            CommandKind::Root | CommandKind::Separator => None,
        }
    }

    fn canonical_guid(self) -> GUID {
        // Stable per-command GUIDs; the different prefixes keep them distinct.
        let tag: u128 = match self {
            CommandKind::Root => 0x4D43_0001_0000_4000_8000_0000_0000_0001,
            CommandKind::Fast(t) => {
                let idx = TargetFormat::ALL.iter().position(|x| *x == t).unwrap_or(0) as u128 + 1;
                0x4D43_0100_0000_4000_8000_0000_0000_0000 | idx
            }
            CommandKind::Settings => 0x4D43_0200_0000_4000_8000_0000_0000_0001,
            CommandKind::Separator => 0x4D43_0300_0000_4000_8000_0000_0000_0001,
        };
        GUID::from_u128(tag)
    }
}

/// Pure helper: validates selected paths as a single supported alias family.
pub fn validate_selection_paths(paths: &[PathBuf]) -> Option<SelectionInfo> {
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

/// Pure helper: whether `kind` is enabled for a selection with the given paths.
pub fn command_state_for_paths(kind_is_root: bool, target: Option<TargetFormat>, paths: &[PathBuf]) -> bool {
    if kind_is_root {
        return validate_selection_paths(paths).is_some();
    }
    let Some(info) = validate_selection_paths(paths) else {
        return false;
    };
    match target {
        Some(t) => target_allowed_for_family(info.family, t),
        None => true,
    }
}

#[implement(IExplorerCommand)]
struct ExplorerCommand {
    kind: CommandKind,
    exe_path: Option<PathBuf>,
    _token: ObjectToken,
}

impl ExplorerCommand {
    fn new(kind: CommandKind, exe_path: Option<PathBuf>) -> Self {
        Self {
            kind,
            exe_path,
            _token: ObjectToken::new(),
        }
    }

    fn title(&self) -> String {
        let lang = system_lang();
        match self.kind {
            CommandKind::Root => tr(lang, "menu.convert").to_string(),
            CommandKind::Fast(t) => t.display_name().to_string(),
            CommandKind::Settings => tr(lang, "menu.settings").to_string(),
            // Separators have no visible title, but GetTitle still returns a
            // valid (empty) COM-allocated string rather than a null pointer.
            CommandKind::Separator => String::new(),
        }
    }

    fn state(&self, array: Ref<IShellItemArray>) -> u32 {
        let valid = selection_paths(&array)
            .map(|paths| command_state_for_paths(self.kind == CommandKind::Root, None, &paths))
            .unwrap_or(false);
        // Fast targets need the target-specific check.
        let enabled = match self.kind {
            CommandKind::Fast(t) => selection_paths(&array)
                .map(|paths| command_state_for_paths(false, Some(t), &paths))
                .unwrap_or(false),
            _ => valid,
        };
        if enabled {
            ECS_ENABLED.0 as u32
        } else {
            ECS_HIDDEN.0 as u32
        }
    }

    fn invoke(&self, array: Ref<IShellItemArray>) {
        let Some(cmd) = self.kind.menu_command() else {
            return;
        };
        let Some(exe) = self.exe_path.as_deref() else {
            return;
        };
        let Some(paths) = selection_paths(&array) else {
            return;
        };
        let Some(info) = validate_selection_paths(&paths) else {
            return;
        };
        if let MenuCommand::Fast(t) = cmd {
            if !target_allowed_for_family(info.family, t) {
                return;
            }
        }
        launch_converter(exe, cmd, &paths);
    }
}

impl IExplorerCommand_Impl for ExplorerCommand_Impl {
    fn GetTitle(&self, _psiitemarray: Ref<IShellItemArray>) -> Result<PWSTR> {
        allocate_pwstr(&self.title())
    }

    fn GetIcon(&self, _psiitemarray: Ref<IShellItemArray>) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetToolTip(&self, _psiitemarray: Ref<IShellItemArray>) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetCanonicalName(&self) -> Result<GUID> {
        Ok(self.kind.canonical_guid())
    }

    fn GetState(&self, psiitemarray: Ref<IShellItemArray>, _foktobeslow: windows::core::BOOL) -> Result<u32> {
        Ok(self.state(psiitemarray))
    }

    fn Invoke(
        &self,
        psiitemarray: Ref<IShellItemArray>,
        _pbc: Ref<windows::Win32::System::Com::IBindCtx>,
    ) -> Result<()> {
        self.invoke(psiitemarray);
        Ok(())
    }

    fn GetFlags(&self) -> Result<u32> {
        let flags = match self.kind {
            CommandKind::Root => ECF_HASSUBCOMMANDS.0 as u32,
            CommandKind::Separator => ECF_ISSEPARATOR.0 as u32,
            _ => 0,
        };
        Ok(flags)
    }

    fn EnumSubCommands(&self) -> Result<IEnumExplorerCommand> {
        let items: Vec<CommandKind> = match self.kind {
            CommandKind::Root => {
                let mut v: Vec<CommandKind> = all_format_subcommands()
                    .into_iter()
                    .map(|c| match c {
                        MenuCommand::Fast(t) => CommandKind::Fast(t),
                        MenuCommand::Settings => CommandKind::Settings,
                    })
                    .collect();
                v.push(CommandKind::Settings);
                let mut with_sep = Vec::with_capacity(v.len() + 1);
                for item in v {
                    if item == CommandKind::Settings {
                        with_sep.push(CommandKind::Separator);
                    }
                    with_sep.push(item);
                }
                with_sep
            }
            _ => Vec::new(),
        };
        let exe = self.exe_path.clone();
        let enum_obj: IEnumExplorerCommand = SubCommandEnum {
            items,
            exe_path: exe,
            pos: Mutex::new(0),
            _token: ObjectToken::new(),
        }
        .into();
        Ok(enum_obj)
    }
}

#[implement(IEnumExplorerCommand)]
struct SubCommandEnum {
    items: Vec<CommandKind>,
    exe_path: Option<PathBuf>,
    pos: Mutex<usize>,
    _token: ObjectToken,
}

impl IEnumExplorerCommand_Impl for SubCommandEnum_Impl {
    fn Next(
        &self,
        celt: u32,
        puicommand: *mut Option<IExplorerCommand>,
        pceltfetched: *mut u32,
    ) -> HRESULT {
        unsafe {
            if puicommand.is_null() && celt > 0 {
                if !pceltfetched.is_null() {
                    *pceltfetched = 0;
                }
                return windows::Win32::Foundation::E_POINTER;
            }
            let mut pos = self.pos.lock().unwrap_or_else(|p| p.into_inner());
            let mut fetched = 0u32;
            for i in 0..celt as usize {
                let Some(kind) = self.items.get(*pos + i).copied() else {
                    break;
                };
                let cmd: IExplorerCommand =
                    ExplorerCommand::new(kind, self.exe_path.clone()).into();
                // The caller owns this output slot and its previous contents are
                // uninitialized memory: write the new interface pointer without
                // reading or dropping the old value.
                std::ptr::write(puicommand.add(i), Some(cmd));
                fetched += 1;
            }
            *pos = (*pos + fetched as usize).min(self.items.len());
            if !pceltfetched.is_null() {
                *pceltfetched = fetched;
            }
            drop(pos);
            if fetched == celt {
                HRESULT(0)
            } else {
                // S_FALSE: fewer than requested elements were returned.
                HRESULT(1)
            }
        }
    }

    fn Skip(&self, celt: u32) -> Result<()> {
        let mut pos = self.pos.lock().unwrap_or_else(|p| p.into_inner());
        *pos = (*pos + celt as usize).min(self.items.len());
        Ok(())
    }

    fn Reset(&self) -> Result<()> {
        let mut pos = self.pos.lock().unwrap_or_else(|p| p.into_inner());
        *pos = 0;
        Ok(())
    }

    fn Clone(&self) -> Result<IEnumExplorerCommand> {
        let pos = *self.pos.lock().unwrap_or_else(|p| p.into_inner());
        let cloned: IEnumExplorerCommand = SubCommandEnum {
            items: self.items.clone(),
            exe_path: self.exe_path.clone(),
            pos: Mutex::new(pos),
            _token: ObjectToken::new(),
        }
        .into();
        Ok(cloned)
    }
}

/// Allocates a COM-task string (UTF-16 + NUL) for Explorer.
fn allocate_pwstr(s: &str) -> Result<PWSTR> {
    let units: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = units.len() * std::mem::size_of::<u16>();
    let raw = unsafe { CoTaskMemAlloc(bytes) } as *mut u16;
    if raw.is_null() {
        return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into());
    }
    unsafe {
        std::ptr::copy_nonoverlapping(units.as_ptr(), raw, units.len());
    }
    Ok(PWSTR(raw))
}

/// Extracts the file-system paths of an Explorer selection. Returns `None` when the
/// array is null/empty, an item is not a filesystem file, or a path cannot be read.
fn selection_paths(array: &Ref<IShellItemArray>) -> Option<Vec<PathBuf>> {
    let array = array.as_ref()?;
    let count = unsafe { array.GetCount() }.ok()?;
    if count == 0 {
        return None;
    }
    let mut paths = Vec::with_capacity(count as usize);
    for i in 0..count {
        let item = unsafe { array.GetItemAt(i) }.ok()?;
        let mask = SFGAO_FILESYSTEM | SFGAO_FOLDER;
        let attrs = match unsafe { item.GetAttributes(mask) } {
            Ok(a) => a,
            Err(_) => return None,
        };
        if (attrs.0 & SFGAO_FILESYSTEM.0) == 0 || (attrs.0 & SFGAO_FOLDER.0) != 0 {
            return None;
        }
        let name = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }.ok()?;
        if name.0.is_null() {
            return None;
        }
        let mut len = 0usize;
        unsafe {
            while *name.0.add(len) != 0 {
                len += 1;
            }
            let units = std::slice::from_raw_parts(name.0, len);
            let os = OsString::from_wide(units);
            CoTaskMemFree(Some(name.0 as *const core::ffi::c_void));
            paths.push(PathBuf::from(os));
        }
    }
    Some(paths)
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
    let dll = module_path_from_address(create_root_command as *const ()).ok()?;
    Some(dll.parent()?.join("MediaConverter.exe"))
}

/// Creates the root `IExplorerCommand` object for the DLL. The executable is resolved
/// relative to the DLL's own module path (the installation directory).
pub fn create_root_command() -> IExplorerCommand {
    ExplorerCommand::new(CommandKind::Root, current_dll_exe_path()).into()
}

/// Creates a command object for tests or diagnostics with an explicit executable path.
pub fn create_root_command_with_exe(exe_path: &Path) -> IExplorerCommand {
    ExplorerCommand::new(CommandKind::Root, Some(exe_path.to_path_buf())).into()
}

/// Formats used by the root enumerator, for documentation/tests.
pub fn root_subcommand_specs() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = TargetFormat::ALL.iter().map(|t| t.id()).collect();
    out.push("separator");
    out.push("settings");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Interface;

    /// Tests that create COM objects mutate the process-wide `LIVE_OBJECTS`
    /// counter, so serialize them just like the `mc-shell` lifetime tests.
    static COUNTER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn canonical_guids_are_unique() {
        let mut kinds = vec![CommandKind::Root, CommandKind::Settings, CommandKind::Separator];
        for t in TargetFormat::ALL {
            kinds.push(CommandKind::Fast(t));
        }
        let mut guids: Vec<String> = kinds
            .iter()
            .map(|k| format!("{:?}", k.canonical_guid()))
            .collect();
        guids.sort();
        guids.dedup();
        assert_eq!(guids.len(), kinds.len());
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
    fn state_rules_for_root_and_formats() {
        let png = vec![p(r"C:\a\x.png")];
        let jpg = vec![p(r"C:\a\x.jpg")];
        let mp4 = vec![p(r"C:\a\x.mp4")];
        let mixed = vec![p(r"C:\a\x.png"), p(r"C:\a\y.jpg")];
        assert!(command_state_for_paths(true, None, &png));
        assert!(!command_state_for_paths(true, None, &[]));
        assert!(!command_state_for_paths(true, None, &mixed));
        assert!(command_state_for_paths(false, Some(TargetFormat::Jpg), &png));
        assert!(!command_state_for_paths(false, Some(TargetFormat::Png), &png));
        assert!(!command_state_for_paths(false, Some(TargetFormat::Jpg), &jpg));
        assert!(!command_state_for_paths(false, Some(TargetFormat::Mp4), &png));
        assert!(command_state_for_paths(false, Some(TargetFormat::Mkv), &mp4));
        assert!(!command_state_for_paths(false, Some(TargetFormat::Mp4), &mp4));
        assert!(command_state_for_paths(false, None, &png)); // settings
        assert!(!command_state_for_paths(false, None, &mixed));
    }

    #[test]
    fn root_subcommands_order_and_targets() {
        let specs = root_subcommand_specs();
        assert_eq!(specs.len(), 16);
        assert_eq!(&specs[14..], ["separator", "settings"]);
        let targets: Vec<&str> = specs[..14].to_vec();
        let expected: Vec<&str> = TargetFormat::ALL.iter().map(|t| t.id()).collect();
        assert_eq!(targets, expected);
    }

    #[test]
    fn root_object_creation_tracks_live_count_and_activation() {
        let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        // Root object exposes the expected COM identity and flags via raw vtable calls.
        let before = live_object_count();
        let root = create_root_command_with_exe(Path::new(r"C:\nowhere\MediaConverter.exe"));
        assert!(live_object_count() > before);
        let raw = root.as_raw();
        assert!(!raw.is_null());
        // QueryInterface(IUnknown) works on generated implementation types.
        let unk: windows::core::IUnknown = root.cast().unwrap();
        assert!(!unk.as_raw().is_null());
        drop(unk);
        drop(root);
        // Live count returns to baseline once all interface references are released.
        assert_eq!(live_object_count(), before);
    }

    #[test]
    fn allocations_use_com_task_memory() {
        let pw = allocate_pwstr("Конвертировать").unwrap();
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

    fn take_com_string(pw: PWSTR) -> String {
        assert!(!pw.0.is_null(), "COM string must not be null");
        unsafe {
            let mut len = 0usize;
            while *pw.0.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(pw.0, len));
            CoTaskMemFree(Some(pw.0 as *const core::ffi::c_void));
            s
        }
    }

    #[test]
    fn root_and_subcommand_titles_and_flags() {
        let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        use windows::Win32::UI::Shell::{ECF_HASSUBCOMMANDS, ECF_ISSEPARATOR};
        let lang = system_lang();
        let root = create_root_command_with_exe(Path::new(r"C:\nowhere\MediaConverter.exe"));
        assert_eq!(
            take_com_string(unsafe { root.GetTitle(None) }.unwrap()),
            tr(lang, "menu.convert")
        );
        let root_flags = unsafe { root.GetFlags() }.unwrap();
        assert_eq!(root_flags & ECF_HASSUBCOMMANDS.0 as u32, ECF_HASSUBCOMMANDS.0 as u32);

        let enumerator = unsafe { root.EnumSubCommands() }.unwrap();
        let mut items: [Option<IExplorerCommand>; 16] = std::array::from_fn(|_| None);
        let mut fetched = 0u32;
        let hr = unsafe { enumerator.Next(&mut items, Some(&mut fetched)) };
        assert_eq!(hr, windows::Win32::Foundation::S_OK);
        assert_eq!(fetched, 16);

        let titles: Vec<String> = items
            .iter()
            .map(|cmd| {
                let cmd = cmd.as_ref().expect("fetched command");
                take_com_string(unsafe { cmd.GetTitle(None) }.unwrap())
            })
            .collect();
        let mut expected: Vec<String> = TargetFormat::ALL
            .iter()
            .map(|t| t.display_name().to_string())
            .collect();
        expected.push(String::new()); // separator title is an allocated empty string
        expected.push(tr(lang, "menu.settings").to_string());
        assert_eq!(titles, expected);

        // Format subcommands are normal items; the separator carries ECF_ISSEPARATOR.
        assert_eq!(unsafe { items[0].as_ref().unwrap().GetFlags() }.unwrap(), 0);
        let separator = items[14].as_ref().unwrap();
        let sep_flags = unsafe { separator.GetFlags() }.unwrap();
        assert_eq!(sep_flags & ECF_ISSEPARATOR.0 as u32, ECF_ISSEPARATOR.0 as u32);
        let _ = root;
    }

    #[test]
    fn enum_next_handles_uninitialized_slots_and_remainders() {
        let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        use windows::Win32::Foundation::{E_POINTER, S_FALSE, S_OK};
        let root = create_root_command_with_exe(Path::new(r"C:\nowhere\MediaConverter.exe"));
        let enumerator = unsafe { root.EnumSubCommands() }.unwrap();

        // Explorer passes uninitialized output storage. Call the raw vtable with a
        // garbage-filled CoTaskMem buffer; the implementation must overwrite slots
        // without reading/dropping their previous contents.
        const REQUESTED: usize = 8;
        let bytes = REQUESTED * std::mem::size_of::<Option<IExplorerCommand>>();
        let mem = unsafe { CoTaskMemAlloc(bytes) } as *mut Option<IExplorerCommand>;
        assert!(!mem.is_null());
        unsafe {
            std::ptr::write_bytes(mem as *mut u8, 0xFF, bytes);
        }
        let mut fetched = 0u32;
        let hr = unsafe {
            (Interface::vtable(&enumerator).Next)(
                enumerator.as_raw(),
                REQUESTED as u32,
                mem as *mut *mut core::ffi::c_void,
                &mut fetched,
            )
        };
        assert_eq!(hr, S_OK);
        assert_eq!(fetched, REQUESTED as u32);
        unsafe {
            for i in 0..REQUESTED {
                assert!((*mem.add(i)).is_some(), "slot {i} was not written");
            }
        }

        // The root has 16 entries: 8 remain, and a request for 10 gets S_FALSE.
        let mut rest: [Option<IExplorerCommand>; 10] = std::array::from_fn(|_| None);
        let mut fetched_rest = 0u32;
        let hr = unsafe { enumerator.Next(&mut rest, Some(&mut fetched_rest)) };
        assert_eq!(hr, S_FALSE);
        assert_eq!(fetched_rest, 8);
        assert!(rest.iter().take(8).all(Option::is_some));
        assert!(rest.iter().skip(8).all(Option::is_none));

        // Exhausted enumerator yields S_FALSE with zero fetched and writes nothing.
        let mut empty: [Option<IExplorerCommand>; 4] = std::array::from_fn(|_| None);
        let mut fetched_empty = 99u32;
        let hr = unsafe { enumerator.Next(&mut empty, Some(&mut fetched_empty)) };
        assert_eq!(hr, S_FALSE);
        assert_eq!(fetched_empty, 0);
        assert!(empty.iter().all(Option::is_none));

        // Null output buffer with celt > 0 is rejected without touching state.
        let mut fetched_null = 7u32;
        let hr = unsafe {
            (Interface::vtable(&enumerator).Next)(
                enumerator.as_raw(),
                1,
                std::ptr::null_mut(),
                &mut fetched_null,
            )
        };
        assert_eq!(hr, E_POINTER);
        assert_eq!(fetched_null, 0);

        unsafe {
            for i in 0..REQUESTED {
                drop(std::ptr::read(mem.add(i)));
            }
            CoTaskMemFree(Some(mem as *const core::ffi::c_void));
        }
        drop(rest);
        drop(empty);
        drop(enumerator);
        drop(root);
    }
}
