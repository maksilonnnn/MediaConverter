//! Sequential batch executor: runs FFmpeg per job, streams progress, atomically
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

/// Executes all jobs of `plan` sequentially. Never panics on job failures; a failed job
/// does not stop the batch. Cancellation is cooperative through `cancel`.
pub fn run_batch(
    ctx: &QueueContext<'_>,
    plan: &BatchPlan,
    cancel: &CancelFlag,
    emit: &(dyn Fn(QueueEvent) + Sync),
) -> BatchSummary {
    let total_files = plan.total_files();
    let total_jobs = plan.jobs.len();
    let mut remaining: Vec<usize> = vec![0; total_files];
    for job in &plan.jobs {
        if let Some(r) = remaining.get_mut(job.source_index) {
            *r += 1;
        }
    }
    let mut ok_flag = vec![true; total_files];
    let mut has_output = vec![false; total_files];
    let mut completed_files = 0usize;
    let mut failures: Vec<FileFailure> = Vec::new();
    let mut warnings: Vec<FileWarning> = Vec::new();
    let mut outputs: Vec<PathBuf> = Vec::new();
    let mut succeeded_jobs = 0usize;
    let mut failed_jobs = 0usize;
    let mut cancelled = false;

    emit(QueueEvent::BatchStarted { total_files, total_jobs });

    // Planning failures are reported immediately; those files have no jobs.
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
        failures.push(FileFailure {
            source_index: f.source_index,
            source: f.source.clone(),
            reason: f.failure,
            job_number: None,
        });
        failed_jobs += 1;
        if let Some(flag) = ok_flag.get_mut(f.source_index) {
            *flag = false;
        }
        if remaining.get(f.source_index).copied().unwrap_or(0) == 0 {
            completed_files += 1;
        }
    }

    let mut agg = ProgressAggregator::new(plan.job_weights());

    for (idx, job) in plan.jobs.iter().enumerate() {
        let job_number = idx + 1;
        if cancel.is_cancelled() {
            cancelled = true;
            log::info!("batch cancelled before job {job_number}");
            break;
        }
        let Some(info) = plan
            .probed
            .get(job.source_index)
            .and_then(|p| p.result.as_ref().ok())
        else {
            // Defensive: a job without probe data is treated as a failed file.
            let reason = FailureKind::ProbeFailed;
            emit(QueueEvent::JobFinished {
                job_number,
                source_index: job.source_index,
                source: job.source.clone(),
                outcome: JobOutcome::Failed { reason },
            });
            failures.push(FileFailure {
                source_index: job.source_index,
                source: job.source.clone(),
                reason,
                job_number: Some(job_number),
            });
            failed_jobs += 1;
            if let Some(flag) = ok_flag.get_mut(job.source_index) {
                *flag = false;
            }
            if let Some(r) = remaining.get_mut(job.source_index) {
                *r = r.saturating_sub(1);
                if *r == 0 {
                    completed_files += 1;
                }
            }
            agg.set_current(idx);
            agg.finish_current();
            continue;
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
        agg.set_current(idx);
        let job_start = Instant::now();
        let temp = dest_dir.join(temp_name());
        log::info!("job {job_number}: temp path {}", temp.display());
        let args = build_args(job, info, &temp);

        // Move the aggregator into a mutex so the progress callback can update it; it is
        // recovered unchanged after the streaming call returns.
        let placeholder = ProgressAggregator::new(Vec::new());
        let agg_mutex = Mutex::new(std::mem::replace(&mut agg, placeholder));
        let started_at = job_start;
        let on_progress = |update: ProgressUpdate| {
            let mut guard = agg_mutex.lock().unwrap_or_else(|p| p.into_inner());
            guard.update_current(update.out_time_us, job.duration_ms);
            let elapsed_ms = started_at.elapsed().as_millis() as u64;
            let percent = match (update.out_time_us, job.duration_ms) {
                (Some(pos), Some(d)) if d > 0 => {
                    Some(((pos as f64) / (d as f64 * 1000.0) * 100.0).clamp(0.0, 100.0))
                }
                _ => None,
            };
            let processed_ms = update.out_time_us.map(|us| us / 1000).unwrap_or(elapsed_ms);
            emit(QueueEvent::Progress(ProgressSnapshot {
                job_number,
                total_jobs,
                done_files: completed_files,
                total_files,
                source_index: job.source_index,
                source: job.source.clone(),
                source_name: source_name.clone(),
                duration_ms: job.duration_ms,
                elapsed_ms,
                processed_ms,
                percent,
                overall_percent: guard.overall_fraction() * 100.0,
                indeterminate: percent.is_none(),
            }));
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
        agg = agg_mutex.into_inner().unwrap_or_else(|p| p.into_inner());

        let wall_ms = job_start.elapsed().as_millis() as u64;
        let mut outcome_outputs: Vec<PathBuf> = Vec::new();
        let mut outcome_warnings: Vec<SubtitleWarning> = Vec::new();
        let mut job_failure: Option<FailureKind> = None;
        let mut job_cancelled = false;

        match run_result {
            Err(e) => {
                log::error!("job {job_number}: could not start ffmpeg ({}): {e}", ctx.ffmpeg.display());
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
                log::info!("job {job_number}: extracting text subtitles for {}", mp4_path.display());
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
                    ExtractionOutcome::Done { warnings: sub_warnings, sidecar } => {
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

        // Update state and emit JobFinished.
        if job_cancelled {
            emit(QueueEvent::JobFinished {
                job_number,
                source_index: job.source_index,
                source: job.source.clone(),
                outcome: JobOutcome::Cancelled,
            });
            cancelled = true;
            break;
        }
        if let Some(reason) = job_failure {
            failed_jobs += 1;
            if let Some(flag) = ok_flag.get_mut(job.source_index) {
                *flag = false;
            }
            failures.push(FileFailure {
                source_index: job.source_index,
                source: job.source.clone(),
                reason,
                job_number: Some(job_number),
            });
            emit(QueueEvent::JobFinished {
                job_number,
                source_index: job.source_index,
                source: job.source.clone(),
                outcome: JobOutcome::Failed { reason },
            });
        } else {
            succeeded_jobs += 1;
            if let Some(flag) = has_output.get_mut(job.source_index) {
                *flag = true;
            }
            for w in &outcome_warnings {
                warnings.push(FileWarning {
                    source_index: job.source_index,
                    source: job.source.clone(),
                    warning: w.clone(),
                    job_number,
                });
            }
            outputs.extend(outcome_outputs.iter().cloned());
            emit(QueueEvent::JobFinished {
                job_number,
                source_index: job.source_index,
                source: job.source.clone(),
                outcome: JobOutcome::Success {
                    outputs: outcome_outputs,
                    warnings: outcome_warnings,
                },
            });
        }
        if let Some(r) = remaining.get_mut(job.source_index) {
            *r = r.saturating_sub(1);
            if *r == 0 {
                completed_files += 1;
            }
        }
        agg.finish_current();
    }

    let ok_files = (0..total_files)
        .filter(|i| ok_flag[*i] && remaining[*i] == 0 && has_output[*i])
        .count();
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
    emit(QueueEvent::BatchFinished(summary.clone()));
    summary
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
