//! Child process abstraction and helpers for running FFmpeg/FFprobe:
//! capture mode (ffprobe, version checks, subtitle extraction) and streaming mode
//! (conversion with `-progress pipe:1`), with cancellation, timeouts and stderr tail capture.

use crate::progress::{ProgressParser, ProgressUpdate};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Cooperative cancellation flag shared between UI and background worker.
#[derive(Debug, Clone, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Handle that terminates a spawned process together with its job object.
pub trait KillHandle: Send + Sync {
    fn kill(&self);
}

/// A spawned child process with piped stdout/stderr.
pub trait ChildProcess: Send {
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>>;
    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>>;
    fn kill_handle(&self) -> Arc<dyn KillHandle>;
    /// Waits for process termination and returns its exit code.
    fn wait(&mut self) -> std::io::Result<i64>;
}

/// OS process API. Implemented in `mc-win::process` (job objects, `CREATE_NO_WINDOW`).
pub trait ProcessApi: Send + Sync {
    fn spawn(
        &self,
        program: &Path,
        args: &[OsString],
        cwd: Option<&Path>,
    ) -> std::io::Result<Box<dyn ChildProcess>>;
}

#[derive(Debug)]
pub enum RunError {
    Spawn(std::io::Error),
    Wait(std::io::Error),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunError::Spawn(e) => write!(f, "failed to start process: {e}"),
            RunError::Wait(e) => write!(f, "failed to wait for process: {e}"),
        }
    }
}

impl std::error::Error for RunError {}

/// Result of a captured (non-streaming) run.
#[derive(Debug, Clone, Default)]
pub struct CaptureOutcome {
    pub exit_code: Option<i64>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub cancelled: bool,
    pub timed_out: bool,
}

impl CaptureOutcome {
    pub fn success(&self) -> bool {
        self.exit_code == Some(0) && !self.cancelled && !self.timed_out
    }
    pub fn stdout_string(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    pub fn stderr_string(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

/// Monitors cancellation and timeout while the caller blocks in `wait()`.
struct Watchdog {
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

fn spawn_watchdog(
    kill: Arc<dyn KillHandle>,
    cancel: CancelFlag,
    timeout: Option<Duration>,
    killed_by_cancel: Arc<AtomicBool>,
    timed_out: Arc<AtomicBool>,
) -> Watchdog {
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let handle = std::thread::Builder::new()
        .name("mc-watchdog".into())
        .spawn(move || {
            let start = Instant::now();
            loop {
                if stop2.load(Ordering::SeqCst) {
                    break;
                }
                if cancel.is_cancelled() {
                    killed_by_cancel.store(true, Ordering::SeqCst);
                    kill.kill();
                    break;
                }
                if let Some(limit) = timeout {
                    if start.elapsed() >= limit {
                        timed_out.store(true, Ordering::SeqCst);
                        kill.kill();
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        })
        .ok();
    Watchdog { stop, handle }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Runs a process and captures its stdout and stderr fully.
pub fn run_capture(
    api: &dyn ProcessApi,
    program: &Path,
    args: &[OsString],
    cwd: Option<&Path>,
    cancel: &CancelFlag,
    timeout: Option<Duration>,
) -> Result<CaptureOutcome, RunError> {
    let mut child = api.spawn(program, args, cwd).map_err(RunError::Spawn)?;
    let stdout = child.take_stdout();
    let stderr = child.take_stderr();
    let kill = child.kill_handle();
    let killed_by_cancel = Arc::new(AtomicBool::new(false));
    let timed_out = Arc::new(AtomicBool::new(false));
    let watchdog = spawn_watchdog(
        kill,
        cancel.clone(),
        timeout,
        killed_by_cancel.clone(),
        timed_out.clone(),
    );

    let stdout_handle = std::thread::Builder::new()
        .name("mc-stdout".into())
        .spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut s) = stdout {
                let _ = s.read_to_end(&mut buf);
            }
            buf
        })
        .ok();
    let stderr_handle = std::thread::Builder::new()
        .name("mc-stderr".into())
        .spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut s) = stderr {
                let _ = s.read_to_end(&mut buf);
            }
            buf
        })
        .ok();

    let wait_result = child.wait();
    drop(watchdog);
    let out = stdout_handle.and_then(|h| h.join().ok()).unwrap_or_default();
    let err = stderr_handle.and_then(|h| h.join().ok()).unwrap_or_default();
    let exit_code = wait_result.map_err(RunError::Wait)?;
    Ok(CaptureOutcome {
        exit_code: Some(exit_code),
        stdout: out,
        stderr: err,
        cancelled: killed_by_cancel.load(Ordering::SeqCst),
        timed_out: timed_out.load(Ordering::SeqCst),
    })
}

/// Number of FFmpeg stderr lines kept for diagnostics on error.
pub const STDERR_TAIL_LINES: usize = 40;

/// Result of a streaming run.
#[derive(Debug, Clone, Default)]
pub struct StreamOutcome {
    pub exit_code: Option<i64>,
    pub cancelled: bool,
    pub timed_out: bool,
    pub saw_progress_end: bool,
    pub stderr_tail: Vec<String>,
    pub last_out_time_us: Option<u64>,
}

impl StreamOutcome {
    pub fn success(&self) -> bool {
        self.exit_code == Some(0) && !self.cancelled && !self.timed_out
    }
    pub fn stderr_text(&self) -> String {
        self.stderr_tail.join("\n")
    }
}

/// Runs a process, parses `-progress pipe:1` records from stdout (delivered via `on_progress`),
/// keeps the last [`STDERR_TAIL_LINES`] stderr lines and watches cancellation/timeout.
pub fn run_streaming(
    api: &dyn ProcessApi,
    program: &Path,
    args: &[OsString],
    cwd: Option<&Path>,
    cancel: &CancelFlag,
    timeout: Option<Duration>,
    on_progress: &(dyn Fn(ProgressUpdate) + Sync),
) -> Result<StreamOutcome, RunError> {
    let mut child = api.spawn(program, args, cwd).map_err(RunError::Spawn)?;
    let stdout = child.take_stdout();
    let stderr = child.take_stderr();
    let kill = child.kill_handle();
    let killed_by_cancel = Arc::new(AtomicBool::new(false));
    let timed_out = Arc::new(AtomicBool::new(false));
    let watchdog = spawn_watchdog(
        kill,
        cancel.clone(),
        timeout,
        killed_by_cancel.clone(),
        timed_out.clone(),
    );

    let (saw_progress_end, last_out_time_us, stderr_tail, exit_code) = std::thread::scope(|scope| {
        let stdout_handle = scope.spawn(move || {
            let mut parser = ProgressParser::new();
            let mut saw_end = false;
            let mut last_time = None;
            if let Some(s) = stdout {
                let mut reader = BufReader::new(s);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match reader.read_until(b'\n', &mut buf) {
                        Ok(0) => break,
                        Ok(_) => {
                            let line = String::from_utf8_lossy(&buf);
                            if let Some(update) = parser.feed_line(&line) {
                                if update.out_time_us.is_some() {
                                    last_time = update.out_time_us;
                                }
                                if update.is_end {
                                    saw_end = true;
                                }
                                on_progress(update);
                            }
                        }
                        Err(_) => break,
                    }
                }
                // Partial record at stream end without `progress=` terminator is ignored
                // for progress display but its out_time is still remembered.
                if let Some(t) = parser.pending().out_time_us {
                    last_time = Some(t);
                }
            }
            (saw_end, last_time)
        });

        let stderr_handle = scope.spawn(move || {
            let mut tail: VecDeque<String> = VecDeque::new();
            if let Some(s) = stderr {
                let mut reader = BufReader::new(s);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match reader.read_until(b'\n', &mut buf) {
                        Ok(0) => break,
                        Ok(_) => {
                            let line = String::from_utf8_lossy(&buf)
                                .trim_end_matches(['\r', '\n'])
                                .to_string();
                            if tail.len() == STDERR_TAIL_LINES {
                                tail.pop_front();
                            }
                            tail.push_back(line);
                        }
                        Err(_) => break,
                    }
                }
            }
            tail.into_iter().collect::<Vec<String>>()
        });

        let wait_result = child.wait();
        drop(watchdog);
        let (saw_end, last_time) = stdout_handle.join().unwrap_or((false, None));
        let tail = stderr_handle.join().unwrap_or_default();
        let exit_code = wait_result.map_err(RunError::Wait)?;
        Ok::<_, RunError>((saw_end, last_time, tail, exit_code))
    })?;
    Ok(StreamOutcome {
        exit_code: Some(exit_code),
        cancelled: killed_by_cancel.load(Ordering::SeqCst),
        timed_out: timed_out.load(Ordering::SeqCst),
        saw_progress_end,
        stderr_tail,
        last_out_time_us,
    })
}
