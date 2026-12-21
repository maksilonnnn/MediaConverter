//! MediaConverter application entry point: logging bootstrap, CLI dispatch, error
//! reporting (native message boxes for GUI modes, log/stderr for `--no-ui` and service
//! commands), panic capture and exit codes (spec §4.4, §5.5, §8.1, §8.2).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cli;
mod console;
mod convert;
mod error;
mod logging;
mod maintenance;

use cli::CliCommand;
use error::AppError;
use mc_core::i18n::{tr, trf, Lang};
use mc_core::paths::AppPaths;
use mc_core::APP_VERSION;
use mc_win::process::{WinFs, WinProcessApi};
use mc_win::registry::WinRegistry;
use std::any::Any;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

fn main() {
    let code = real_main();
    std::process::exit(code);
}

fn resolve_paths() -> AppPaths {
    if let Ok(local) = mc_win::shell::local_app_data_dir() {
        return AppPaths::from_local_app_data(&local);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return AppPaths::from_local_app_data(Path::new(&local));
    }
    if let Ok(profile) = mc_win::shell::profile_dir() {
        return AppPaths::new(profile.join("AppData").join("Local").join("MediaConverter"));
    }
    AppPaths::new(std::env::temp_dir().join("MediaConverter"))
}

fn current_exe_path() -> PathBuf {
    match std::env::current_exe() {
        Ok(p) => maintenance::plain_absolute_dir(&p),
        Err(_) => PathBuf::from("MediaConverter.exe"),
    }
}

fn install_dir_of(exe_path: &Path) -> PathBuf {
    exe_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn payload_text(payload: &(dyn Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

fn real_main() -> i32 {
    let raw_args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let quiet_requested = raw_args.iter().any(|a| a == "--no-ui");
    let paths = resolve_paths();
    logging::init(&paths);
    let lang = mc_win::locale::system_lang();
    let exe_path = current_exe_path();
    let exe_dir = install_dir_of(&exe_path);

    log::info!(
        "--- MediaConverter {} starting: pid={} lang={} exe={} data_dir={} args={}",
        APP_VERSION,
        std::process::id(),
        lang.code(),
        exe_path.display(),
        paths.data_dir.display(),
        raw_args.len()
    );

    std::panic::set_hook(Box::new(|info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        log::error!(
            "panic at {}: {}",
            location,
            payload_text(info.payload())
        );
    }));

    let dispatch_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        dispatch(lang, &paths, &exe_path, &exe_dir, raw_args)
    }));

    match dispatch_result {
        Ok(code) => {
            log::info!("process finished with exit code {code}");
            code
        }
        Err(payload) => {
            let detail = payload_text(&*payload);
            log::error!("unexpected panic while running the application: {detail}");
            report_panic(lang, &paths, &detail, quiet_requested);
            1
        }
    }
}

fn command_mode(cmd: &CliCommand) -> &'static str {
    match cmd {
        CliCommand::Help => "help",
        CliCommand::Version => "version",
        CliCommand::NoArgs => "no-arguments",
        CliCommand::Fast { no_ui: true, .. } => "fast (no-ui)",
        CliCommand::Fast { no_ui: false, .. } => "fast",
        CliCommand::Settings { .. } => "settings",
        CliCommand::Install { .. } => "install",
        CliCommand::Uninstall => "uninstall",
        CliCommand::Repair => "repair",
    }
}

fn dispatch(
    lang: Lang,
    paths: &AppPaths,
    exe_path: &Path,
    exe_dir: &Path,
    raw_args: Vec<OsString>,
) -> i32 {
    let cmd = match cli::parse(raw_args) {
        Ok(cmd) => cmd,
        Err(e) => {
            let detail = e
                .detail
                .clone()
                .unwrap_or_else(|| format!("argument key {}", e.key));
            log::error!("CLI argument error (exit 2, key={}): {}", e.key, detail);
            let err = AppError::new(2, e.message(lang)).with_detail(detail);
            report_error(lang, paths, &err, e.no_ui_hint);
            return 2;
        }
    };
    log::info!("command mode: {}", command_mode(&cmd));

    match cmd {
        CliCommand::Help => {
            print_help(lang);
            0
        }
        CliCommand::Version => {
            print_version(lang);
            0
        }
        CliCommand::NoArgs => {
            show_no_args(lang);
            0
        }
        CliCommand::Fast { .. } | CliCommand::Settings { .. } => {
            let quiet = cmd.is_no_ui();
            let result = convert::run_conversion(lang, paths, exe_path, cmd);
            finish_conversion(lang, paths, result, quiet)
        }
        CliCommand::Install { app_dir } => {
            let dir = match app_dir {
                Some(d) => maintenance::plain_absolute_dir(&d),
                None => exe_dir.to_path_buf(),
            };
            log::info!("install directory: {}", dir.display());
            let result = run_service(lang, paths, &dir, ServiceKind::Install);
            finish_service(lang, paths, result)
        }
        CliCommand::Repair => {
            log::info!("repair directory: {}", exe_dir.display());
            let result = run_service(lang, paths, exe_dir, ServiceKind::Repair);
            finish_service(lang, paths, result)
        }
        CliCommand::Uninstall => {
            let result = run_service(lang, paths, exe_dir, ServiceKind::Uninstall);
            finish_service(lang, paths, result)
        }
    }
}

fn log_path_line(lang: Lang, paths: &AppPaths) -> String {
    let log_path = paths.log_file.display().to_string();
    trf(lang, "err.log_at", &[("path", &log_path)])
}

/// Reports a pre-run or conversion error. In `quiet` mode (`--no-ui`) no window is shown:
/// the localized message and log location go to stderr when a console is available.
fn report_error(lang: Lang, paths: &AppPaths, err: &AppError, quiet: bool) {
    log::error!(
        "error (exit {}): {} | {}",
        err.exit_code,
        err.message,
        err.detail
    );
    let log_line = log_path_line(lang, paths);
    if quiet {
        console::write_stderr(&format!("{}\n{}\n", err.message, log_line));
    } else {
        let text = format!("{}\r\n\r\n{}", err.message, log_line);
        console::message_box(&text, tr(lang, "err.title"), true);
    }
}

fn finish_conversion(
    lang: Lang,
    paths: &AppPaths,
    result: Result<i32, AppError>,
    quiet: bool,
) -> i32 {
    match result {
        Ok(code) => {
            log::info!("conversion finished with exit code {code}");
            code
        }
        Err(err) => {
            let code = err.exit_code;
            report_error(lang, paths, &err, quiet);
            code
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServiceKind {
    Install,
    Repair,
    Uninstall,
}

fn run_service(
    lang: Lang,
    paths: &AppPaths,
    install_dir: &Path,
    kind: ServiceKind,
) -> Result<(), AppError> {
    let reg = WinRegistry::new();
    let fs = WinFs::new();
    let api = WinProcessApi;
    let path_env = std::env::var_os("PATH");
    let notify = || mc_win::shell::notify_assoc_changed();
    let deps = maintenance::ServiceDeps {
        reg: &reg,
        fs: &fs,
        api: &api,
        path_env: path_env.as_deref(),
        notify: &notify,
    };
    match kind {
        ServiceKind::Install => {
            log::info!("service command: install");
            maintenance::install(install_dir, lang, &paths.engine_info, &deps)
        }
        ServiceKind::Repair => {
            log::info!("service command: repair");
            maintenance::install(install_dir, lang, &paths.engine_info, &deps)
        }
        ServiceKind::Uninstall => {
            log::info!("service command: uninstall");
            maintenance::uninstall(lang, &paths.engine_info, &deps)
        }
    }
}

/// Service commands never show a modal dialog (the installer runs them hidden and waits
/// for the exit code, then shows its own message on failure); diagnostics go to the log
/// and to stderr when a console is attached.
fn finish_service(lang: Lang, paths: &AppPaths, result: Result<(), AppError>) -> i32 {
    match result {
        Ok(()) => {
            log::info!("service command finished successfully (exit 0)");
            0
        }
        Err(err) => {
            log::error!(
                "service command failed (exit {}): {} | {}",
                err.exit_code,
                err.message,
                err.detail
            );
            let log_line = log_path_line(lang, paths);
            console::write_stderr(&format!("{}\n{}\n", err.message, log_line));
            err.exit_code
        }
    }
}

fn report_panic(lang: Lang, paths: &AppPaths, detail: &str, quiet: bool) {
    let short: String = detail.chars().take(300).collect();
    let message = trf(lang, "err.unexpected", &[("detail", &short)]);
    let log_line = log_path_line(lang, paths);
    if quiet {
        console::write_stderr(&format!("{message}\n{log_line}\n"));
    } else {
        console::message_box(
            &format!("{message}\r\n\r\n{log_line}"),
            tr(lang, "err.title"),
            true,
        );
    }
}

fn print_help(lang: Lang) {
    log::info!("help requested");
    let text = tr(lang, "help.text");
    if !console::write_stdout(&format!("{text}\r\n")) {
        console::message_box(text, tr(lang, "err.title"), false);
    }
}

fn print_version(lang: Lang) {
    let line = format!("MediaConverter {}", APP_VERSION);
    log::info!("version requested: {line}");
    if !console::write_stdout(&format!("{line}\r\n")) {
        console::message_box(&line, tr(lang, "err.title"), false);
    }
}

fn show_no_args(lang: Lang) {
    log::info!("launched without arguments: showing information message");
    let help = tr(lang, "help.text");
    // When launched from a console, also write the help text to stdout.
    let _ = console::write_stdout(&format!("{help}\r\n"));
    console::message_box(tr(lang, "info.no_args"), tr(lang, "err.title"), false);
}
