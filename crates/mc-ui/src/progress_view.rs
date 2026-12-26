//! Progress window: overall/current progress, subtitle extraction stage, cancel,
//! close confirmation and final summary with errors, warnings and retry.

use crate::app::{EventSender, ProgressEvent, ProgressRunner};
use crate::fmt;
use crate::settings_view::file_name;
use mc_core::error::localize_failure;
use mc_core::i18n::{tr, trf, Lang};
use mc_core::queue::{
    exit_code_for, BatchSummary, FileFailure, JobStage, ProgressSnapshot, QueueEvent,
};
use mc_core::runner::CancelFlag;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

/// Result of one progress-UI frame.
pub enum ProgressUi {
    /// The window should close with this final summary.
    Closed(BatchSummary),
}

/// Synthetic summary used only when the background worker panics (exit code 1).
pub fn panic_summary(total_files: usize) -> BatchSummary {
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
            reason: mc_core::error::FailureKind::Io,
            job_number: None,
        }],
        warnings: Vec::new(),
        outputs: Vec::new(),
        cancelled: false,
        exit_code: 1,
    }
}

/// Merges a retry run of previously failed files into the accumulated summary.
pub fn merge_retry_summary(previous: &BatchSummary, retry: BatchSummary) -> BatchSummary {
    let cancelled = previous.cancelled || retry.cancelled;
    let failures = retry.failures;
    let failed_jobs = failures.len();
    BatchSummary {
        total_files: previous.total_files,
        total_jobs: previous.total_jobs.saturating_add(retry.total_jobs),
        ok_files: (previous.ok_files + retry.ok_files).min(previous.total_files),
        completed_files: (previous.completed_files + retry.completed_files).min(previous.total_files),
        succeeded_jobs: previous.succeeded_jobs + retry.succeeded_jobs,
        failed_jobs,
        failures,
        warnings: previous
            .warnings
            .iter()
            .cloned()
            .chain(retry.warnings.into_iter())
            .collect(),
        outputs: previous
            .outputs
            .iter()
            .cloned()
            .chain(retry.outputs.into_iter())
            .collect(),
        cancelled,
        exit_code: exit_code_for(cancelled, failed_jobs),
    }
}

pub struct ProgressState {
    lang: Lang,
    total_files: usize,
    total_jobs: usize,
    cancel: CancelFlag,
    egui_ctx: egui::Context,
    rx: Option<Receiver<ProgressEvent>>,
    initial_run: Option<Box<dyn FnOnce(CancelFlag, EventSender) -> BatchSummary + Send>>,
    retry: Arc<dyn Fn(Vec<PathBuf>, CancelFlag, EventSender) -> BatchSummary + Send + Sync>,
    open_folder: Arc<dyn Fn(Option<&Path>) -> bool + Send + Sync>,

    started: bool,
    worker_active: bool,
    retry_running: bool,
    preparing: Option<(usize, usize, String)>,
    snapshot: Option<ProgressSnapshot>,
    current_source: Option<String>,
    current_job: Option<(usize, usize)>,
    /// Job numbers started but not yet finished (parallel batches can have several).
    active_jobs: BTreeSet<usize>,
    /// Jobs currently in the subtitle-extraction stage.
    extracting_jobs: BTreeSet<usize>,
    merged: Option<BatchSummary>,
    close_after_finish: bool,
    show_close_confirm: bool,
}

impl ProgressState {
    pub fn new(runner: ProgressRunner, lang: Lang, ctx: &egui::Context) -> Self {
        Self {
            lang,
            total_files: runner.total_files,
            total_jobs: 0,
            cancel: CancelFlag::new(),
            egui_ctx: ctx.clone(),
            rx: None,
            initial_run: Some(runner.run),
            retry: runner.retry,
            open_folder: runner.open_folder,
            started: false,
            worker_active: false,
            retry_running: false,
            preparing: None,
            snapshot: None,
            current_source: None,
            current_job: None,
            active_jobs: BTreeSet::new(),
            extracting_jobs: BTreeSet::new(),
            merged: None,
            close_after_finish: false,
            show_close_confirm: false,
        }
    }

    fn spawn<F>(&mut self, _ctx: &egui::Context, f: F)
    where
        F: FnOnce(CancelFlag, EventSender) -> BatchSummary + Send + 'static,
    {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let cancel = self.cancel.clone();
        let total_files = self.total_files;
        let ctx2 = self.egui_ctx.clone();
        let event_tx = EventSender::new(tx, ctx2.clone());
        self.worker_active = true;
        let spawned = std::thread::Builder::new()
            .name("mc-worker".into())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    f(cancel.clone(), event_tx.clone())
                }));
                let summary = match outcome {
                    Ok(s) => s,
                    Err(_) => {
                        log::error!("background conversion worker panicked");
                        panic_summary(total_files)
                    }
                };
                event_tx.send(ProgressEvent::Finished(summary));
            });
        if let Err(e) = spawned {
            log::error!("could not start conversion worker thread: {e}");
            self.worker_active = false;
            self.merged = Some(panic_summary(total_files));
        }
    }

    fn start_initial(&mut self, ctx: &egui::Context) {
        if self.started {
            return;
        }
        self.started = true;
        if let Some(run) = self.initial_run.take() {
            self.spawn(ctx, run);
        }
    }

    fn start_retry(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        self.cancel = CancelFlag::new();
        self.retry_running = true;
        self.preparing = None;
        self.snapshot = None;
        self.current_source = None;
        self.current_job = None;
        self.active_jobs.clear();
        self.extracting_jobs.clear();
        let retry = self.retry.clone();
        self.spawn(ctx, move |cancel, tx| retry(paths, cancel, tx));
    }

    fn poll_events(&mut self) {
        let events: Vec<ProgressEvent> = match &self.rx {
            Some(rx) => rx.try_iter().collect(),
            None => Vec::new(),
        };
        for event in events {
            match event {
                ProgressEvent::Preparing { done, total, name } => {
                    self.preparing = Some((done, total, name));
                }
                ProgressEvent::Queue(q) => match q {
                    QueueEvent::BatchStarted { total_files, total_jobs } => {
                        if !self.retry_running {
                            self.total_files = total_files;
                        }
                        self.total_jobs = total_jobs;
                        self.active_jobs.clear();
                    }
                    QueueEvent::JobStarted {
                        job_number,
                        total_jobs,
                        source_name,
                        ..
                    } => {
                        self.current_job = Some((job_number, total_jobs));
                        self.current_source = Some(source_name);
                        self.active_jobs.insert(job_number);
                        self.extracting_jobs.remove(&job_number);
                        self.preparing = None;
                    }
                    QueueEvent::Progress(snapshot) => {
                        self.current_job = Some((snapshot.job_number, snapshot.total_jobs));
                        self.current_source = Some(snapshot.source_name.clone());
                        self.active_jobs.insert(snapshot.job_number);
                        self.snapshot = Some(snapshot);
                    }
                    QueueEvent::Stage {
                        job_number, stage, ..
                    } => {
                        if stage == JobStage::ExtractingSubtitles {
                            self.extracting_jobs.insert(job_number);
                        } else {
                            self.extracting_jobs.remove(&job_number);
                        }
                    }
                    QueueEvent::JobFinished { job_number, .. } => {
                        self.active_jobs.remove(&job_number);
                        self.extracting_jobs.remove(&job_number);
                    }
                    QueueEvent::FileFailed { .. } | QueueEvent::BatchFinished(_) => {}
                },
                ProgressEvent::Finished(summary) => {
                    self.worker_active = false;
                    if self.retry_running {
                        let previous = self.merged.take().unwrap_or_else(|| panic_summary(self.total_files));
                        self.merged = Some(merge_retry_summary(&previous, summary));
                        self.retry_running = false;
                    } else {
                        self.merged = Some(summary);
                    }
                    self.preparing = None;
                    self.snapshot = None;
                    self.extracting_jobs.clear();
                    self.current_source = None;
                    self.current_job = None;
                    self.active_jobs.clear();
                }
            }
        }
    }

    fn draw_running(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let lang = self.lang;
        ui.add_space(8.0);

        if !self.extracting_jobs.is_empty() {
            ui.label(egui::RichText::new(tr(lang, "progress.stage.extracting_subs")).strong());
        } else if let Some(snap) = &self.snapshot {
            let name = self
                .current_source
                .clone()
                .unwrap_or_else(|| snap.source_name.clone());
            ui.label(trf(lang, "progress.current_file", &[("name", &name)]));
            let (job_no, jobs_total) = self.current_job.unwrap_or((snap.job_number, snap.total_jobs));
            ui.label(trf(
                lang,
                "progress.current_job",
                &[("cur", &job_no.to_string()), ("total", &jobs_total.to_string())],
            ));
            if self.active_jobs.len() > 1 {
                ui.label(trf(
                    lang,
                    "progress.active_jobs",
                    &[
                        ("active", &self.active_jobs.len().to_string()),
                        ("total", &self.total_jobs.to_string()),
                    ],
                ));
            }

            let overall = (snap.overall_percent / 100.0).clamp(0.0, 1.0) as f32;
            ui.add(egui::ProgressBar::new(overall).desired_width(380.0));
            ui.label(trf(
                lang,
                "progress.overall",
                &[
                    ("done", &snap.done_files.to_string()),
                    ("total", &snap.total_files.to_string()),
                ],
            ));

            match snap.percent {
                Some(p) => {
                    let frac = (p / 100.0).clamp(0.0, 1.0) as f32;
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .text(fmt::percent(p))
                            .desired_width(380.0),
                    );
                }
                None => {
                    ui.add(egui::ProgressBar::new(0.0).animate(true).desired_width(380.0));
                    let time = fmt::duration(snap.processed_ms);
                    ui.label(trf(lang, "progress.unknown_duration", &[("time", &time)]));
                }
            }
        } else {
            ui.label(egui::RichText::new(tr(lang, "progress.stage.preparing")).strong());
            if let Some((_done, _total, name)) = &self.preparing {
                ui.label(trf(lang, "progress.preparing_file", &[("name", name)]));
            }
            ui.add(egui::ProgressBar::new(0.0).animate(true).desired_width(380.0));
            ui.label(trf(
                lang,
                "progress.overall",
                &[("done", "0"), ("total", &self.total_files.to_string())],
            ));
        }

        ui.add_space(12.0);
        let mut cancel_clicked = false;
        ui.horizontal(|ui| {
            let can_cancel = !self.cancel.is_cancelled();
            if ui
                .add_enabled(
                    can_cancel,
                    egui::Button::new(tr(lang, "btn.cancel_conversion")),
                )
                .clicked()
            {
                cancel_clicked = true;
            }
            if self.cancel.is_cancelled() {
                ui.label(tr(lang, "progress.cancelling"));
            }
        });
        if cancel_clicked {
            log::info!("user requested cancellation in the progress window");
            self.cancel.cancel();
            ctx.request_repaint();
        }
    }

    fn draw_summary(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, summary: &BatchSummary) -> Option<ProgressUi> {
        let lang = self.lang;
        ui.add_space(8.0);
        let (title, color) = if summary.cancelled {
            (trf(lang, "progress.cancelled_title", &[("ok", &summary.ok_files.to_string()), ("total", &summary.total_files.to_string())]), egui::Color32::from_rgb(220, 170, 60))
        } else if summary.failures.is_empty() {
            (trf(lang, "progress.done_title", &[("ok", &summary.ok_files.to_string()), ("total", &summary.total_files.to_string())]), egui::Color32::from_rgb(110, 200, 120))
        } else {
            (trf(lang, "progress.done_with_errors_title", &[("ok", &summary.ok_files.to_string()), ("total", &summary.total_files.to_string())]), egui::Color32::from_rgb(230, 110, 100))
        };
        ui.label(egui::RichText::new(title).size(18.0).strong().color(color));
        ui.add_space(6.0);

        egui::ScrollArea::vertical()
            .id_salt("progress_summary_scroll")
            .max_height(180.0)
            .show(ui, |ui| {
                if !summary.failures.is_empty() {
                    ui.label(egui::RichText::new(tr(lang, "progress.errors_section")).strong());
                    for failure in &summary.failures {
                        let name = file_name(&failure.source);
                        let reason = localize_failure(lang, failure.reason);
                        ui.colored_label(
                            egui::Color32::from_rgb(230, 120, 110),
                            trf(lang, "progress.file_entry", &[("name", &name), ("reason", reason)]),
                        );
                    }
                    ui.add_space(4.0);
                }
                if !summary.warnings.is_empty() {
                    ui.label(egui::RichText::new(tr(lang, "progress.warnings_section")).strong());
                    for item in &summary.warnings {
                        let name = file_name(&item.source);
                        let warning = item.warning.message(lang);
                        ui.colored_label(
                            egui::Color32::from_rgb(225, 180, 80),
                            trf(lang, "progress.warning_entry", &[("name", &name), ("warning", &warning)]),
                        );
                    }
                }
            });

        ui.add_space(8.0);
        ui.separator();
        let mut closed = None;
        let mut retry_paths: Option<Vec<PathBuf>> = None;
        ui.horizontal(|ui| {
            let can_open = !summary.outputs.is_empty();
            if ui
                .add_enabled(can_open, egui::Button::new(tr(lang, "btn.open_folder")))
                .clicked()
            {
                let first = summary.outputs.first().map(|p| p.as_path());
                if !(self.open_folder)(first) {
                    log::warn!("could not open output folder in Explorer");
                }
            }
            let can_retry = !summary.failures.is_empty() && !summary.cancelled;
            if can_retry && ui.button(tr(lang, "btn.retry_failed")).clicked() {
                let mut paths: Vec<PathBuf> = Vec::new();
                for failure in &summary.failures {
                    if !paths.contains(&failure.source) {
                        paths.push(failure.source.clone());
                    }
                }
                retry_paths = Some(paths);
            }
            if ui.button(tr(lang, "btn.close")).clicked() {
                closed = Some(ProgressUi::Closed(summary.clone()));
            }
        });
        if let Some(paths) = retry_paths {
            self.start_retry(ctx, paths);
        }
        closed
    }

    fn draw_close_confirm(&mut self, ctx: &egui::Context) {
        if !self.show_close_confirm {
            return;
        }
        let lang = self.lang;
        let mut confirm = false;
        let mut keep = false;
        egui::Window::new(tr(lang, "progress.window_title"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(tr(lang, "progress.confirm_close"));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(tr(lang, "btn.yes_cancel")).clicked() {
                        confirm = true;
                    }
                    if ui.button(tr(lang, "btn.continue")).clicked() {
                        keep = true;
                    }
                });
            });
        if confirm {
            self.show_close_confirm = false;
            self.close_after_finish = true;
            log::info!("user confirmed closing the progress window; cancelling batch");
            self.cancel.cancel();
            ctx.request_repaint();
        } else if keep {
            self.show_close_confirm = false;
        }
    }

    /// Draws the progress window contents and handles window-close semantics.
    pub fn ui(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) -> Option<ProgressUi> {
        self.start_initial(ctx);
        self.poll_events();

        // Closing while work is running asks for confirmation; closing after completion
        // finishes normally with the accumulated summary.
        if ctx.input(|i| i.viewport().close_requested()) && !self.close_after_finish {
            if self.worker_active {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.show_close_confirm = true;
            } else if let Some(summary) = self.merged.clone() {
                return Some(ProgressUi::Closed(summary));
            }
        }

        if self.close_after_finish && !self.worker_active {
            if let Some(summary) = self.merged.clone() {
                self.close_after_finish = false;
                return Some(ProgressUi::Closed(summary));
            }
        }

        let mut result = None;
        if self.worker_active || self.merged.is_none() {
            self.draw_running(ctx, ui);
        } else if let Some(summary) = self.merged.clone() {
            result = self.draw_summary(ctx, ui, &summary);
        } else {
            self.draw_running(ctx, ui);
        }

        self.draw_close_confirm(ctx);
        result
    }
}

impl Drop for ProgressState {
    fn drop(&mut self) {
        // If the window/app is torn down while a worker is alive, make sure the job
        // object watchdog cancels and kills the child FFmpeg process.
        self.cancel.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_core::error::FailureKind;
    use mc_core::queue::JobOutcome;

    fn base(total_files: usize, ok: usize, failures: Vec<FileFailure>) -> BatchSummary {
        let failed_jobs = failures.len();
        BatchSummary {
            total_files,
            total_jobs: total_files,
            ok_files: ok,
            completed_files: total_files,
            succeeded_jobs: ok,
            failed_jobs,
            failures,
            warnings: Vec::new(),
            outputs: if ok > 0 {
                vec![PathBuf::from(format!(r"C:\d\out{ok}.jpg"))]
            } else {
                vec![]
            },
            cancelled: false,
            exit_code: exit_code_for(false, failed_jobs),
        }
    }

    #[test]
    fn retry_merge_accumulates_successes_and_replaces_failures() {
        let prev = base(
            3,
            1,
            vec![
                FileFailure { source_index: 1, source: PathBuf::from(r"C:\d\b.png"), reason: FailureKind::Unreadable, job_number: None },
                FileFailure { source_index: 2, source: PathBuf::from(r"C:\d\c.png"), reason: FailureKind::NoWritePermission, job_number: Some(2) },
            ],
        );
        assert_eq!(prev.exit_code, 5);
        let retry = base(
            1,
            1,
            vec![FileFailure { source_index: 0, source: PathBuf::from(r"C:\d\c.png"), reason: FailureKind::NoSpace, job_number: Some(1) }],
        );
        let merged = merge_retry_summary(&prev, retry);
        assert_eq!(merged.ok_files, 2);
        assert_eq!(merged.total_files, 3);
        assert_eq!(merged.failures.len(), 1);
        assert_eq!(merged.failures[0].source, PathBuf::from(r"C:\d\c.png"));
        assert_eq!(merged.exit_code, 5);
        // Retrying all failures successfully yields exit code 0 and no failures.
        let retry_ok = base(1, 1, vec![]);
        let merged2 = merge_retry_summary(&merged, retry_ok);
        assert_eq!(merged2.ok_files, 3);
        assert!(merged2.failures.is_empty());
        assert_eq!(merged2.exit_code, 0);
        assert_eq!(merged2.outputs.len(), 3);
    }

    #[test]
    fn panic_summary_has_internal_error_code() {
        let s = panic_summary(4);
        assert_eq!(s.exit_code, 1);
        assert_eq!(s.total_files, 4);
        assert_eq!(s.failures.len(), 1);
    }

    fn snapshot_for(
        job_number: usize,
        total_jobs: usize,
        percent: Option<f64>,
        overall_percent: f64,
    ) -> ProgressSnapshot {
        ProgressSnapshot {
            job_number,
            total_jobs,
            done_files: 0,
            total_files: total_jobs,
            source_index: job_number - 1,
            source: PathBuf::from(format!(r"C:\d\pic{job_number}.png")),
            source_name: format!("pic{job_number}.png"),
            duration_ms: Some(1000),
            elapsed_ms: 100,
            processed_ms: 500,
            percent,
            overall_percent,
            indeterminate: percent.is_none(),
        }
    }

    #[test]
    fn progress_tracks_parallel_active_jobs_and_extraction_stage() {
        let ctx = egui::Context::default();
        let runner = ProgressRunner {
            total_files: 3,
            run: Box::new(|_, _| panic_summary(3)),
            retry: Arc::new(|_, _, _| panic_summary(3)),
            open_folder: Arc::new(|_| false),
        };
        let mut state = ProgressState::new(runner, Lang::En, &ctx);
        let (tx, rx) = mpsc::channel();
        state.rx = Some(rx);
        tx.send(ProgressEvent::Queue(QueueEvent::BatchStarted {
            total_files: 3,
            total_jobs: 3,
        }))
        .unwrap();
        for n in 1..=3 {
            tx.send(ProgressEvent::Queue(QueueEvent::JobStarted {
                job_number: n,
                total_jobs: 3,
                source_index: n - 1,
                source: PathBuf::from(format!(r"C:\d\pic{n}.png")),
                source_name: format!("pic{n}.png"),
                duration_ms: Some(1000),
            }))
            .unwrap();
        }
        tx.send(ProgressEvent::Queue(QueueEvent::Progress(snapshot_for(
            1,
            3,
            Some(50.0),
            20.0,
        ))))
        .unwrap();
        tx.send(ProgressEvent::Queue(QueueEvent::Progress(snapshot_for(
            3,
            3,
            Some(25.0),
            30.0,
        ))))
        .unwrap();
        state.poll_events();
        assert_eq!(state.active_jobs.len(), 3);
        assert!(state.active_jobs.contains(&1));
        assert!(state.active_jobs.contains(&2));
        assert!(state.active_jobs.contains(&3));
        let snap = state.snapshot.as_ref().unwrap();
        assert_eq!(snap.job_number, 3);
        assert_eq!(snap.overall_percent, 30.0);

        tx.send(ProgressEvent::Queue(QueueEvent::JobFinished {
            job_number: 1,
            source_index: 0,
            source: PathBuf::from(r"C:\d\pic1.png"),
            outcome: JobOutcome::Success {
                outputs: vec![],
                warnings: vec![],
            },
        }))
        .unwrap();
        tx.send(ProgressEvent::Queue(QueueEvent::Stage {
            job_number: 2,
            source: PathBuf::from(r"C:\d\pic2.mp4"),
            stage: JobStage::ExtractingSubtitles,
        }))
        .unwrap();
        state.poll_events();
        assert_eq!(state.active_jobs.len(), 2);
        assert!(state.extracting_jobs.contains(&2));

        tx.send(ProgressEvent::Queue(QueueEvent::JobFinished {
            job_number: 2,
            source_index: 1,
            source: PathBuf::from(r"C:\d\pic2.mp4"),
            outcome: JobOutcome::Cancelled,
        }))
        .unwrap();
        state.poll_events();
        assert_eq!(state.active_jobs.len(), 1);
        assert!(state.extracting_jobs.is_empty());

        tx.send(ProgressEvent::Finished(base(3, 2, vec![])))
            .unwrap();
        state.poll_events();
        assert!(state.active_jobs.is_empty());
        assert!(state.extracting_jobs.is_empty());
        assert!(state.snapshot.is_none());
        assert!(state.merged.is_some());
    }
}
