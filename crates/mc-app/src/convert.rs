//! Conversion scenario: input validation, engine verification, probing, planning
//! and running batches in GUI or `--no-ui` mode (spec §4.3, §4.4, §6.3, §8).

use crate::cli::CliCommand;
use crate::console;
use crate::error::AppError;
use crate::logging;
use crate::maintenance::ServiceDeps;
use mc_core::engine::{
    cache_allows_fast_check, fast_probe_from_cache, load_engine_lock, menu_lang_code, probe_engine,
    read_engine_info, write_engine_info, EngineError,
};
use mc_core::error::{localize_failure, FailureKind};
use mc_core::formats::{
    allowed_targets_for_ext, classify_path, SourceType, TargetFormat,
};
use mc_core::i18n::{tr, trf, Lang};
use mc_core::naming::file_name_string;
use mc_core::paths::{AppPaths, FsOps};
use mc_core::plan::{
    audio_track_choices, max_audio_tracks, plan_batch, preview_batch, validate_target_for_extension,
    BatchPlan, ConversionOptions, PlanError, ProbedFile, TargetValidationError,
};
use mc_core::probe::{format_probe_error, probe_error_kind, probe_file, ProbeError};
use mc_core::queue::{run_batch, BatchSummary, FileFailure, QueueContext, QueueEvent};
use mc_core::runner::{CancelFlag, ProcessApi};
use mc_core::APP_VERSION;
use mc_ui::app::{
    EventSender, InitialScreen, PreparedSettings, ProgressEvent, ProgressRunner,
    SettingsPrepareRunner, SettingsPrepareSender, StartConversion,
};
use mc_ui::settings_view::SettingsInit;
use mc_win::process::{WinFs, WinProcessApi};
use mc_win::registry::{is_shell_handler_registered, register_all_with, RegistryBackend, WinRegistry};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Input validation failure (exit code 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputError {
    FileNotFound { path: PathBuf },
    NotAFile { path: PathBuf },
    Unreadable { path: PathBuf },
    UnsupportedExt { name: String },
    MixedFamilies,
    IncompatibleTarget { fmt: &'static str },
    SameTarget { fmt: &'static str },
}

impl InputError {
    pub fn message(&self, lang: Lang) -> String {
        match self {
            InputError::FileNotFound { path } => trf(
                lang,
                "err.file_not_found",
                &[("path", &path.display().to_string())],
            ),
            InputError::NotAFile { path } => trf(
                lang,
                "err.not_a_file",
                &[("path", &path.display().to_string())],
            ),
            InputError::Unreadable { path } => trf(
                lang,
                "err.unreadable",
                &[("path", &path.display().to_string())],
            ),
            InputError::UnsupportedExt { name } => {
                trf(lang, "err.unsupported_ext", &[("name", name)])
            }
            InputError::MixedFamilies => tr(lang, "err.mixed_families").to_string(),
            InputError::IncompatibleTarget { fmt } => {
                trf(lang, "err.incompatible_target", &[("fmt", fmt)])
            }
            InputError::SameTarget { fmt } => trf(lang, "err.same_target", &[("fmt", fmt)]),
        }
    }

    pub fn detail(&self) -> String {
        match self {
            InputError::FileNotFound { path } => format!("file not found: {}", path.display()),
            InputError::NotAFile { path } => format!("not a regular file: {}", path.display()),
            InputError::Unreadable { path } => format!("file is not readable: {}", path.display()),
            InputError::UnsupportedExt { name } => format!("unsupported file type: {name}"),
            InputError::MixedFamilies => "files belong to different alias families".to_string(),
            InputError::IncompatibleTarget { fmt } => {
                format!("target {fmt} is not compatible with the source type")
            }
            InputError::SameTarget { fmt } => {
                format!("target {fmt} coincides with the source alias family")
            }
        }
    }
}

/// Inputs that passed validation; `files` are absolute paths.
#[derive(Debug, Clone)]
pub struct ValidatedInput {
    pub files: Vec<PathBuf>,
    pub ext: String,
    pub source_type: SourceType,
}

fn make_absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(path),
            Err(_) => path.to_path_buf(),
        }
    }
}

/// Validates existence, readability, supported extension, one alias family and
/// (when `target` is given) target compatibility. Errors map to exit code 3.
pub fn validate_input_files(
    files: &[PathBuf],
    target: Option<TargetFormat>,
) -> Result<ValidatedInput, InputError> {
    let mut out = Vec::with_capacity(files.len());
    let mut first_family: Option<&'static str> = None;
    let mut first_ext: Option<String> = None;
    let mut first_type: Option<SourceType> = None;

    for path in files {
        let meta = match std::fs::metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(InputError::FileNotFound { path: path.clone() });
            }
            Err(_) => return Err(InputError::Unreadable { path: path.clone() }),
        };
        if !meta.is_file() {
            return Err(InputError::NotAFile { path: path.clone() });
        }
        if let Err(e) = std::fs::File::open(path) {
            if e.kind() == std::io::ErrorKind::NotFound {
                return Err(InputError::FileNotFound { path: path.clone() });
            }
            return Err(InputError::Unreadable { path: path.clone() });
        }
        let Some(info) = classify_path(path) else {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            return Err(InputError::UnsupportedExt { name });
        };
        match first_family {
            None => {
                first_family = Some(info.family);
                first_ext = Some(info.ext.to_string());
                first_type = Some(info.source_type);
            }
            Some(family) if family != info.family => return Err(InputError::MixedFamilies),
            Some(_) => {}
        }
        out.push(make_absolute(path));
    }

    let ext = first_ext.unwrap_or_default();
    let source_type = first_type.unwrap_or(SourceType::Image);
    if let Some(target) = target {
        match validate_target_for_extension(&ext, target) {
            Ok(()) => {}
            Err(TargetValidationError::UnsupportedExtension) => {
                return Err(InputError::UnsupportedExt { name: ext });
            }
            Err(TargetValidationError::Incompatible) => {
                return Err(InputError::IncompatibleTarget {
                    fmt: target.display_name(),
                });
            }
            Err(TargetValidationError::SameAsSource) => {
                return Err(InputError::SameTarget {
                    fmt: target.display_name(),
                });
            }
        }
    }
    Ok(ValidatedInput {
        files: out,
        ext,
        source_type,
    })
}

fn input_app_error(lang: Lang, err: InputError) -> AppError {
    let detail = err.detail();
    log::error!("input validation failed: {detail}");
    AppError::new(3, err.message(lang)).with_detail(detail)
}

fn engine_app_error(lang: Lang, err: &EngineError) -> AppError {
    log::error!("engine verification failed: {err}");
    AppError::new(4, tr(lang, "err.engine")).with_detail(err.to_string())
}

fn plan_app_error(lang: Lang, err: PlanError) -> AppError {
    log::error!("could not build a conversion plan: {err}");
    let message = match &err {
        PlanError::EmptyBatch => tr(lang, "err.no_files").to_string(),
        PlanError::UnsupportedSource(p) => {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string());
            trf(lang, "err.unsupported_ext", &[("name", &name)])
        }
        PlanError::IncompatibleTarget { target } => trf(
            lang,
            "err.incompatible_target",
            &[("fmt", target.display_name())],
        ),
    };
    AppError::new(3, message).with_detail(err.to_string())
}

fn ui_start_error(lang: Lang, err: impl std::fmt::Display) -> AppError {
    let detail = err.to_string();
    log::error!("could not start the graphical interface: {detail}");
    AppError::new(
        1,
        trf(lang, "err.unexpected", &[("detail", &detail)]),
    )
    .with_detail(detail)
}

/// Result of a successful engine verification for a conversion run.
#[derive(Debug, Clone)]
pub struct EngineSetup {
    pub exe_dir: PathBuf,
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

/// Verifies the bundled engine (with the `engine-info.json` cache and
/// `first_launch_pending` rules), re-registers the context menu when the menu
/// language/install path changed or the COM registration is missing (errors are
/// only logged), and rewrites `engine-info.json` only when its content changes.
///
/// A valid cache is reused without spawning any engine-check process or hashing
/// binaries. External FFmpeg detection is diagnostic and runs only in `--install` /
/// `--repair` maintenance commands, never in the conversion fast path.
pub fn verify_engine_for_conversion(
    lang: Lang,
    exe_path: &Path,
    engine_info_path: &Path,
    deps: &ServiceDeps<'_>,
) -> Result<EngineSetup, AppError> {
    let started = std::time::Instant::now();
    let exe_dir = exe_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let lock = load_engine_lock(&exe_dir).map_err(|e| engine_app_error(lang, &e))?;
    let cached = read_engine_info(engine_info_path);
    let (probe, fast_hit) = match fast_probe_from_cache(&exe_dir, &lock, cached.as_ref()) {
        Some(probe) => (probe, true),
        None => {
            let force_full = match &cached {
                Some(info) => {
                    info.first_launch_pending
                        || !cache_allows_fast_check(info)
                        || info.files.is_empty()
                }
                None => true,
            };
            let probe = probe_engine(deps.api, &exe_dir, &lock, cached.as_ref(), force_full)
                .map_err(|e| engine_app_error(lang, &e))?;
            (probe, false)
        }
    };
    log::info!(
        "engine check ok: \"{}\" capabilities_ok={} full_sha256={} fast_cache={}",
        probe.ffmpeg_version_line,
        probe.capabilities_ok,
        probe.full_hash_performed,
        fast_hit
    );
    log::info!("engine check took {} ms", started.elapsed().as_millis());

    let dll_path = exe_dir.join("MediaConverterShell.dll");
    let want_lang = menu_lang_code(lang);
    let exe_str = exe_path.to_string_lossy().into_owned();
    let dll_str = dll_path.to_string_lossy().into_owned();
    let mut menu_lang = cached
        .as_ref()
        .map(|i| i.menu_lang.clone())
        .unwrap_or_default();
    let mut registered = cached
        .as_ref()
        .map(|i| i.registered_extensions.clone())
        .unwrap_or_default();

    let registered_in_shell = is_shell_handler_registered(deps.reg, &dll_str).unwrap_or(false);
    let needs_reregistration = match &cached {
        None => true,
        Some(c) => {
            c.menu_lang != want_lang
                || !c.exe_path.eq_ignore_ascii_case(&exe_str)
                || c.registered_extensions.is_empty()
                || !registered_in_shell
        }
    };
    if needs_reregistration {
        match register_all_with(deps.reg, lang, &dll_path) {
            Ok(exts) => {
                log::info!(
                    "context menu refreshed: lang={} extensions={} handler_dll={}",
                    want_lang,
                    exts.len(),
                    dll_path.display()
                );
                menu_lang = want_lang.to_string();
                registered = exts;
                (deps.notify)();
            }
            Err(e) => {
                log::error!(
                    "could not re-register context menu (conversion continues, existing menu_lang={:?}): {e}",
                    menu_lang
                );
            }
        }
    }

    let mut info = cached.clone().unwrap_or_default();
    info.menu_lang = menu_lang;
    info.exe_path = exe_str;
    info.registered_extensions = registered;
    if !fast_hit {
        let verified_at = logging::now_iso8601_local();
        info.apply_probe(&probe, APP_VERSION, &verified_at, false);
    }
    if cached.as_ref() != Some(&info) {
        write_engine_info(deps.fs, engine_info_path, &info).map_err(|e| {
            log::error!(
                "could not write engine-info.json ({}): {e}",
                engine_info_path.display()
            );
            AppError::new(1, tr(lang, "err.service_fs"))
                .with_detail(format!("write {}: {e}", engine_info_path.display()))
        })?;
    }

    Ok(EngineSetup {
        exe_dir,
        ffmpeg: probe.ffmpeg_path,
        ffprobe: probe.ffprobe_path,
    })
}

/// Entry point for `--fast` and `--settings` after CLI parsing.
pub fn run_conversion(
    lang: Lang,
    paths: &AppPaths,
    exe_path: &Path,
    command: CliCommand,
) -> Result<i32, AppError> {
    match command {
        CliCommand::Fast {
            target,
            no_ui,
            files,
        } => run_fast(lang, paths, exe_path, target, no_ui, &files),
        CliCommand::Settings { files } => run_settings(lang, paths, exe_path, &files),
        _ => Ok(0),
    }
}

fn make_service_deps<'a>(
    api: &'a dyn ProcessApi,
    fs: &'a dyn FsOps,
    reg: &'a dyn RegistryBackend,
    path_env: Option<&'a OsStr>,
    notify: &'a dyn Fn(),
) -> ServiceDeps<'a> {
    ServiceDeps {
        reg,
        fs,
        api,
        path_env,
        notify,
    }
}

fn run_fast(
    lang: Lang,
    paths: &AppPaths,
    exe_path: &Path,
    target: TargetFormat,
    no_ui: bool,
    files: &[PathBuf],
) -> Result<i32, AppError> {
    let validated = validate_input_files(files, Some(target)).map_err(|e| input_app_error(lang, e))?;
    let api = WinProcessApi;
    let fs = WinFs::new();
    let reg = WinRegistry::new();
    let path_env = std::env::var_os("PATH");
    let notify = || mc_win::shell::notify_assoc_changed();
    let deps = make_service_deps(&api, &fs, &reg, path_env.as_deref(), &notify);
    let engine = verify_engine_for_conversion(lang, exe_path, &paths.engine_info, &deps)?;
    let options = ConversionOptions::fast(target);
    log::info!(
        "conversion mode: fast target={} quality={:?} files={} no_ui={}",
        target.id(),
        options.quality,
        validated.files.len(),
        no_ui
    );
    if no_ui {
        run_fast_no_ui(lang, &api, &fs, &engine, &options, &validated.files)
    } else {
        run_fast_gui(lang, paths, &engine, &options, &validated.files)
    }
}

fn run_fast_no_ui(
    lang: Lang,
    api: &dyn ProcessApi,
    fs: &dyn FsOps,
    engine: &EngineSetup,
    options: &ConversionOptions,
    files: &[PathBuf],
) -> Result<i32, AppError> {
    let cancel = CancelFlag::new();
    let probed = probe_all(
        api,
        &engine.ffprobe,
        files,
        Some(&engine.exe_dir),
        &cancel,
        &|done, total, path| {
            log::info!("preparing file {}/{}: {}", done + 1, total, path.display());
        },
    );
    if cancel.is_cancelled() {
        return Ok(6);
    }
    let plan = plan_batch(&probed, options, fs).map_err(|e| plan_app_error(lang, e))?;
    log_plan(&plan);
    let ctx = QueueContext {
        api,
        fs,
        ffmpeg: &engine.ffmpeg,
        working_dir: Some(&engine.exe_dir),
        lang,
    };
    let last_decile = Mutex::new(0u32);
    let emit = |ev: QueueEvent| match &ev {
        QueueEvent::BatchStarted {
            total_files,
            total_jobs,
        } => log::info!("batch started: {total_files} file(s), {total_jobs} job(s)"),
        QueueEvent::Progress(snap) => {
            let decile = ((snap.overall_percent / 10.0).floor() as u32).min(10);
            let mut guard = last_decile.lock().unwrap_or_else(|p| p.into_inner());
            if decile > *guard {
                *guard = decile;
                log::info!(
                    "batch progress ~{}% (job {}/{}, file {}/{})",
                    decile * 10,
                    snap.job_number,
                    snap.total_jobs,
                    snap.done_files,
                    snap.total_files
                );
            }
        }
        QueueEvent::Stage {
            job_number, stage, ..
        } => log::info!("job {job_number}: stage {stage:?}"),
        QueueEvent::FileFailed {
            source_index,
            source,
            reason,
        } => log::info!(
            "file #{source_index} failed before conversion: {} ({reason:?})",
            source.display()
        ),
        QueueEvent::JobStarted { .. }
        | QueueEvent::JobFinished { .. }
        | QueueEvent::BatchFinished(_) => {}
    };
    let summary = run_batch(&ctx, &plan, &cancel, &emit);
    print_summary_to_stderr(lang, &summary);
    log::info!(
        "no-ui conversion finished: exit_code={} ok={}/{} failed_jobs={} cancelled={}",
        summary.exit_code,
        summary.ok_files,
        summary.total_files,
        summary.failed_jobs,
        summary.cancelled
    );
    Ok(summary.exit_code)
}

fn print_summary_to_stderr(lang: Lang, summary: &BatchSummary) {
    let mut text = String::new();
    for f in &summary.failures {
        text.push_str(&format!(
            "{}: {}\n",
            file_name_string(&f.source),
            localize_failure(lang, f.reason)
        ));
    }
    for w in &summary.warnings {
        text.push_str(&format!(
            "{}: {}\n",
            file_name_string(&w.source),
            w.warning.message(lang)
        ));
    }
    if !text.is_empty() {
        console::write_stderr(&text);
    }
}

#[derive(Clone)]
struct RunnerPaths {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
    work_dir: PathBuf,
}

fn make_runner_paths(engine: &EngineSetup) -> RunnerPaths {
    RunnerPaths {
        ffmpeg: engine.ffmpeg.clone(),
        ffprobe: engine.ffprobe.clone(),
        work_dir: engine.exe_dir.clone(),
    }
}

fn make_open_folder(fallback_dir: PathBuf) -> Arc<dyn Fn(Option<&Path>) -> bool + Send + Sync> {
    Arc::new(move |first: Option<&Path>| match mc_win::shell::open_output_location(
        first,
        &fallback_dir,
    ) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("could not open output folder: {e}");
            false
        }
    })
}

fn fallback_output_dir(files: &[PathBuf], paths: &AppPaths) -> PathBuf {
    files
        .first()
        .and_then(|p| p.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| paths.data_dir.clone())
}

fn cancelled_before_run_summary(total_files: usize, total_jobs: usize) -> BatchSummary {
    log::info!("batch cancelled before any conversion job started");
    BatchSummary {
        total_files,
        total_jobs,
        ok_files: 0,
        completed_files: 0,
        succeeded_jobs: 0,
        failed_jobs: 0,
        failures: Vec::new(),
        warnings: Vec::new(),
        outputs: Vec::new(),
        cancelled: true,
        exit_code: 6,
    }
}

fn internal_failure_summary(total_files: usize, detail: &str) -> BatchSummary {
    log::error!("internal error while running the batch: {detail}");
    BatchSummary {
        total_files,
        total_jobs: 0,
        ok_files: 0,
        completed_files: 0,
        succeeded_jobs: 0,
        failed_jobs: 1,
        failures: vec![FileFailure {
            source_index: 0,
            source: PathBuf::from("MediaConverter"),
            reason: FailureKind::Io,
            job_number: None,
        }],
        warnings: Vec::new(),
        outputs: Vec::new(),
        cancelled: false,
        exit_code: 1,
    }
}

/// Probes every file with `ffprobe` in parallel (contiguous chunks, at most
/// `min(available_parallelism(), 8)` workers) while preserving input order in the
/// returned vector; probe failures become `FailureKind` entries so the batch keeps
/// going. `progress(index, total, path)` is invoked from worker threads before each
/// probe; cancellation is checked before every file.
fn probe_all(
    api: &dyn ProcessApi,
    ffprobe: &Path,
    files: &[PathBuf],
    cwd: Option<&Path>,
    cancel: &CancelFlag,
    progress: &(dyn Fn(usize, usize, &Path) + Sync),
) -> Vec<ProbedFile> {
    let total = files.len();
    if total == 0 {
        log::info!("probing took 0 ms for 0 files");
        return Vec::new();
    }
    let started = std::time::Instant::now();
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(8)
        .min(total);
    log::info!("probing {total} file(s) with {workers} worker(s)");
    let probed = if workers <= 1 {
        probe_range(api, ffprobe, files, 0, total, cwd, cancel, progress)
    } else {
        let chunk = total.div_ceil(workers);
        let ranges: Vec<(usize, usize)> = (0..workers)
            .map(|w| (w * chunk, ((w + 1) * chunk).min(total)))
            .filter(|(start, end)| start < end)
            .collect();
        let mut parts: Vec<Vec<ProbedFile>> = Vec::with_capacity(ranges.len());
        std::thread::scope(|scope| {
            let handles: Vec<_> = ranges
                .iter()
                .map(|&(start, end)| {
                    scope.spawn(move || {
                        probe_range(api, ffprobe, files, start, end, cwd, cancel, progress)
                    })
                })
                .collect();
            for (handle, &(start, end)) in handles.into_iter().zip(ranges.iter()) {
                match handle.join() {
                    Ok(part) => parts.push(part),
                    Err(_) => {
                        log::error!(
                            "probing worker panicked; marking files {}..{} unreadable",
                            start,
                            end
                        );
                        parts.push(
                            files[start..end]
                                .iter()
                                .map(|path| ProbedFile {
                                    path: path.clone(),
                                    result: Err(FailureKind::Unreadable),
                                })
                                .collect(),
                        );
                    }
                }
            }
        });
        parts.into_iter().flatten().collect()
    };
    log::info!(
        "probing took {} ms for {} files",
        started.elapsed().as_millis(),
        total
    );
    probed
}

fn probe_range(
    api: &dyn ProcessApi,
    ffprobe: &Path,
    files: &[PathBuf],
    start: usize,
    end: usize,
    cwd: Option<&Path>,
    cancel: &CancelFlag,
    progress: &(dyn Fn(usize, usize, &Path) + Sync),
) -> Vec<ProbedFile> {
    let total = files.len();
    (start..end)
        .map(|i| probe_one(api, ffprobe, &files[i], i, total, cwd, cancel, progress))
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn probe_one(
    api: &dyn ProcessApi,
    ffprobe: &Path,
    path: &Path,
    index: usize,
    total: usize,
    cwd: Option<&Path>,
    cancel: &CancelFlag,
    progress: &(dyn Fn(usize, usize, &Path) + Sync),
) -> ProbedFile {
    if cancel.is_cancelled() {
        return ProbedFile {
            path: path.to_path_buf(),
            result: Err(FailureKind::Cancelled),
        };
    }
    progress(index, total, path);
    let result = match probe_file(api, ffprobe, path, cwd, cancel) {
        Ok(info) => {
            log::info!(
                "probed {}/{}: {} (duration_ms={:?}, video={}, audio_tracks={}, text_subs={}, graphic_subs={})",
                index + 1,
                total,
                path.display(),
                info.duration_ms,
                info.has_video(),
                info.audio_count(),
                info.text_subtitles().len(),
                info.graphic_subtitle_count()
            );
            Ok(info)
        }
        Err(err) => {
            if matches!(err, ProbeError::Cancelled) {
                log::info!("probing cancelled for {}", path.display());
            } else {
                log::warn!(
                    "ffprobe failed for {}: {}",
                    path.display(),
                    format_probe_error(&err)
                );
            }
            Err(probe_error_kind(&err))
        }
    };
    ProbedFile {
        path: path.to_path_buf(),
        result,
    }
}

fn log_plan(plan: &BatchPlan) {
    log::info!(
        "batch plan: files={} jobs={} planned_failures={} target={} quality={:?} resolution={:?} gif={}x{} audio_track={:?}",
        plan.total_files(),
        plan.jobs.len(),
        plan.failures.len(),
        plan.target.id(),
        plan.quality,
        plan.resolution,
        plan.gif_width,
        plan.gif_fps,
        plan.audio_track
    );
    for (i, job) in plan.jobs.iter().enumerate() {
        let audio_tracks = plan
            .probed
            .get(job.source_index)
            .and_then(|p| p.info())
            .map(|info| info.audio_count())
            .unwrap_or(0);
        log::info!(
            "planned job {}/{}: source={} output={} target={} quality={:?} audio_tracks={} selected_audio_ordinal={:?} text_subs={} graphic_subs={} duration_ms={:?}",
            i + 1,
            plan.jobs.len(),
            job.source.display(),
            job.planned_output.display(),
            job.target.id(),
            job.quality,
            audio_tracks,
            job.audio_ordinal,
            job.text_subtitle_count,
            job.graphic_subtitle_count,
            job.duration_ms
        );
        if let Some(sub) = &job.planned_subtitle {
            log::info!(
                "planned subtitle sidecar {}/{}: {}",
                i + 1,
                plan.jobs.len(),
                sub.display()
            );
        }
    }
    for f in &plan.failures {
        log::info!(
            "planned failure: {} ({:?})",
            f.source.display(),
            f.failure
        );
    }
}

fn make_retry_closure(
    lang: Lang,
    rp: RunnerPaths,
    options: ConversionOptions,
) -> Arc<dyn Fn(Vec<PathBuf>, CancelFlag, EventSender) -> BatchSummary + Send + Sync> {
    Arc::new(move |paths, cancel, tx| {
        let api = WinProcessApi;
        let fs = WinFs::new();
        let probed = probe_all(
            &api,
            &rp.ffprobe,
            &paths,
            Some(&rp.work_dir),
            &cancel,
            &|done, total, path| {
                tx.send(ProgressEvent::Preparing {
                    done,
                    total,
                    name: file_name_string(path),
                });
            },
        );
        if cancel.is_cancelled() {
            return cancelled_before_run_summary(paths.len(), 0);
        }
        let plan = match plan_batch(&probed, &options, &fs) {
            Ok(plan) => plan,
            Err(e) => return internal_failure_summary(paths.len(), &e.to_string()),
        };
        log_plan(&plan);
        let ctx = QueueContext {
            api: &api,
            fs: &fs,
            ffmpeg: &rp.ffmpeg,
            working_dir: Some(&rp.work_dir),
            lang,
        };
        run_batch(&ctx, &plan, &cancel, &|ev| {
            tx.send(ProgressEvent::Queue(ev));
        })
    })
}

/// Runner for `--fast` with GUI: probing happens on the worker thread while the
/// progress window shows the "Preparing..." stage.
fn make_runner_probe_first(
    lang: Lang,
    rp: RunnerPaths,
    options: ConversionOptions,
    files: Vec<PathBuf>,
    fallback_dir: PathBuf,
) -> ProgressRunner {
    let total_files = files.len();
    let run_files = files;
    let run_rp = rp.clone();
    let run_options = options.clone();
    let run = Box::new(move |cancel: CancelFlag, tx: EventSender| -> BatchSummary {
        let api = WinProcessApi;
        let fs = WinFs::new();
        let probed = probe_all(
            &api,
            &run_rp.ffprobe,
            &run_files,
            Some(&run_rp.work_dir),
            &cancel,
            &|done, total, path| {
                tx.send(ProgressEvent::Preparing {
                    done,
                    total,
                    name: file_name_string(path),
                });
            },
        );
        if cancel.is_cancelled() {
            return cancelled_before_run_summary(run_files.len(), 0);
        }
        let plan = match plan_batch(&probed, &run_options, &fs) {
            Ok(plan) => plan,
            Err(e) => return internal_failure_summary(run_files.len(), &e.to_string()),
        };
        log_plan(&plan);
        let ctx = QueueContext {
            api: &api,
            fs: &fs,
            ffmpeg: &run_rp.ffmpeg,
            working_dir: Some(&run_rp.work_dir),
            lang,
        };
        run_batch(&ctx, &plan, &cancel, &|ev| {
            tx.send(ProgressEvent::Queue(ev));
        })
    });
    let retry = make_retry_closure(lang, rp, options);
    let open_folder = make_open_folder(fallback_dir);
    ProgressRunner {
        total_files,
        run,
        retry,
        open_folder,
    }
}

/// Runner for `--settings` after conversion is confirmed: the dialog already used
/// the probed metadata, so the worker plans and converts immediately.
fn make_runner_with_probed(
    lang: Lang,
    rp: RunnerPaths,
    options: ConversionOptions,
    probed: Vec<ProbedFile>,
    fallback_dir: PathBuf,
) -> ProgressRunner {
    let total_files = probed.len();
    let run_rp = rp.clone();
    let run_options = options.clone();
    let run = Box::new(move |cancel: CancelFlag, tx: EventSender| -> BatchSummary {
        let api = WinProcessApi;
        let fs = WinFs::new();
        if cancel.is_cancelled() {
            return cancelled_before_run_summary(total_files, 0);
        }
        let plan = match plan_batch(&probed, &run_options, &fs) {
            Ok(plan) => plan,
            Err(e) => return internal_failure_summary(total_files, &e.to_string()),
        };
        log_plan(&plan);
        let ctx = QueueContext {
            api: &api,
            fs: &fs,
            ffmpeg: &run_rp.ffmpeg,
            working_dir: Some(&run_rp.work_dir),
            lang,
        };
        run_batch(&ctx, &plan, &cancel, &|ev| {
            tx.send(ProgressEvent::Queue(ev));
        })
    });
    let retry = make_retry_closure(lang, rp, options);
    let open_folder = make_open_folder(fallback_dir);
    ProgressRunner {
        total_files,
        run,
        retry,
        open_folder,
    }
}

fn run_fast_gui(
    lang: Lang,
    paths: &AppPaths,
    engine: &EngineSetup,
    options: &ConversionOptions,
    files: &[PathBuf],
) -> Result<i32, AppError> {
    let rp = make_runner_paths(engine);
    let fallback = fallback_output_dir(files, paths);
    let runner = make_runner_probe_first(
        lang,
        rp,
        options.clone(),
        files.to_vec(),
        fallback,
    );
    let _mutex = console::acquire_app_mutex();
    let outcome = mc_ui::app::run(InitialScreen::Progress(runner), lang)
        .map_err(|e| ui_start_error(lang, e))?;
    let code = outcome.exit_code.unwrap_or(6);
    log::info!("conversion session finished: exit_code={code}");
    Ok(code)
}

fn run_settings(
    lang: Lang,
    paths: &AppPaths,
    exe_path: &Path,
    files: &[PathBuf],
) -> Result<i32, AppError> {
    let validated = validate_input_files(files, None).map_err(|e| input_app_error(lang, e))?;
    let targets = allowed_targets_for_ext(&validated.ext);
    if targets.is_empty() {
        let name = validated.ext.clone();
        let msg = trf(lang, "err.unsupported_ext", &[("name", &name)]);
        return Err(AppError::new(3, msg)
            .with_detail(format!("no allowed targets for extension {name}")));
    }
    let api = WinProcessApi;
    let fs = WinFs::new();
    let reg = WinRegistry::new();
    let path_env = std::env::var_os("PATH");
    let notify = || mc_win::shell::notify_assoc_changed();
    let deps = make_service_deps(&api, &fs, &reg, path_env.as_deref(), &notify);
    let engine = verify_engine_for_conversion(lang, exe_path, &paths.engine_info, &deps)?;
    log::info!(
        "conversion mode: settings source_type={:?} files={}",
        validated.source_type,
        validated.files.len()
    );

    let rp = make_runner_paths(&engine);
    let fallback = fallback_output_dir(&validated.files, paths);
    let source_type = validated.source_type;
    let files_owned = validated.files;
    let total_files = files_owned.len();
    let run = Box::new(
        move |cancel: CancelFlag, sender: SettingsPrepareSender| -> Option<PreparedSettings> {
            let api = WinProcessApi;
            let probed = Arc::new(probe_all(
                &api,
                &rp.ffprobe,
                &files_owned,
                Some(&rp.work_dir),
                &cancel,
                &|done, total, path| {
                    log::info!("preparing file {}/{}: {}", done + 1, total, path.display());
                    sender.preparing(done, total, file_name_string(path));
                },
            ));
            if cancel.is_cancelled() {
                return None;
            }
            let track_choices = audio_track_choices(probed.as_slice());
            let max_tracks = max_audio_tracks(probed.as_slice());

            let preview_probed = probed.clone();
            let preview = Arc::new(move |opts: &ConversionOptions| {
                match preview_batch(preview_probed.as_slice(), opts, &WinFs::new()) {
                    Ok(entries) => entries,
                    Err(e) => {
                        log::warn!("could not build preview for the settings dialog: {e}");
                        Vec::new()
                    }
                }
            });
            let init = SettingsInit {
                lang,
                source_type,
                files: files_owned.clone(),
                targets,
                track_choices,
                max_audio_tracks: max_tracks,
                preview,
            };

            let rp_for_convert = rp.clone();
            let fallback_for_convert = fallback.clone();
            let probed_for_convert = probed.clone();
            let on_convert: StartConversion = Arc::new(move |opts| {
                make_runner_with_probed(
                    lang,
                    rp_for_convert.clone(),
                    opts,
                    (*probed_for_convert).clone(),
                    fallback_for_convert.clone(),
                )
            });
            Some(PreparedSettings { init, on_convert })
        },
    );

    let _mutex = console::acquire_app_mutex();
    let runner = SettingsPrepareRunner { total_files, run };
    let outcome = mc_ui::app::run(InitialScreen::SettingsPrepare(runner), lang)
        .map_err(|e| ui_start_error(lang, e))?;
    let code = outcome.exit_code.unwrap_or(6);
    log::info!("settings session finished: exit_code={code}");
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn touch(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, b"dummy").unwrap();
        p
    }

    #[test]
    fn accepts_same_alias_family_and_returns_absolute_paths() {
        let dir = tempfile::tempdir().unwrap();
        let a = touch(dir.path(), "a.jpg");
        let b = touch(dir.path(), "b.jpeg");
        let v = validate_input_files(&[a.clone(), b.clone()], Some(TargetFormat::Png)).unwrap();
        assert_eq!(v.ext, "jpg");
        assert_eq!(v.source_type, SourceType::Image);
        assert_eq!(v.files, vec![a, b]);
        assert!(v.files.iter().all(|p| p.is_absolute()));
    }

    #[test]
    fn rejects_missing_directory_and_unsupported_files() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.png");
        assert_eq!(
            validate_input_files(&[missing.clone()], None).unwrap_err(),
            InputError::FileNotFound { path: missing }
        );
        assert_eq!(
            validate_input_files(std::slice::from_ref(&dir.path().to_path_buf()), None).unwrap_err(),
            InputError::NotAFile {
                path: dir.path().to_path_buf()
            }
        );
        let txt = touch(dir.path(), "notes.txt");
        assert_eq!(
            validate_input_files(&[txt], None).unwrap_err(),
            InputError::UnsupportedExt {
                name: "notes.txt".into()
            }
        );
    }

    #[test]
    fn rejects_mixed_families_even_of_same_type() {
        let dir = tempfile::tempdir().unwrap();
        let a = touch(dir.path(), "a.jpg");
        let b = touch(dir.path(), "b.png");
        assert_eq!(
            validate_input_files(&[a, b], None).unwrap_err(),
            InputError::MixedFamilies
        );
        // .jpg + .png are different families, .mp4 + .mkv too.
        let c = touch(dir.path(), "c.mp4");
        let d = touch(dir.path(), "d.mkv");
        assert_eq!(
            validate_input_files(&[c, d], None).unwrap_err(),
            InputError::MixedFamilies
        );
        // Case-insensitive extension matching keeps one family.
        let e = touch(dir.path(), "e.JPG");
        let f = touch(dir.path(), "f.jfif");
        assert!(validate_input_files(&[e, f], Some(TargetFormat::Webp)).is_ok());
    }

    #[test]
    fn target_rules_produce_distinct_errors() {
        let dir = tempfile::tempdir().unwrap();
        let jpg = touch(dir.path(), "a.jpg");
        assert_eq!(
            validate_input_files(std::slice::from_ref(&jpg), Some(TargetFormat::Jpg)).unwrap_err(),
            InputError::SameTarget { fmt: "JPG" }
        );
        let png = touch(dir.path(), "b.png");
        assert_eq!(
            validate_input_files(std::slice::from_ref(&png), Some(TargetFormat::Mp4)).unwrap_err(),
            InputError::IncompatibleTarget { fmt: "MP4" }
        );
        // M4A is not an allowed target for video sources at all (incompatible), while
        // an audio source of the M4A/AAC family cannot target M4A (same target).
        let mp4 = touch(dir.path(), "c.mp4");
        assert_eq!(
            validate_input_files(std::slice::from_ref(&mp4), Some(TargetFormat::M4a)).unwrap_err(),
            InputError::IncompatibleTarget { fmt: "M4A (AAC)" }
        );
        assert_eq!(
            validate_input_files(std::slice::from_ref(&mp4), Some(TargetFormat::Mp4)).unwrap_err(),
            InputError::SameTarget { fmt: "MP4" }
        );
        let m4a = touch(dir.path(), "d.m4a");
        assert_eq!(
            validate_input_files(&[m4a], Some(TargetFormat::M4a)).unwrap_err(),
            InputError::SameTarget { fmt: "M4A (AAC)" }
        );
        // Video can become audio or GIF; images only become other image formats.
        assert!(validate_input_files(&[mp4], Some(TargetFormat::Mp3)).is_ok());
        assert!(validate_input_files(std::slice::from_ref(&jpg), Some(TargetFormat::Webp)).is_ok());
        assert_eq!(
            validate_input_files(std::slice::from_ref(&jpg), Some(TargetFormat::Gif)).unwrap_err(),
            InputError::IncompatibleTarget { fmt: "GIF" }
        );
        assert_eq!(
            validate_input_files(&[jpg], Some(TargetFormat::Mp3)).unwrap_err(),
            InputError::IncompatibleTarget { fmt: "MP3" }
        );
    }

    #[test]
    fn input_errors_are_localized() {
        let e = InputError::SameTarget { fmt: "JPG" };
        assert!(e.message(Lang::Ru).contains("JPG"));
        assert!(e.message(Lang::En).contains("matches the source"));
        let e = InputError::MixedFamilies;
        assert!(e.message(Lang::En).contains("different format families"));
    }

    struct CountingProcess(AtomicUsize);

    impl ProcessApi for CountingProcess {
        fn spawn(
            &self,
            _program: &Path,
            _args: &[std::ffi::OsString],
            _cwd: Option<&Path>,
        ) -> std::io::Result<Box<dyn mc_core::runner::ChildProcess>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(std::io::Error::other("engine fast path must not spawn"))
        }
    }

    struct RegisteredRegistry {
        dll: String,
    }

    impl RegistryBackend for RegisteredRegistry {
        fn create_key(&self, _path: &str) -> Result<(), mc_win::registry::RegistryError> {
            Ok(())
        }
        fn set_sz(&self, _path: &str, _name: &str, _value: &str) -> Result<(), mc_win::registry::RegistryError> {
            Ok(())
        }
        fn delete_tree(&self, _path: &str) -> Result<(), mc_win::registry::RegistryError> {
            Ok(())
        }
        fn get_sz(&self, path: &str, name: &str) -> Result<Option<String>, mc_win::registry::RegistryError> {
            if path == mc_win::registry::INPROC_SERVER_KEY {
                return Ok(match name {
                    "" => Some(self.dll.clone()),
                    "ThreadingModel" => Some("Apartment".to_string()),
                    _ => None,
                });
            }
            let is_menu = mc_core::formats::EXTENSIONS
                .iter()
                .any(|e| mc_win::registry::menu_key(e.ext).as_deref() == Some(path));
            if name.is_empty() && is_menu {
                return Ok(Some(mc_win::registry::SHELL_HANDLER_CLSID.to_string()));
            }
            Ok(None)
        }
        fn create_machine_key(&self, _path: &str) -> Result<(), mc_win::registry::RegistryError> {
            Ok(())
        }
        fn set_machine_sz(&self, _path: &str, _name: &str, _value: &str) -> Result<(), mc_win::registry::RegistryError> {
            Ok(())
        }
        fn delete_machine_tree(&self, _path: &str) -> Result<(), mc_win::registry::RegistryError> {
            Ok(())
        }
        fn get_machine_sz(&self, _path: &str, _name: &str) -> Result<Option<String>, mc_win::registry::RegistryError> {
            Ok(None)
        }
    }

    #[test]
    fn engine_fast_path_uses_cache_without_processes_or_rewrite() {
        use mc_core::engine::{
            all_supported_extensions, sha256_file, CachedFile, EngineInfo, ExternalFfmpeg,
            LockArchive, LockFile, RequiredCapabilities, ENGINE_INFO_SCHEMA,
        };
        use std::collections::BTreeMap;

        let dir = tempfile::tempdir().unwrap();
        let exe_dir = dir.path();
        let exe_path = exe_dir.join("MediaConverter.exe");
        std::fs::write(&exe_path, b"stub").unwrap();
        let engine_dir = exe_dir.join("engine");
        std::fs::create_dir_all(&engine_dir).unwrap();
        let ffmpeg = engine_dir.join("ffmpeg.exe");
        let ffprobe = engine_dir.join("ffprobe.exe");
        std::fs::write(&ffmpeg, b"fake ffmpeg binary").unwrap();
        std::fs::write(&ffprobe, b"fake ffprobe binary").unwrap();

        let mut lock_files = BTreeMap::new();
        let mut cached_files = BTreeMap::new();
        for (name, path) in [("ffmpeg.exe", &ffmpeg), ("ffprobe.exe", &ffprobe)] {
            let (sha, size) = sha256_file(path).unwrap();
            lock_files.insert(name.to_string(), LockFile { sha256: sha.clone(), size });
            let modified_ms = std::fs::metadata(path)
                .unwrap()
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64;
            cached_files.insert(
                name.to_string(),
                CachedFile { sha256: sha, size, modified_ms },
            );
        }
        let lock = mc_core::engine::EngineLock {
            schema: 1,
            ffmpeg_version: "9.1".into(),
            version_major_minor: "9.1".into(),
            build_date: String::new(),
            source_url: String::new(),
            source_commit: String::new(),
            license: String::new(),
            archive: LockArchive { name: String::new(), sha256: String::new(), size: 0 },
            files: lock_files,
            required: RequiredCapabilities::default(),
        };
        std::fs::write(
            exe_dir.join("engine.lock.json"),
            serde_json::to_vec(&lock).unwrap(),
        )
        .unwrap();

        let info_path = exe_dir.join("data").join("engine-info.json");
        let info = EngineInfo {
            schema: ENGINE_INFO_SCHEMA,
            app_version: APP_VERSION.to_string(),
            menu_lang: menu_lang_code(Lang::En).to_string(),
            exe_path: exe_path.to_string_lossy().into_owned(),
            registered_extensions: all_supported_extensions(),
            first_launch_pending: false,
            capabilities_ok: true,
            ffmpeg_version: "ffmpeg version 9.1-test".into(),
            verified_at: "2026-01-01T00:00:00".into(),
            files: cached_files,
            external_ffmpeg: Some(ExternalFfmpeg {
                path: r"C:\tools\ffmpeg.exe".into(),
                version: "ffmpeg version 9.1".into(),
            }),
        };
        let fs = WinFs::new();
        write_engine_info(&fs, &info_path, &info).unwrap();
        let before = std::fs::read(&info_path).unwrap();

        let reg = RegisteredRegistry {
            dll: exe_dir
                .join("MediaConverterShell.dll")
                .to_string_lossy()
                .into_owned(),
        };
        let api = CountingProcess(AtomicUsize::new(0));
        let notified = AtomicUsize::new(0);
        let notify = || {
            notified.fetch_add(1, Ordering::SeqCst);
        };
        let deps = ServiceDeps {
            reg: &reg,
            fs: &fs,
            api: &api,
            path_env: None,
            notify: &notify,
        };
        let setup = verify_engine_for_conversion(Lang::En, &exe_path, &info_path, &deps).unwrap();
        assert_eq!(setup.ffmpeg, ffmpeg);
        assert_eq!(setup.ffprobe, ffprobe);
        assert_eq!(api.0.load(Ordering::SeqCst), 0);
        assert_eq!(notified.load(Ordering::SeqCst), 0);
        assert_eq!(std::fs::read(&info_path).unwrap(), before);
        let after = read_engine_info(&info_path).unwrap();
        assert_eq!(after, info);
    }

    struct SlowFailProcess;

    impl ProcessApi for SlowFailProcess {
        fn spawn(
            &self,
            _program: &Path,
            args: &[std::ffi::OsString],
            _cwd: Option<&Path>,
        ) -> std::io::Result<Box<dyn mc_core::runner::ChildProcess>> {
            let stem = args
                .last()
                .and_then(|a| Path::new(a).file_stem())
                .and_then(|s| s.to_str())
                .unwrap_or("");
            let index: u64 = stem.trim_start_matches("file").parse().unwrap_or(0);
            std::thread::sleep(std::time::Duration::from_millis((10 - index.min(10)) * 4));
            Err(std::io::Error::other("fake ffprobe failure"))
        }
    }

    #[test]
    fn parallel_probing_preserves_input_order_and_reports_all_files() {
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<PathBuf> = (0..10)
            .map(|i| dir.path().join(format!("file{i}.jpg")))
            .collect();
        let cancel = CancelFlag::new();
        let seen = Mutex::new(Vec::new());
        let probed = probe_all(
            &SlowFailProcess,
            Path::new("ffprobe.exe"),
            &files,
            None,
            &cancel,
            &|done, total, path| {
                seen.lock().unwrap().push((done, total, path.to_path_buf()));
            },
        );
        assert_eq!(probed.len(), files.len());
        for (i, item) in probed.iter().enumerate() {
            assert_eq!(item.path, files[i]);
            assert_eq!(item.result, Err(FailureKind::ProbeFailed));
        }
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), files.len());
        assert!(seen.iter().all(|(_, total, _)| *total == files.len()));
        let mut indices: Vec<usize> = seen.iter().map(|(done, _, _)| *done).collect();
        indices.sort_unstable();
        assert_eq!(indices, (0..files.len()).collect::<Vec<_>>());
    }

    struct CountingApi(AtomicUsize);

    impl ProcessApi for CountingApi {
        fn spawn(
            &self,
            _program: &Path,
            _args: &[std::ffi::OsString],
            _cwd: Option<&Path>,
        ) -> std::io::Result<Box<dyn mc_core::runner::ChildProcess>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(std::io::Error::other("must not spawn after cancellation"))
        }
    }

    #[test]
    fn parallel_probing_checks_cancellation_before_each_file() {
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<PathBuf> = (0..6)
            .map(|i| dir.path().join(format!("file{i}.jpg")))
            .collect();
        let cancel = CancelFlag::new();
        cancel.cancel();
        let api = CountingApi(AtomicUsize::new(0));
        let probed = probe_all(
            &api,
            Path::new("ffprobe.exe"),
            &files,
            None,
            &cancel,
            &|_done, _total, _path| {},
        );
        assert_eq!(api.0.load(Ordering::SeqCst), 0);
        assert_eq!(probed.len(), files.len());
        for (i, item) in probed.iter().enumerate() {
            assert_eq!(item.path, files[i]);
            assert_eq!(item.result, Err(FailureKind::Cancelled));
        }
    }
}
