//! Batch executor: runs FFmpeg per job (sequentially for video/GIF, with a bounded
//! worker pool for eligible image/audio targets), streams progress, atomically
//! renames temp outputs without overwriting, extracts MP4 subtitle sidecars,
//! cleans temp files on failure/cancel and reports events/summary.

use crate::args::build_args;
use crate::error::FailureKind;
use crate::formats::TargetFormat;
use crate::i18n::Lang;
use crate::naming::{file_name_string, output_name, stem_of, temp_name};
use crate::paths::{FsOps, RenameOutcome};
use crate::plan::{BatchPlan, JobPlan};
use crate::progress::{ProgressAggregator, ProgressParser, ProgressUpdate};
use crate::runner::{run_streaming, CancelFlag, ProcessApi, StreamOutcome};
use crate::subtitles::{extract_and_write, ExtractionOutcome, ExtractionRequest, SubtitleWarning};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

/// Stage of the currently running job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStage {
    Converting,
    ExtractingSubtitles,
}

/// Outcome of one conversion job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobOutcome {
    Success { outputs: Vec<PathBuf>, warnings: Vec<SubtitleWarning> },
    Failed { reason: FailureKind },
    Cancelled,
}

/// Snapshot for the progress window (percent values are 0..=100).
#[derive(Debug, Clone, PartialEq)]
pub struct ProgressSnapshot {
    pub job_number: usize,
    pub total_jobs: usize,
    pub done_files: usize,
    pub total_files: usize,
    pub source_index: usize,
    pub source: PathBuf,
    pub source_name: String,
    pub duration_ms: Option<u64>,
    /// Wall-clock time since the current job started.
    pub elapsed_ms: u64,
    /// Processed media time (from `out_time_us`), falling back to elapsed wall time.
    pub processed_ms: u64,
    /// Current job progress in percent when duration is known and progress has arrived.
    pub percent: Option<f64>,
    /// Overall batch progress in percent (weighted by job duration).
    pub overall_percent: f64,
    pub indeterminate: bool,
}

/// Events emitted by the background executor to the UI/logger.
#[derive(Debug, Clone, PartialEq)]
pub enum QueueEvent {
    BatchStarted {
        total_files: usize,
        total_jobs: usize,
    },
    /// A source file failed during probing/planning (no job is created for it).
    FileFailed {
        source_index: usize,
        source: PathBuf,
        reason: FailureKind,
    },
    JobStarted {
        job_number: usize,
        total_jobs: usize,
        source_index: usize,
        source: PathBuf,
        source_name: String,
        duration_ms: Option<u64>,
    },
    Progress(ProgressSnapshot),
    Stage {
        job_number: usize,
        source: PathBuf,
        stage: JobStage,
    },
    JobFinished {
        job_number: usize,
        source_index: usize,
        source: PathBuf,
        outcome: JobOutcome,
    },
    BatchFinished(BatchSummary),
}

/// A failed source file (planning failure or failed job).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFailure {
    pub source_index: usize,
    pub source: PathBuf,
    pub reason: FailureKind,
    /// 1-based job number when the failure happened during the job, `None` for plan failures.
    pub job_number: Option<usize>,
}

/// A per-file warning (subtitle related).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileWarning {
    pub source_index: usize,
    pub source: PathBuf,
    pub warning: SubtitleWarning,
    pub job_number: usize,
}

/// Final summary of a batch run (used for the summary screen, logging and exit code).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchSummary {
    pub total_files: usize,
    pub total_jobs: usize,
    /// Files fully processed without failures (warnings allowed).
    pub ok_files: usize,
    /// Files fully processed before the batch ended (successful or failed).
    pub completed_files: usize,
    pub succeeded_jobs: usize,
    pub failed_jobs: usize,
    pub failures: Vec<FileFailure>,
    pub warnings: Vec<FileWarning>,
    pub outputs: Vec<PathBuf>,
    pub cancelled: bool,
    pub exit_code: i32,
}

impl BatchSummary {
    /// Folder of the first successful result (for "Open folder").
    pub fn first_output_dir(&self) -> Option<&Path> {
        self.outputs.first().and_then(|p| p.parent())
    }
}

/// Per-run context (OS process API, filesystem abstraction, FFmpeg path, UI language).
pub struct QueueContext<'a> {
    pub api: &'a dyn ProcessApi,
    pub fs: &'a dyn FsOps,
    pub ffmpeg: &'a Path,
    pub working_dir: Option<&'a Path>,
    pub lang: Lang,
}

/// Exit code rules (§4.4): cancel beats partial failure; else 5 for any failure; else 0.
pub fn exit_code_for(cancelled: bool, failed_jobs: usize) -> i32 {
    if cancelled {
        6
    } else if failed_jobs > 0 {
        5
    } else {
        0
    }
}

/// Classifies an OS/filesystem error from writing/renaming outputs.
pub fn classify_io_error(err: &io::Error) -> FailureKind {
    if let Some(code) = err.raw_os_error() {
        match code {
            112 | 39 => return FailureKind::NoSpace, // ERROR_DISK_FULL / ERROR_HANDLE_DISK_FULL
            5 | 65 | 19 => return FailureKind::NoWritePermission, // access denied / network access denied / write protect
            _ => {}
        }
    }
    match err.kind() {
        io::ErrorKind::PermissionDenied => FailureKind::NoWritePermission,
        io::ErrorKind::NotFound => FailureKind::Unreadable,
        _ => FailureKind::Io,
    }
}

fn cleanup_temp(fs: &dyn FsOps, path: &Path) {
    if let Err(e) = fs.remove_file(path) {
        if e.kind() != io::ErrorKind::NotFound {
            log::warn!("could not remove temporary file {}: {e}", path.display());
        }
    }
}

fn log_stderr_tail(job: &JobPlan, job_number: usize, outcome: &StreamOutcome) {
    log::error!(
        "job {} ({}) failed: exit={:?} saw_progress_end={} stderr tail ({} lines):",
        job_number,
        job.source.display(),
        outcome.exit_code,
        outcome.saw_progress_end,
        outcome.stderr_tail.len()
    );
    for line in &outcome.stderr_tail {
        if !line.trim().is_empty() {
            log::error!("  ffmpeg: {line}");
        }
    }
}

fn rename_to_free_name(
    fs: &dyn FsOps,
    temp: &Path,
    job: &JobPlan,
) -> Result<PathBuf, FailureKind> {
    let dir = job.source.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = stem_of(&job.source);
    let ext = job.output_ext();
    let mut collision = 0u32;
    loop {
        let candidate = dir.join(output_name(&stem, job.naming, ext, collision));
        match fs.rename_noreplace(temp, &candidate) {
            Ok(RenameOutcome::Ok) => return Ok(candidate),
            Ok(RenameOutcome::AlreadyExists) => {
                collision = collision.saturating_add(1);
                continue;
            }
            Err(e) => {
                log::warn!(
                    "rename {} -> {} failed: {e}",
                    temp.display(),
                    candidate.display()
                );
                return Err(classify_io_error(&e));
            }
        }
    }
}

fn job_source_dir(job: &JobPlan) -> PathBuf {
    job.source.parent().map(Path::to_path_buf).unwrap_or_default()
}

/// Maximum number of concurrent conversion jobs in a parallel batch worker pool.
pub const MAX_PARALLEL_JOBS: usize = 4;

/// Targets eligible for the parallel batch worker pool: images (except GIF)
/// and audio. Video containers and GIF remain sequential.
pub fn supports_parallel_batch(target: TargetFormat) -> bool {
    matches!(
        target,
        TargetFormat::Jpg
            | TargetFormat::Png
            | TargetFormat::Webp
            | TargetFormat::Bmp
            | TargetFormat::Mp3
            | TargetFormat::Wav
            | TargetFormat::Flac
            | TargetFormat::M4a
            | TargetFormat::Ogg
    )
}

/// Worker count for a batch: 1 for single-job batches or targets outside the
/// parallel set (video containers, GIF), otherwise at most
/// `min(available_parallelism(), MAX_PARALLEL_JOBS, jobs)`.
pub fn batch_worker_count(plan: &BatchPlan) -> usize {
    let allowed = supports_parallel_batch(plan.target)
        && plan.jobs.iter().all(|job| supports_parallel_batch(job.target));
    if !allowed || plan.jobs.len() < 2 {
        return 1;
    }
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    cpus.min(MAX_PARALLEL_JOBS).min(plan.jobs.len()).max(1)
}

struct SharedBatch {
    agg: ProgressAggregator,
    remaining: Vec<usize>,
    ok_flag: Vec<bool>,
    has_output: Vec<bool>,
    completed_files: usize,
    cancelled: bool,
    job_results: Vec<Option<JobOutcome>>,
}

/// Executes all jobs of `plan`: sequentially for video/GIF targets, and with a
/// bounded worker pool (up to [`MAX_PARALLEL_JOBS`], never more than the CPU
/// count) for eligible image/audio targets. Never panics on job failures; a
/// failed job does not stop the batch. Cancellation is cooperative through
/// `cancel` and kills every concurrently running FFmpeg process through its
/// job object.
pub fn run_batch(
    ctx: &QueueContext<'_>,
    plan: &BatchPlan,
    cancel: &CancelFlag,
    emit: &(dyn Fn(QueueEvent) + Sync),
) -> BatchSummary {
    let total_files = plan.total_files();
    let total_jobs = plan.jobs.len();
    let batch_start = Instant::now();
    let mut remaining: Vec<usize> = vec![0; total_files];
    for job in &plan.jobs {
        if let Some(r) = remaining.get_mut(job.source_index) {
            *r += 1;
        }
    }
    let mut ok_flag = vec![true; total_files];
    let mut completed_files = 0usize;

    emit(QueueEvent::BatchStarted {
        total_files,
        total_jobs,
    });

    // Planning failures are reported immediately; those files have no jobs.
    let mut plan_failures: Vec<FileFailure> = Vec::new();
    for f in &plan.failures {
        log::warn!(
            "file cannot be converted: {} ({:?})",
            f.source.display(),
            f.failure
        );
        emit(QueueEvent::FileFailed {
            source_index: f.source_index,
            source: f.source.clone(),
            reason: f.failure,
        });
        plan_failures.push(FileFailure {
            source_index: f.source_index,
            source: f.source.clone(),
            reason: f.failure,
            job_number: None,
        });
        if let Some(flag) = ok_flag.get_mut(f.source_index) {
            *flag = false;
        }
        if remaining.get(f.source_index).copied().unwrap_or(0) == 0 {
            completed_files += 1;
        }
    }

    let state = Mutex::new(SharedBatch {
        agg: ProgressAggregator::new(plan.job_weights()),
        remaining,
        ok_flag,
        has_output: vec![false; total_files],
        completed_files,
        cancelled: false,
        job_results: vec![None; total_jobs],
    });
    let next_job = AtomicUsize::new(0);
    let workers = batch_worker_count(plan);

    if workers <= 1 {
        worker_loop(ctx, plan, cancel, emit, &next_job, &state);
    } else {
        log::info!(
            "batch worker pool: {} worker(s) for target {} ({} job(s), max {})",
            workers,
            plan.target.id(),
            total_jobs,
            MAX_PARALLEL_JOBS
        );
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);
            let next_job = &next_job;
            let state = &state;
            for _ in 0..workers {
                handles.push(scope.spawn(move || {
                    worker_loop(ctx, plan, cancel, emit, next_job, state);
                }));
            }
            for handle in handles {
                if handle.join().is_err() {
                    log::error!("batch worker thread panicked");
                }
            }
        });
    }

    let mut st = state.into_inner().unwrap_or_else(|p| p.into_inner());
    let cancelled = st.cancelled;
    let mut failures = plan_failures;
    let mut failed_jobs = failures.len();
    let mut succeeded_jobs = 0usize;
    let mut warnings: Vec<FileWarning> = Vec::new();
    let mut outputs: Vec<PathBuf> = Vec::new();
    for (idx, job) in plan.jobs.iter().enumerate() {
        let job_number = idx + 1;
        match st.job_results[idx].take() {
            Some(JobOutcome::Success {
                outputs: job_outputs,
                warnings: job_warnings,
            }) => {
                succeeded_jobs += 1;
                for warning in job_warnings {
                    warnings.push(FileWarning {
                        source_index: job.source_index,
                        source: job.source.clone(),
                        warning,
                        job_number,
                    });
                }
                outputs.extend(job_outputs);
            }
            Some(JobOutcome::Failed { reason }) => {
                failed_jobs += 1;
                failures.push(FileFailure {
                    source_index: job.source_index,
                    source: job.source.clone(),
                    reason,
                    job_number: Some(job_number),
                });
            }
            Some(JobOutcome::Cancelled) | None => {}
        }
    }

    let ok_files = (0..total_files)
        .filter(|i| st.ok_flag[*i] && st.remaining[*i] == 0 && st.has_output[*i])
        .count();
    let completed_files = st.completed_files;
    let exit_code = exit_code_for(cancelled, failed_jobs);
    let summary = BatchSummary {
        total_files,
        total_jobs,
        ok_files,
        completed_files,
        succeeded_jobs,
        failed_jobs,
        failures,
        warnings,
        outputs,
        cancelled,
        exit_code,
    };
    log::info!(
        "batch finished: files ok={}/{} completed={} jobs ok={} failed={} warnings={} outputs={} cancelled={} exit_code={}",
        summary.ok_files,
        summary.total_files,
        summary.completed_files,
        summary.succeeded_jobs,
        summary.failed_jobs,
        summary.warnings.len(),
        summary.outputs.len(),
        summary.cancelled,
        summary.exit_code
    );
    log::info!("batch took {} ms", batch_start.elapsed().as_millis());
    emit(QueueEvent::BatchFinished(summary.clone()));
    summary
}

fn worker_loop(
    ctx: &QueueContext<'_>,
    plan: &BatchPlan,
    cancel: &CancelFlag,
    emit: &(dyn Fn(QueueEvent) + Sync),
    next_job: &AtomicUsize,
    state: &Mutex<SharedBatch>,
) {
    let total_jobs = plan.jobs.len();
    let total_files = plan.total_files();
    loop {
        let idx = next_job.fetch_add(1, Ordering::SeqCst);
        if idx >= total_jobs {
            break;
        }
        if cancel.is_cancelled() {
            let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
            st.cancelled = true;
            log::info!("batch cancelled before job {}", idx + 1);
            break;
        }
        {
            let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
            st.agg.set_active(idx);
        }
        let progress = |update: ProgressUpdate, elapsed_ms: u64| {
            let job = &plan.jobs[idx];
            let percent = match (update.out_time_us, job.duration_ms) {
                (Some(pos), Some(d)) if d > 0 => {
                    Some(((pos as f64) / (d as f64 * 1000.0) * 100.0).clamp(0.0, 100.0))
                }
                _ => None,
            };
            let processed_ms = update.out_time_us.map(|us| us / 1000).unwrap_or(elapsed_ms);
            let (overall_percent, done_files) = {
                let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
                st.agg.update_job(idx, update.out_time_us, job.duration_ms);
                (st.agg.overall_fraction() * 100.0, st.completed_files)
            };
            emit(QueueEvent::Progress(ProgressSnapshot {
                job_number: idx + 1,
                total_jobs,
                done_files,
                total_files,
                source_index: job.source_index,
                source: job.source.clone(),
                source_name: file_name_string(&job.source),
                duration_ms: job.duration_ms,
                elapsed_ms,
                processed_ms,
                percent,
                overall_percent,
                indeterminate: percent.is_none(),
            }));
        };
        let outcome = execute_job(ctx, plan, idx, cancel, emit, &progress);
        {
            let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
            st.agg.finish_job(idx);
            match &outcome {
                JobOutcome::Success { .. } => {
                    if let Some(flag) = st.has_output.get_mut(plan.jobs[idx].source_index) {
                        *flag = true;
                    }
                    if let Some(r) = st.remaining.get_mut(plan.jobs[idx].source_index) {
                        *r = r.saturating_sub(1);
                        if *r == 0 {
                            st.completed_files += 1;
                        }
                    }
                }
                JobOutcome::Failed { .. } => {
                    if let Some(flag) = st.ok_flag.get_mut(plan.jobs[idx].source_index) {
                        *flag = false;
                    }
                    if let Some(r) = st.remaining.get_mut(plan.jobs[idx].source_index) {
                        *r = r.saturating_sub(1);
                        if *r == 0 {
                            st.completed_files += 1;
                        }
                    }
                }
                JobOutcome::Cancelled => {
                    st.cancelled = true;
                }
            }
            st.job_results[idx] = Some(outcome.clone());
        }
        let job = &plan.jobs[idx];
        emit(QueueEvent::JobFinished {
            job_number: idx + 1,
            source_index: job.source_index,
            source: job.source.clone(),
            outcome: outcome.clone(),
        });
        if matches!(outcome, JobOutcome::Cancelled) {
            break;
        }
    }
}

fn execute_job(
    ctx: &QueueContext<'_>,
    plan: &BatchPlan,
    idx: usize,
    cancel: &CancelFlag,
    emit: &(dyn Fn(QueueEvent) + Sync),
    progress: &(dyn Fn(ProgressUpdate, u64) + Sync),
) -> JobOutcome {
    let total_jobs = plan.jobs.len();
    let job = &plan.jobs[idx];
    let job_number = idx + 1;
    if cancel.is_cancelled() {
        return JobOutcome::Cancelled;
    }
    let Some(info) = plan
        .probed
        .get(job.source_index)
        .and_then(|p| p.result.as_ref().ok())
    else {
        // Defensive: a job without probe data is treated as a failed file.
        log::warn!(
            "job {job_number}: no probe data for {}",
            job.source.display()
        );
        return JobOutcome::Failed {
            reason: FailureKind::ProbeFailed,
        };
    };

    let source_name = file_name_string(&job.source);
    let dest_dir = job_source_dir(job);
    log::info!(
        "job {job_number}/{total_jobs} started: source={} target={} quality={:?} output_ext={} audio_ordinal={:?} text_subs={} graphic_subs={} duration_ms={:?}",
        job.source.display(),
        job.target.id(),
        job.quality,
        job.output_ext(),
        job.audio_ordinal,
        job.text_subtitle_count,
        job.graphic_subtitle_count,
        job.duration_ms
    );
    emit(QueueEvent::JobStarted {
        job_number,
        total_jobs,
        source_index: job.source_index,
        source: job.source.clone(),
        source_name: source_name.clone(),
        duration_ms: job.duration_ms,
    });

    let job_start = Instant::now();
    let temp = dest_dir.join(temp_name());
    log::info!("job {job_number}: temp path {}", temp.display());
    let args = build_args(job, info, &temp);

    let started_at = job_start;
    let on_progress = |update: ProgressUpdate| {
        let elapsed_ms = started_at.elapsed().as_millis() as u64;
        progress(update, elapsed_ms);
    };

    let run_result = run_streaming(
        ctx.api,
        ctx.ffmpeg,
        &args,
        ctx.working_dir,
        cancel,
        None,
        &on_progress,
    );

    let wall_ms = job_start.elapsed().as_millis() as u64;
    let mut outcome_outputs: Vec<PathBuf> = Vec::new();
    let mut outcome_warnings: Vec<SubtitleWarning> = Vec::new();
    let mut job_failure: Option<FailureKind> = None;
    let mut job_cancelled = false;

    match run_result {
        Err(e) => {
            log::error!(
                "job {job_number}: could not start ffmpeg ({}): {e}",
                ctx.ffmpeg.display()
            );
            cleanup_temp(ctx.fs, &temp);
            job_failure = Some(FailureKind::Io);
        }
        Ok(outcome) => {
            log::info!(
                "job {job_number}: ffmpeg finished exit={:?} cancelled={} saw_progress_end={} wall_ms={wall_ms}",
                outcome.exit_code,
                outcome.cancelled,
                outcome.saw_progress_end
            );
            if outcome.cancelled || cancel.is_cancelled() {
                cleanup_temp(ctx.fs, &temp);
                job_cancelled = true;
            } else if outcome.success() && outcome.saw_progress_end {
                match rename_to_free_name(ctx.fs, &temp, job) {
                    Ok(final_path) => {
                        log::info!("job {job_number}: result {}", final_path.display());
                        outcome_outputs.push(final_path);
                    }
                    Err(kind) => {
                        log::error!("job {job_number}: could not finalize output: {kind:?}");
                        cleanup_temp(ctx.fs, &temp);
                        job_failure = Some(kind);
                    }
                }
            } else {
                log_stderr_tail(job, job_number, &outcome);
                cleanup_temp(ctx.fs, &temp);
                if outcome.exit_code == Some(0) && !outcome.saw_progress_end {
                    job_failure = Some(FailureKind::FfmpegFailed);
                } else {
                    job_failure = Some(FailureKind::from_ffmpeg_stderr(&outcome.stderr_text()));
                }
            }
        }
    }

    // Subtitle sidecar stage for MP4 jobs (after the MP4 is finalized).
    // Graphics-only sources have no text tracks to extract: the MP4 is kept and a
    // GraphicsOnly warning is reported (no sidecar is created).
    let needs_subtitle_stage = job.target == TargetFormat::Mp4
        && (job.subtitle_extract || job.graphic_subtitle_count > 0);
    if job_failure.is_none() && !job_cancelled && needs_subtitle_stage {
        if job.text_subtitle_count == 0 {
            let warning = SubtitleWarning::GraphicsOnly(job.graphic_subtitle_count);
            log::warn!(
                "job {job_number}: {}: {}",
                job.source.display(),
                crate::subtitles::warning_log_line(ctx.lang, &warning)
            );
            outcome_warnings.push(warning);
        } else {
            emit(QueueEvent::Stage {
                job_number,
                source: job.source.clone(),
                stage: JobStage::ExtractingSubtitles,
            });
            let mp4_path = outcome_outputs[0].clone();
            log::info!(
                "job {job_number}: extracting text subtitles for {}",
                mp4_path.display()
            );
            let text_tracks: Vec<_> = info.text_subtitles();
            let req = ExtractionRequest {
                api: ctx.api,
                ffmpeg: ctx.ffmpeg,
                working_dir: ctx.working_dir,
                source: &job.source,
                text_tracks: &text_tracks,
                graphic_count: job.graphic_subtitle_count,
                dest_dir: &dest_dir,
                mp4_final_path: &mp4_path,
                lang: ctx.lang,
                cancel,
                fs: ctx.fs,
            };
            match extract_and_write(&req) {
                ExtractionOutcome::Cancelled => {
                    log::info!("job {job_number}: subtitle extraction cancelled; MP4 kept");
                    job_cancelled = true;
                }
                ExtractionOutcome::Done {
                    warnings: sub_warnings,
                    sidecar,
                } => {
                    if let Some(p) = &sidecar {
                        log::info!("job {job_number}: subtitle sidecar {}", p.display());
                        outcome_outputs.push(p.clone());
                    }
                    for w in &sub_warnings {
                        log::warn!(
                            "job {job_number}: {}: {}",
                            job.source.display(),
                            crate::subtitles::warning_log_line(ctx.lang, w)
                        );
                    }
                    outcome_warnings = sub_warnings;
                }
            }
        }
    }

    if job_cancelled {
        JobOutcome::Cancelled
    } else if let Some(reason) = job_failure {
        JobOutcome::Failed { reason }
    } else {
        JobOutcome::Success {
            outputs: outcome_outputs,
            warnings: outcome_warnings,
        }
    }
}

/// Helper for tests and diagnostics: parses a full `-progress pipe:1` output string.
pub fn parse_progress_text(text: &str) -> Vec<ProgressUpdate> {
    let mut parser = ProgressParser::new();
    let mut updates = Vec::new();
    for line in text.lines() {
        if let Some(u) = parser.feed_line(line) {
            updates.push(u);
        }
    }
    updates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::MemFs;
    use crate::plan::{plan_batch, ConversionOptions, ProbedFile};
    use crate::probe::{MediaInfo, StreamInfo, StreamKind};
    use crate::runner::{ChildProcess, KillHandle};
    use std::ffi::OsString;
    use std::io::Cursor;
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Condvar};
    use std::time::Duration;

    #[derive(Default)]
    struct ProbeState {
        active: usize,
        max_active: usize,
        reached_target: bool,
        cancel_sent: bool,
    }

    #[derive(Default)]
    struct ConcurrencyProbe {
        state: Mutex<ProbeState>,
        cv: Condvar,
        spawn_count: AtomicUsize,
        kills: AtomicUsize,
    }

    impl ConcurrencyProbe {
        fn max_active(&self) -> usize {
            self.state.lock().unwrap().max_active
        }
        fn spawns(&self) -> usize {
            self.spawn_count.load(Ordering::SeqCst)
        }
        fn kills(&self) -> usize {
            self.kills.load(Ordering::SeqCst)
        }
    }

    /// Forwards `FsOps` to a shared [`MemFs`] so the fake process API and the
    /// batch executor can observe the same files without overwriting.
    struct SharedFs(Arc<MemFs>);

    impl FsOps for SharedFs {
        fn exists(&self, path: &Path) -> bool {
            self.0.exists(path)
        }
        fn is_dir(&self, path: &Path) -> bool {
            self.0.is_dir(path)
        }
        fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<RenameOutcome> {
            self.0.rename_noreplace(from, to)
        }
        fn remove_file(&self, path: &Path) -> io::Result<()> {
            self.0.remove_file(path)
        }
        fn atomic_write_replace(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.0.atomic_write_replace(path, bytes)
        }
        fn write_file(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.0.write_file(path, bytes)
        }
        fn create_dir_all(&self, path: &Path) -> io::Result<()> {
            self.0.create_dir_all(path)
        }
    }

    struct FakeBehavior {
        target_concurrent: usize,
        block_until_kill: bool,
        cancel_on_target: Option<CancelFlag>,
        fail_prefix: Option<&'static str>,
    }

    struct FakeBatchApi {
        fs: Arc<MemFs>,
        probe: Arc<ConcurrencyProbe>,
        behavior: FakeBehavior,
    }

    struct FakeKill {
        killed: Arc<AtomicBool>,
        probe: Arc<ConcurrencyProbe>,
    }

    impl KillHandle for FakeKill {
        fn kill(&self) {
            self.probe.kills.fetch_add(1, Ordering::SeqCst);
            self.killed.store(true, Ordering::SeqCst);
            self.probe.cv.notify_all();
        }
    }

    struct FakeChild {
        stdout: Option<Cursor<Vec<u8>>>,
        stderr: Option<Cursor<Vec<u8>>>,
        probe: Arc<ConcurrencyProbe>,
        killed: Arc<AtomicBool>,
        exit_code: i64,
        target_concurrent: usize,
        block_until_kill: bool,
        cancel_on_target: Option<CancelFlag>,
    }

    impl ChildProcess for FakeChild {
        fn take_stdout(&mut self) -> Option<Box<dyn std::io::Read + Send>> {
            self.stdout
                .take()
                .map(|c| Box::new(c) as Box<dyn std::io::Read + Send>)
        }
        fn take_stderr(&mut self) -> Option<Box<dyn std::io::Read + Send>> {
            self.stderr
                .take()
                .map(|c| Box::new(c) as Box<dyn std::io::Read + Send>)
        }
        fn kill_handle(&self) -> Arc<dyn KillHandle> {
            Arc::new(FakeKill {
                killed: self.killed.clone(),
                probe: self.probe.clone(),
            })
        }
        fn wait(&mut self) -> io::Result<i64> {
            let target = self.target_concurrent.max(1);
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut cancel_now = false;
            {
                let mut st = self.probe.state.lock().unwrap();
                st.active += 1;
                if st.active > st.max_active {
                    st.max_active = st.active;
                }
                if st.active >= target {
                    st.reached_target = true;
                    if self.cancel_on_target.is_some() && !st.cancel_sent {
                        st.cancel_sent = true;
                        cancel_now = true;
                    }
                    self.probe.cv.notify_all();
                }
                if target > 1 && !self.block_until_kill {
                    while !st.reached_target && Instant::now() < deadline {
                        let (g, _) = self
                            .probe
                            .cv
                            .wait_timeout(st, Duration::from_millis(50))
                            .unwrap();
                        st = g;
                    }
                }
            }
            if cancel_now {
                if let Some(flag) = &self.cancel_on_target {
                    flag.cancel();
                }
            }
            if self.block_until_kill {
                let mut st = self.probe.state.lock().unwrap();
                while !self.killed.load(Ordering::SeqCst) && Instant::now() < deadline {
                    let (g, _) = self
                        .probe
                        .cv
                        .wait_timeout(st, Duration::from_millis(50))
                        .unwrap();
                    st = g;
                }
            }
            {
                let mut st = self.probe.state.lock().unwrap();
                st.active = st.active.saturating_sub(1);
            }
            if self.block_until_kill {
                Ok(if self.killed.load(Ordering::SeqCst) { 1 } else { 99 })
            } else {
                Ok(self.exit_code)
            }
        }
    }

    impl ProcessApi for FakeBatchApi {
        fn spawn(
            &self,
            _program: &Path,
            args: &[OsString],
            _cwd: Option<&Path>,
        ) -> io::Result<Box<dyn ChildProcess>> {
            let temp = args.last().map(PathBuf::from).unwrap_or_default();
            let source = args
                .windows(2)
                .find(|w| w[0].to_string_lossy() == "-i")
                .map(|w| PathBuf::from(&w[1]))
                .unwrap_or_default();
            self.probe.spawn_count.fetch_add(1, Ordering::SeqCst);
            // Both successful and failing jobs create the temp file, so tests can
            // verify cleanup after failure/cancel and the atomic rename on success.
            self.fs.write_file(&temp, b"ffmpeg-output")?;
            let fail = self
                .behavior
                .fail_prefix
                .map(|prefix| {
                    source
                        .file_name()
                        .map(|n| n.to_string_lossy().starts_with(prefix))
                        .unwrap_or(false)
                })
                .unwrap_or(false);
            let (stdout, stderr, exit_code) = if fail {
                (Vec::new(), b"Conversion failed\n".to_vec(), 1)
            } else {
                (
                    b"out_time_us=500000\nprogress=end\n".to_vec(),
                    Vec::new(),
                    0,
                )
            };
            Ok(Box::new(FakeChild {
                stdout: Some(Cursor::new(stdout)),
                stderr: Some(Cursor::new(stderr)),
                probe: self.probe.clone(),
                killed: Arc::new(AtomicBool::new(false)),
                exit_code,
                target_concurrent: self.behavior.target_concurrent,
                block_until_kill: self.behavior.block_until_kill,
                cancel_on_target: self.behavior.cancel_on_target.clone(),
            }))
        }
    }

    fn image_info(duration_ms: u64) -> MediaInfo {
        MediaInfo {
            format_name: "image2".into(),
            duration_ms: Some(duration_ms),
            streams: vec![StreamInfo {
                index: 0,
                kind: StreamKind::Video,
                codec: "png".into(),
                width: Some(64),
                height: Some(64),
                pix_fmt: Some("rgb24".into()),
                rotation: None,
                channels: None,
                language: None,
                title: None,
                type_ordinal: 0,
                disposition_default: true,
                disposition_forced: false,
            }],
            chapters: Vec::new(),
        }
    }

    fn video_info(duration_ms: u64) -> MediaInfo {
        MediaInfo {
            format_name: "mov,mp4,m4a,3gp,3g2,mj2".into(),
            duration_ms: Some(duration_ms),
            streams: vec![
                StreamInfo {
                    index: 0,
                    kind: StreamKind::Video,
                    codec: "h264".into(),
                    width: Some(1280),
                    height: Some(720),
                    pix_fmt: Some("yuv420p".into()),
                    rotation: None,
                    channels: None,
                    language: None,
                    title: None,
                    type_ordinal: 0,
                    disposition_default: true,
                    disposition_forced: false,
                },
                StreamInfo {
                    index: 1,
                    kind: StreamKind::Audio,
                    codec: "aac".into(),
                    width: None,
                    height: None,
                    pix_fmt: None,
                    rotation: None,
                    channels: Some(2),
                    language: Some("rus".into()),
                    title: None,
                    type_ordinal: 0,
                    disposition_default: true,
                    disposition_forced: false,
                },
            ],
            chapters: Vec::new(),
        }
    }

    fn plan_for(
        fs: &MemFs,
        dir: &str,
        names: &[&str],
        info: MediaInfo,
        target: TargetFormat,
    ) -> BatchPlan {
        let probed: Vec<ProbedFile> = names
            .iter()
            .map(|name| {
                let path = PathBuf::from(format!("{dir}\\{name}"));
                fs.add_file(&path);
                ProbedFile {
                    path,
                    result: Ok(info.clone()),
                }
            })
            .collect();
        plan_batch(&probed, &ConversionOptions::fast(target), fs).unwrap()
    }

    fn temp_names(fs: &MemFs, dir: &str) -> Vec<String> {
        fs.names_in(Path::new(dir))
            .into_iter()
            .filter(|n| n.starts_with(".mediaconverter-"))
            .collect()
    }

    #[test]
    fn parallel_batch_runs_concurrently_and_keeps_failure_isolated() {
        let fs = Arc::new(MemFs::new());
        let dir = r"C:\batch";
        let names = [
            "pic01.png", "pic02.png", "pic03.png", "pic04.png", "pic05.png", "pic06.png",
            "pic07.png", "bad.png",
        ];
        let plan = plan_for(&fs, dir, &names, image_info(1000), TargetFormat::Jpg);
        assert_eq!(plan.jobs.len(), 8);
        let expected_workers = batch_worker_count(&plan);
        assert_eq!(
            expected_workers,
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
                .clamp(1, MAX_PARALLEL_JOBS)
                .min(plan.jobs.len())
        );
        let probe = Arc::new(ConcurrencyProbe::default());
        let api = FakeBatchApi {
            fs: fs.clone(),
            probe: probe.clone(),
            behavior: FakeBehavior {
                target_concurrent: expected_workers,
                block_until_kill: false,
                cancel_on_target: None,
                fail_prefix: Some("bad"),
            },
        };
        let fs_ops = SharedFs(fs.clone());
        let ctx = QueueContext {
            api: &api,
            fs: &fs_ops,
            ffmpeg: Path::new(r"C:\app\engine\ffmpeg.exe"),
            working_dir: None,
            lang: Lang::En,
        };
        let cancel = CancelFlag::new();
        let events = Mutex::new(Vec::new());
        let emit = |ev: QueueEvent| {
            events.lock().unwrap().push(ev);
        };
        let summary = run_batch(&ctx, &plan, &cancel, &emit);

        assert_eq!(summary.total_files, 8);
        assert_eq!(summary.total_jobs, 8);
        assert_eq!(summary.ok_files, 7);
        assert_eq!(summary.completed_files, 8);
        assert_eq!(summary.succeeded_jobs, 7);
        assert_eq!(summary.failed_jobs, 1);
        assert_eq!(summary.failures.len(), 1);
        assert_eq!(summary.failures[0].source, PathBuf::from(r"C:\batch\bad.png"));
        assert_eq!(summary.failures[0].reason, FailureKind::FfmpegFailed);
        assert_eq!(summary.failures[0].job_number, Some(8));
        assert_eq!(summary.exit_code, 5);
        assert!(!summary.cancelled);
        assert_eq!(summary.outputs.len(), 7);
        assert_eq!(probe.spawns(), 8);
        assert_eq!(probe.max_active(), expected_workers.max(1));

        let names_now = fs.names_in(Path::new(dir));
        for i in 1..=7 {
            assert!(names_now.contains(&format!("pic0{i}.jpg")), "{names_now:?}");
        }
        assert!(!names_now.contains(&"bad.jpg".to_string()));
        assert!(temp_names(&fs, dir).is_empty(), "{names_now:?}");

        let events = events.into_inner().unwrap();
        let started = events
            .iter()
            .filter(|e| matches!(e, QueueEvent::JobStarted { .. }))
            .count();
        let finished = events
            .iter()
            .filter(|e| matches!(e, QueueEvent::JobFinished { .. }))
            .count();
        assert_eq!(started, 8);
        assert_eq!(finished, 8);
        assert!(events.iter().any(|e| matches!(
            e,
            QueueEvent::Progress(snap) if snap.overall_percent > 0.0 && snap.percent == Some(50.0)
        )));
        assert!(matches!(
            events.last(),
            Some(QueueEvent::BatchFinished(s)) if s == &summary
        ));
    }

    #[test]
    fn parallel_batch_cancel_kills_active_jobs_and_cleans_temps() {
        let fs = Arc::new(MemFs::new());
        let dir = r"C:\batch";
        let names = [
            "pic01.png", "pic02.png", "pic03.png", "pic04.png", "pic05.png", "pic06.png",
        ];
        let plan = plan_for(&fs, dir, &names, image_info(1000), TargetFormat::Webp);
        let expected_workers = batch_worker_count(&plan);
        let probe = Arc::new(ConcurrencyProbe::default());
        let cancel = CancelFlag::new();
        let api = FakeBatchApi {
            fs: fs.clone(),
            probe: probe.clone(),
            behavior: FakeBehavior {
                target_concurrent: expected_workers,
                block_until_kill: true,
                cancel_on_target: Some(cancel.clone()),
                fail_prefix: None,
            },
        };
        let fs_ops = SharedFs(fs.clone());
        let ctx = QueueContext {
            api: &api,
            fs: &fs_ops,
            ffmpeg: Path::new(r"C:\app\engine\ffmpeg.exe"),
            working_dir: None,
            lang: Lang::En,
        };
        let events = Mutex::new(Vec::new());
        let emit = |ev: QueueEvent| {
            events.lock().unwrap().push(ev);
        };
        let summary = run_batch(&ctx, &plan, &cancel, &emit);

        assert!(summary.cancelled);
        assert_eq!(summary.exit_code, 6);
        assert_eq!(summary.succeeded_jobs, 0);
        assert!(summary.failures.is_empty());
        assert!(summary.outputs.is_empty());
        assert_eq!(probe.max_active(), expected_workers.max(1));
        assert_eq!(probe.spawns(), expected_workers.max(1));
        assert_eq!(probe.kills(), expected_workers.max(1));
        assert_eq!(temp_names(&fs, dir), Vec::<String>::new());
        let names_now = fs.names_in(Path::new(dir));
        assert_eq!(names_now.len(), names.len(), "{names_now:?}");
        assert!(names_now.iter().all(|n| n.ends_with(".png")));
        let events = events.into_inner().unwrap();
        let cancelled_jobs = events
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    QueueEvent::JobFinished {
                        outcome: JobOutcome::Cancelled,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(cancelled_jobs, expected_workers.max(1));
    }

    #[test]
    fn video_batches_stay_sequential_and_policy_matches_target() {
        for target in [
            TargetFormat::Jpg,
            TargetFormat::Png,
            TargetFormat::Webp,
            TargetFormat::Bmp,
            TargetFormat::Mp3,
            TargetFormat::Wav,
            TargetFormat::Flac,
            TargetFormat::M4a,
            TargetFormat::Ogg,
        ] {
            assert!(supports_parallel_batch(target), "{target:?}");
        }
        for target in [
            TargetFormat::Mp4,
            TargetFormat::Mkv,
            TargetFormat::Webm,
            TargetFormat::Avi,
            TargetFormat::Gif,
        ] {
            assert!(!supports_parallel_batch(target), "{target:?}");
        }

        let fs = Arc::new(MemFs::new());
        let dir = r"C:\batch";
        let names = [
            "clip01.mp4", "clip02.mp4", "clip03.mp4", "clip04.mp4", "clip05.mp4",
        ];
        let plan = plan_for(&fs, dir, &names, video_info(1000), TargetFormat::Mkv);
        assert_eq!(plan.jobs.len(), 5);
        assert_eq!(batch_worker_count(&plan), 1);
        let probe = Arc::new(ConcurrencyProbe::default());
        let api = FakeBatchApi {
            fs: fs.clone(),
            probe: probe.clone(),
            behavior: FakeBehavior {
                target_concurrent: 1,
                block_until_kill: false,
                cancel_on_target: None,
                fail_prefix: None,
            },
        };
        let fs_ops = SharedFs(fs.clone());
        let ctx = QueueContext {
            api: &api,
            fs: &fs_ops,
            ffmpeg: Path::new(r"C:\app\engine\ffmpeg.exe"),
            working_dir: None,
            lang: Lang::En,
        };
        let cancel = CancelFlag::new();
        let summary = run_batch(&ctx, &plan, &cancel, &|_| {});
        assert_eq!(summary.exit_code, 0);
        assert_eq!(summary.ok_files, 5);
        assert_eq!(summary.outputs.len(), 5);
        assert_eq!(probe.spawns(), 5);
        assert_eq!(probe.max_active(), 1);
    }

    #[test]
    fn exit_codes_follow_priority() {
        assert_eq!(exit_code_for(false, 0), 0);
        assert_eq!(exit_code_for(false, 1), 5);
        assert_eq!(exit_code_for(true, 0), 6);
        assert_eq!(exit_code_for(true, 3), 6);
    }

    #[test]
    fn io_error_classification() {
        let disk_full = io::Error::from_raw_os_error(112);
        assert_eq!(classify_io_error(&disk_full), FailureKind::NoSpace);
        let denied = io::Error::from_raw_os_error(5);
        assert_eq!(classify_io_error(&denied), FailureKind::NoWritePermission);
        let other = io::Error::from_raw_os_error(1234);
        assert_eq!(classify_io_error(&other), FailureKind::Io);
    }

    #[test]
    fn progress_text_helper() {
        let ups = parse_progress_text("out_time_us=1000\nprogress=continue\nout_time_us=2000\nprogress=end\n");
        assert_eq!(ups.len(), 2);
        assert_eq!(ups[1].out_time_us, Some(2000));
        assert!(ups[1].is_end);
    }
}
