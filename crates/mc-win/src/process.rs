//! Win32 process management for FFmpeg/FFprobe and detached GUI launches.
//!
//! Every child is created suspended, placed in its own job object with
//! `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, and only then resumed. Cancellation
//! terminates the whole job, so FFmpeg and any helper processes die immediately.
//! stdout/stderr are connected to anonymous pipes; stdin is `NUL`.

use mc_core::paths::{to_verbatim, FsOps, RenameOutcome};
use mc_core::runner::{ChildProcess, KillHandle, ProcessApi};
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{FromRawHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, SetHandleInformation, ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS,
    ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, GENERIC_READ, HANDLE, HANDLE_FLAG_INHERIT,
    INVALID_HANDLE_VALUE, WAIT_FAILED, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, DeleteFileW, GetFileAttributesW, MoveFileExW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, INVALID_FILE_ATTRIBUTES,
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, OPEN_EXISTING,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, ResumeThread, TerminateProcess, WaitForSingleObject,
    CREATE_NO_WINDOW, CREATE_SUSPENDED, PROCESS_INFORMATION, STARTF_USESHOWWINDOW,
    STARTF_USESTDHANDLES, STARTUPINFOW,
};

use crate::wide::{from_wide_string, str_to_wide_null, to_wide_null};

const INFINITE: u32 = 0xFFFF_FFFF;
const SW_HIDE: u16 = 0;

fn last_error() -> io::Error {
    io::Error::from_raw_os_error(unsafe { GetLastError() } as i32)
}

fn win_err(code: u32) -> io::Error {
    io::Error::from_raw_os_error(code as i32)
}

/// Appends one argument to a Windows command line, applying the standard
/// MSVC/CommandLineToArgvW quoting rules. No shell is ever involved.
pub fn append_quoted_arg(out: &mut Vec<u16>, arg: &OsStr) {
    let units: Vec<u16> = arg.encode_wide().collect();
    let need_quotes = units.is_empty()
        || units
            .iter()
            .any(|&u| u == b' ' as u16 || u == b'\t' as u16 || u == b'"' as u16);
    if !need_quotes {
        out.extend_from_slice(&units);
        return;
    }
    out.push(b'"' as u16);
    let mut backslashes = 0usize;
    for u in units {
        if u == b'\\' as u16 {
            backslashes += 1;
        } else if u == b'"' as u16 {
            for _ in 0..(backslashes * 2 + 1) {
                out.push(b'\\' as u16);
            }
            out.push(b'"' as u16);
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                out.push(b'\\' as u16);
            }
            backslashes = 0;
            out.push(u);
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push(b'\\' as u16);
    }
    out.push(b'"' as u16);
}

/// Builds a command-line buffer (without terminating NUL) from an argument vector.
pub fn build_command_line(args: &[OsString]) -> Vec<u16> {
    let mut out = Vec::new();
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            out.push(b' ' as u16);
        }
        append_quoted_arg(&mut out, arg.as_os_str());
    }
    out
}

/// Length in UTF-16 code units of the command line built from `args`.
pub fn command_line_units(args: &[OsString]) -> usize {
    build_command_line(args).len()
}

/// Owns a Win32 handle and closes it on drop. Null/invalid handles are allowed
/// and ignored.
struct OwnedHandle(HANDLE);

// Win32 handles are kernel object references and may be used from any thread.
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    fn new(handle: HANDLE) -> Option<Self> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(Self(handle))
        }
    }

    fn raw(&self) -> HANDLE {
        self.0
    }

    fn into_raw(self) -> HANDLE {
        let h = self.0;
        std::mem::forget(self);
        h
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

fn inheritable_attributes() -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: 1,
    }
}

/// Creates an anonymous pipe whose write end is inheritable and read end is not.
fn create_pipe(attrs: &SECURITY_ATTRIBUTES) -> io::Result<(OwnedHandle, OwnedHandle)> {
    let mut read: HANDLE = std::ptr::null_mut();
    let mut write: HANDLE = std::ptr::null_mut();
    let ok = unsafe { CreatePipe(&mut read, &mut write, attrs, 0) };
    if ok == 0 {
        return Err(last_error());
    }
    let read = OwnedHandle::new(read).ok_or_else(|| win_err(6))?;
    let write = OwnedHandle::new(write).ok_or_else(|| win_err(6))?;
    // The child must inherit only the write end.
    let ok = unsafe { SetHandleInformation(read.raw(), HANDLE_FLAG_INHERIT, 0) };
    if ok == 0 {
        return Err(last_error());
    }
    Ok((read, write))
}

fn create_nul_stdin(attrs: &SECURITY_ATTRIBUTES) -> io::Result<OwnedHandle> {
    let name = str_to_wide_null("NUL");
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            attrs,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    OwnedHandle::new(handle).ok_or_else(last_error)
}

fn create_kill_on_close_job() -> io::Result<OwnedHandle> {
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    let job = OwnedHandle::new(job).ok_or_else(last_error)?;
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let ok = unsafe {
        SetInformationJobObject(
            job.raw(),
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    Ok(job)
}

/// Kill handle backed by the child's job object. Closing the last reference to
/// the job kills every process still associated with it.
struct WinKillHandle {
    job: Arc<OwnedHandle>,
}

impl KillHandle for WinKillHandle {
    fn kill(&self) {
        unsafe {
            TerminateJobObject(self.job.raw(), 1);
        }
    }
}

struct WinChild {
    process: OwnedHandle,
    job: Arc<OwnedHandle>,
    kill: Arc<WinKillHandle>,
    stdout: Option<File>,
    stderr: Option<File>,
}

impl ChildProcess for WinChild {
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        self.stdout
            .take()
            .map(|f| Box::new(f) as Box<dyn Read + Send>)
    }

    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        self.stderr
            .take()
            .map(|f| Box::new(f) as Box<dyn Read + Send>)
    }

    fn kill_handle(&self) -> Arc<dyn KillHandle> {
        self.kill.clone()
    }

    fn wait(&mut self) -> io::Result<i64> {
        let r = unsafe { WaitForSingleObject(self.process.raw(), INFINITE) };
        if r == WAIT_FAILED {
            return Err(last_error());
        }
        if r != WAIT_OBJECT_0 {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("unexpected wait result {r}"),
            ));
        }
        let mut code: u32 = 0;
        let ok = unsafe { GetExitCodeProcess(self.process.raw(), &mut code) };
        if ok == 0 {
            return Err(last_error());
        }
        Ok(code as i64)
    }
}

impl Drop for WinChild {
    fn drop(&mut self) {
        // If the child is still running when dropped, terminate it before the job
        // handle is released so no orphan FFmpeg keeps running.
        let alive = unsafe { WaitForSingleObject(self.process.raw(), 0) } != WAIT_OBJECT_0;
        if alive {
            unsafe {
                TerminateJobObject(self.job.raw(), 1);
            }
        }
        // `job` (Arc) is released after this Drop body; if no kill handle remains,
        // KILL_ON_JOB_CLOSE also terminates any stragglers.
    }
}

/// Real Windows process API used by mc-core's process runner.
#[derive(Debug, Default, Clone, Copy)]
pub struct WinProcessApi;

impl ProcessApi for WinProcessApi {
    fn spawn(
        &self,
        program: &Path,
        args: &[OsString],
        cwd: Option<&Path>,
    ) -> io::Result<Box<dyn ChildProcess>> {
        if program.as_os_str().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "empty program path",
            ));
        }
        let mut full_args: Vec<OsString> = Vec::with_capacity(args.len() + 1);
        full_args.push(program.as_os_str().to_os_string());
        full_args.extend(args.iter().cloned());
        let mut cmdline = build_command_line(&full_args);
        cmdline.push(0);
        let application = to_wide_null(program.as_os_str());
        let cwd_wide = cwd.map(|p| to_wide_null(p.as_os_str()));

        let attrs = inheritable_attributes();
        let (stdout_read, stdout_write) = create_pipe(&attrs)?;
        let (stderr_read, stderr_write) = create_pipe(&attrs)?;
        let stdin_nul = create_nul_stdin(&attrs)?;

        let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        si.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
        si.wShowWindow = SW_HIDE;
        si.hStdInput = stdin_nul.raw();
        si.hStdOutput = stdout_write.raw();
        si.hStdError = stderr_write.raw();

        let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            CreateProcessW(
                application.as_ptr(),
                cmdline.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1, // inherit the three pipe/device handles
                CREATE_NO_WINDOW | CREATE_SUSPENDED,
                std::ptr::null(),
                cwd_wide
                    .as_ref()
                    .map(|c| c.as_ptr())
                    .unwrap_or(std::ptr::null()),
                &si,
                &mut pi,
            )
        };
        // The parent no longer needs the child's ends of the pipes or stdin.
        drop(stdout_write);
        drop(stderr_write);
        drop(stdin_nul);
        if ok == 0 {
            return Err(last_error());
        }
        let thread = OwnedHandle::new(pi.hThread);
        let process = OwnedHandle::new(pi.hProcess)
            .ok_or_else(|| io::Error::new(io::ErrorKind::Other, "CreateProcessW returned no process handle"))?;

        let job = match create_kill_on_close_job() {
            Ok(job) => job,
            Err(e) => {
                unsafe {
                    TerminateProcess(process.raw(), 1);
                }
                return Err(e);
            }
        };
        let assigned = unsafe { AssignProcessToJobObject(job.raw(), process.raw()) };
        if assigned == 0 {
            let err = last_error();
            unsafe {
                TerminateProcess(process.raw(), 1);
            }
            return Err(err);
        }
        if let Some(thread) = thread.as_ref() {
            let resumed = unsafe { ResumeThread(thread.raw()) };
            if resumed == u32::MAX {
                let err = last_error();
                unsafe {
                    TerminateJobObject(job.raw(), 1);
                }
                return Err(err);
            }
        }
        // Close the primary thread handle immediately; the process handle is kept for waiting.
        drop(thread);

        let job = Arc::new(job);
        let kill = Arc::new(WinKillHandle { job: job.clone() });

        let stdout_file = unsafe { File::from_raw_handle(stdout_read.into_raw() as RawHandle) };
        let stderr_file = unsafe { File::from_raw_handle(stderr_read.into_raw() as RawHandle) };

        Ok(Box::new(WinChild {
            process,
            job,
            kill,
            stdout: Some(stdout_file),
            stderr: Some(stderr_file),
        }))
    }
}

/// Spawns a detached process without pipes and without waiting. Used by the COM
/// handler to launch `MediaConverter.exe`; the new process is not tied to the
/// caller's job object.
pub fn spawn_detached(program: &Path, args: &[OsString], cwd: Option<&Path>) -> io::Result<()> {
    if program.as_os_str().is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty program path"));
    }
    let mut full_args: Vec<OsString> = Vec::with_capacity(args.len() + 1);
    full_args.push(program.as_os_str().to_os_string());
    full_args.extend(args.iter().cloned());
    let mut cmdline = build_command_line(&full_args);
    cmdline.push(0);
    let application = to_wide_null(program.as_os_str());
    let cwd_wide = cwd.map(|p| to_wide_null(p.as_os_str()));
    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        CreateProcessW(
            application.as_ptr(),
            cmdline.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_NO_WINDOW,
            std::ptr::null(),
            cwd_wide.as_ref().map(|c| c.as_ptr()).unwrap_or(std::ptr::null()),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    if !pi.hThread.is_null() {
        unsafe {
            CloseHandle(pi.hThread);
        }
    }
    if !pi.hProcess.is_null() {
        unsafe {
            CloseHandle(pi.hProcess);
        }
    }
    Ok(())
}

/// Returns the path of the module containing `address` (for locating the DLL
/// that hosts the COM handler).
pub fn module_path_from_address(address: *const ()) -> io::Result<PathBuf> {
    let mut module: HANDLE = std::ptr::null_mut();
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let ok = unsafe {
        GetModuleHandleExW(
            flags,
            address as *const u16,
            &mut module as *mut HANDLE as *mut _,
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    module_file_name(module)
}

/// Reads the file name of a module handle into a `PathBuf`.
pub fn module_file_name(module: HANDLE) -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 260];
    loop {
        let len = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) };
        if len == 0 {
            return Err(last_error());
        }
        let len = len as usize;
        if len < buf.len() {
            return Ok(PathBuf::from(from_wide_string(&buf[..len])));
        }
        // Buffer too small: retry with a larger one (long paths can exceed MAX_PATH).
        if buf.len() >= 65_536 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "module path exceeds 65536 UTF-16 units",
            ));
        }
        let new_len = (buf.len() * 2).min(65_536);
        buf.resize(new_len, 0);
    }
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Real filesystem operations for `mc-core` (`FsOps`), using verbatim long paths.
#[derive(Debug, Default, Clone, Copy)]
pub struct WinFs;

impl WinFs {
    pub fn new() -> Self {
        Self
    }
}

impl FsOps for WinFs {
    fn exists(&self, path: &Path) -> bool {
        let wide = to_wide_null(to_verbatim(path).as_os_str());
        let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
        attrs != INVALID_FILE_ATTRIBUTES
    }

    fn is_dir(&self, path: &Path) -> bool {
        let wide = to_wide_null(to_verbatim(path).as_os_str());
        let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
        attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0
    }

    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<RenameOutcome> {
        let from_w = to_wide_null(to_verbatim(from).as_os_str());
        let to_w = to_wide_null(to_verbatim(to).as_os_str());
        // No MOVEFILE_REPLACE_EXISTING: an existing destination must never be overwritten.
        let ok = unsafe { MoveFileExW(from_w.as_ptr(), to_w.as_ptr(), MOVEFILE_WRITE_THROUGH) };
        if ok != 0 {
            return Ok(RenameOutcome::Ok);
        }
        let code = unsafe { GetLastError() };
        if code == ERROR_ALREADY_EXISTS || code == ERROR_FILE_EXISTS {
            Ok(RenameOutcome::AlreadyExists)
        } else {
            Err(win_err(code))
        }
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        let wide = to_wide_null(to_verbatim(path).as_os_str());
        let ok = unsafe { DeleteFileW(wide.as_ptr()) };
        if ok != 0 {
            return Ok(());
        }
        let code = unsafe { GetLastError() };
        if code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND {
            Ok(())
        } else {
            Err(win_err(code))
        }
    }

    fn atomic_write_replace(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let parent_verbatim = to_verbatim(parent);
        std::fs::create_dir_all(&parent_verbatim)?;
        let pid = std::process::id();
        let mut last_err: Option<io::Error> = None;
        for _ in 0..64 {
            let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let tmp = parent.join(format!(".mediaconverter-{pid}-{n}.tmp"));
            let tmp_verbatim = to_verbatim(&tmp);
            let mut file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_verbatim)
            {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    last_err = Some(e);
                    continue;
                }
                Err(e) => return Err(e),
            };
            let write_result = file.write_all(bytes).and_then(|_| file.flush());
            drop(file);
            if let Err(e) = write_result {
                let _ = std::fs::remove_file(&tmp_verbatim);
                return Err(e);
            }
            let target_verbatim = to_verbatim(path);
            let src_w = to_wide_null(tmp_verbatim.as_os_str());
            let dst_w = to_wide_null(target_verbatim.as_os_str());
            let ok = unsafe {
                MoveFileExW(
                    src_w.as_ptr(),
                    dst_w.as_ptr(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            };
            if ok != 0 {
                return Ok(());
            }
            let err = last_error();
            let _ = std::fs::remove_file(&tmp_verbatim);
            return Err(err);
        }
        Err(last_err.unwrap_or_else(|| io::Error::new(io::ErrorKind::AlreadyExists, "could not allocate temp file")))
    }

    fn write_file(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let verbatim = to_verbatim(path);
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&verbatim)?;
        file.write_all(bytes)?;
        file.flush()
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        std::fs::create_dir_all(to_verbatim(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cli(args: &[&str]) -> String {
        let argv: Vec<OsString> = args.iter().map(OsString::from).collect();
        String::from_utf16_lossy(&build_command_line(&argv))
    }

    #[test]
    fn quoting_rules() {
        assert_eq!(cli(&["C:\\Program Files\\MediaConverter.exe"]), "\"C:\\Program Files\\MediaConverter.exe\"");
        assert_eq!(cli(&["plain", "a&b"]), "plain a&b");
        assert_eq!(cli(&["", "x"]), "\"\" x");
        assert_eq!(cli(&["a b", "c\"d"]), "\"a b\" \"c\\\"d\"");
        assert_eq!(cli(&["a\\b\\"]), "a\\b\\");
        // Trailing backslashes before a closing quote must be doubled.
        assert_eq!(cli(&["C:\\dir with space\\"]), "\"C:\\dir with space\\\\\"");
        // Backslashes before an embedded quote: 2n+1.
        assert_eq!(cli(&["a b\\\"c"]), "\"a b\\\\\\\"c\"");
        assert_eq!(cli(&["C:\\Кириллица\\файл (1).png"]), "\"C:\\Кириллица\\файл (1).png\"");
    }

    #[test]
    fn command_line_length_matches() {
        let args: Vec<OsString> = vec!["C:\\a b\\x.exe".into(), "--fast".into(), "file name.png".into()];
        assert_eq!(command_line_units(&args), build_command_line(&args).len());
    }

    #[test]
    fn winfs_basic_operations() {
        let dir = std::env::temp_dir().join(format!("mc-win-test-{}-{}", std::process::id(), TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        let fs = WinFs;
        fs.create_dir_all(&dir).unwrap();
        assert!(fs.exists(&dir));
        assert!(fs.is_dir(&dir));
        let a = dir.join("a.txt");
        fs.write_file(&a, b"hello").unwrap();
        assert!(fs.exists(&a));
        assert!(!fs.is_dir(&a));
        let b = dir.join("b.txt");
        assert_eq!(fs.rename_noreplace(&a, &b).unwrap(), RenameOutcome::Ok);
        assert!(!fs.exists(&a));
        assert!(fs.exists(&b));
        // Rename onto existing destination must not overwrite.
        fs.write_file(&a, b"second").unwrap();
        assert_eq!(fs.rename_noreplace(&a, &b).unwrap(), RenameOutcome::AlreadyExists);
        assert_eq!(std::fs::read(&b).unwrap(), b"hello");
        assert_eq!(std::fs::read(&a).unwrap(), b"second");
        fs.atomic_write_replace(&b, b"replaced").unwrap();
        assert_eq!(std::fs::read(&b).unwrap(), b"replaced");
        fs.remove_file(&b).unwrap();
        fs.remove_file(&b).unwrap(); // idempotent
        assert!(!fs.exists(&b));
        fs.remove_file(&a).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spawn_captures_and_waits() {
        // Use cmd.exe only in this unit test to exercise the Win32 pipe/job plumbing.
        let api = WinProcessApi;
        let args: Vec<OsString> = ["/C", "echo hello-out & echo hello-err 1>&2 & exit /b 7"]
            .iter()
            .map(OsString::from)
            .collect();
        let program = Path::new(r"C:\Windows\System32\cmd.exe");
        let mut child = api.spawn(program, &args, None).unwrap();
        let mut out = child.take_stdout().unwrap();
        let mut err = child.take_stderr().unwrap();
        let out_thread = std::thread::spawn(move || {
            let mut v = String::new();
            let _ = out.read_to_string(&mut v);
            v
        });
        let err_thread = std::thread::spawn(move || {
            let mut v = String::new();
            let _ = err.read_to_string(&mut v);
            v
        });
        let code = child.wait().unwrap();
        let out = out_thread.join().unwrap();
        let err = err_thread.join().unwrap();
        assert_eq!(code, 7);
        assert!(out.contains("hello-out"), "stdout was {out:?}");
        assert!(err.contains("hello-err"), "stderr was {err:?}");
    }

    #[test]
    fn spawned_child_is_terminated_with_job() {
        let api = WinProcessApi;
        let args: Vec<OsString> = ["/C", "ping -n 30 127.0.0.1 > NUL"]
            .iter()
            .map(OsString::from)
            .collect();
        let program = Path::new(r"C:\Windows\System32\cmd.exe");
        let mut child = api.spawn(program, &args, None).unwrap();
        let kill = child.kill_handle();
        let start = std::time::Instant::now();
        kill.kill();
        let code = child.wait().unwrap();
        assert_ne!(code, 0);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn module_path_lookup_returns_existing_file() {
        let path = module_path_from_address(module_path_from_address as *const ());
        // The test binary itself is a module; its path must exist and be a file.
        let path = path.expect("module path");
        assert!(path.is_file(), "module path {:?}", path);
    }
}
