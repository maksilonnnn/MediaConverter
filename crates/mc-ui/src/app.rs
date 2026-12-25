//! Root eframe application: owns the active screen (settings dialog or progress
//! window), the event channel/worker glue and the final exit code.

use crate::fonts;
use crate::progress_view::{ProgressState, ProgressUi};
use crate::settings_view::{SettingsInit, SettingsState};
use mc_core::i18n::{tr, trf, Lang};
use mc_core::plan::ConversionOptions;
use mc_core::queue::{BatchSummary, QueueEvent};
use mc_core::runner::CancelFlag;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

/// Events sent from the background conversion worker to the UI thread.
///
/// `mc-core::queue` events are wrapped in [`ProgressEvent::Queue`]; probing
/// (`ffprobe`) and final completion are represented explicitly.
#[derive(Debug, Clone)]
pub enum ProgressEvent {
    Preparing {
        done: usize,
        total: usize,
        name: String,
    },
    Queue(QueueEvent),
    Finished(BatchSummary),
}

/// Probing result passed from the settings preparation worker to the UI thread.
pub struct PreparedSettings {
    pub init: SettingsInit,
    pub on_convert: StartConversion,
}

/// Events sent by the background `--settings` preparation worker.
pub enum SettingsPrepareEvent {
    Preparing {
        done: usize,
        total: usize,
        name: String,
    },
    Ready(Box<PreparedSettings>),
    Cancelled,
    Failed,
}

/// Sends settings-preparation events to the UI thread and repaints on every event.
#[derive(Clone)]
pub struct SettingsPrepareSender {
    tx: Sender<SettingsPrepareEvent>,
    ctx: egui::Context,
}

impl SettingsPrepareSender {
    pub fn new(tx: Sender<SettingsPrepareEvent>, ctx: egui::Context) -> Self {
        Self { tx, ctx }
    }

    fn send(&self, event: SettingsPrepareEvent) {
        let _ = self.tx.send(event);
        self.ctx.request_repaint();
    }

    /// Reports progress from probing (safe to call from parallel probe workers).
    pub fn preparing(&self, done: usize, total: usize, name: String) {
        self.send(SettingsPrepareEvent::Preparing { done, total, name });
    }
}

/// Background preparation for the `--settings` dialog: probes files (in parallel)
/// on a dedicated worker while the preparation window is already visible.
pub struct SettingsPrepareRunner {
    pub total_files: usize,
    /// Returns the dialog init and converter factory, or `None` when cancelled.
    pub run: Box<
        dyn FnOnce(CancelFlag, SettingsPrepareSender) -> Option<PreparedSettings> + Send,
    >,
}

/// Sends worker events to the UI thread and repaints on every event.
#[derive(Clone)]
pub struct EventSender {
    tx: Sender<ProgressEvent>,
    ctx: egui::Context,
}

impl EventSender {
    pub fn new(tx: Sender<ProgressEvent>, ctx: egui::Context) -> Self {
        Self { tx, ctx }
    }

    pub fn send(&self, event: ProgressEvent) {
        let _ = self.tx.send(event);
        self.ctx.request_repaint();
    }
}

/// Everything the progress window needs to run and retry a batch in the background.
///
/// The closures are invoked on a dedicated worker thread (never on the UI thread).
pub struct ProgressRunner {
    pub total_files: usize,
    /// Runs the initial batch: probing, planning and sequential conversion.
    pub run: Box<dyn FnOnce(CancelFlag, EventSender) -> BatchSummary + Send>,
    /// Runs a retry for the given previously failed source paths with the same options.
    pub retry:
        Arc<dyn Fn(Vec<PathBuf>, CancelFlag, EventSender) -> BatchSummary + Send + Sync>,
    /// Opens the folder of the first successful output (through `mc-win::shell`).
    pub open_folder: Arc<dyn Fn(Option<&Path>) -> bool + Send + Sync>,
}

/// Builds a [`ProgressRunner`] when the user confirms the settings dialog.
pub type StartConversion = Arc<dyn Fn(ConversionOptions) -> ProgressRunner + Send + Sync>;

/// Result stored by the UI so `mc-app` can log the summary and return the exit code
/// after the eframe event loop has ended.
#[derive(Debug, Default, Clone)]
pub struct UiOutcome {
    pub exit_code: Option<i32>,
    pub summary: Option<BatchSummary>,
}

/// Initial screen of the root application.
pub enum InitialScreen {
    Settings {
        init: SettingsInit,
        on_convert: StartConversion,
    },
    /// Shows the preparation stage immediately and probes files on a worker
    /// thread before opening the settings dialog.
    SettingsPrepare(SettingsPrepareRunner),
    Progress(ProgressRunner),
}

enum PrepareOutcome {
    Ready(Box<PreparedSettings>),
    Cancelled,
    Failed,
}

struct SettingsPreparationState {
    lang: Lang,
    total_files: usize,
    cancel: CancelFlag,
    egui_ctx: egui::Context,
    rx: Option<Receiver<SettingsPrepareEvent>>,
    run: Option<Box<dyn FnOnce(CancelFlag, SettingsPrepareSender) -> Option<PreparedSettings> + Send>>,
    started: bool,
    preparing: Option<(usize, usize, String)>,
    outcome: Option<PrepareOutcome>,
}

impl SettingsPreparationState {
    fn new(runner: SettingsPrepareRunner, lang: Lang, ctx: &egui::Context) -> Self {
        Self {
            lang,
            total_files: runner.total_files,
            cancel: CancelFlag::new(),
            egui_ctx: ctx.clone(),
            rx: None,
            run: Some(runner.run),
            started: false,
            preparing: None,
            outcome: None,
        }
    }

    fn start(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        let Some(run) = self.run.take() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let cancel = self.cancel.clone();
        let sender = SettingsPrepareSender::new(tx, self.egui_ctx.clone());
        let finish_tx = sender.clone();
        let spawned = std::thread::Builder::new()
            .name("mc-settings-prep".into())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run(cancel, sender)
                }));
                match outcome {
                    Ok(Some(prepared)) => finish_tx.send(SettingsPrepareEvent::Ready(Box::new(prepared))),
                    Ok(None) => finish_tx.send(SettingsPrepareEvent::Cancelled),
                    Err(_) => {
                        log::error!("settings preparation worker panicked");
                        finish_tx.send(SettingsPrepareEvent::Failed);
                    }
                }
            });
        if let Err(e) = spawned {
            log::error!("could not start settings preparation worker thread: {e}");
            self.outcome = Some(PrepareOutcome::Failed);
        }
    }

    fn poll_events(&mut self) {
        let events: Vec<SettingsPrepareEvent> = match &self.rx {
            Some(rx) => rx.try_iter().collect(),
            None => Vec::new(),
        };
        for event in events {
            match event {
                SettingsPrepareEvent::Preparing { done, total, name } => {
                    self.preparing = Some((done, total, name));
                }
                SettingsPrepareEvent::Ready(prepared) => {
                    self.outcome = Some(PrepareOutcome::Ready(prepared));
                }
                SettingsPrepareEvent::Cancelled => {
                    self.outcome = Some(PrepareOutcome::Cancelled);
                }
                SettingsPrepareEvent::Failed => {
                    self.outcome = Some(PrepareOutcome::Failed);
                }
            }
        }
    }

    fn draw(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) -> Option<PrepareOutcome> {
        self.start();
        self.poll_events();
        if let Some(outcome) = self.outcome.take() {
            return Some(outcome);
        }
        let lang = self.lang;
        ui.add_space(8.0);
        ui.label(egui::RichText::new(tr(lang, "progress.stage.preparing")).strong());
        if let Some((_done, _total, name)) = &self.preparing {
            ui.label(trf(lang, "progress.preparing_file", &[("name", name)]));
        }
        ui.label(trf(
            lang,
            "progress.overall",
            &[("done", "0"), ("total", &self.total_files.to_string())],
        ));
        ui.add(egui::ProgressBar::new(0.0).animate(true).desired_width(380.0));
        ui.add_space(12.0);
        let mut cancel_clicked = false;
        ui.horizontal(|ui| {
            let can_cancel = !self.cancel.is_cancelled();
            if ui
                .add_enabled(can_cancel, egui::Button::new(tr(lang, "btn.cancel")))
                .clicked()
            {
                cancel_clicked = true;
            }
            if self.cancel.is_cancelled() {
                ui.label(tr(lang, "progress.cancelling"));
            }
        });
        if cancel_clicked {
            log::info!("user cancelled settings preparation");
            self.cancel.cancel();
            ctx.request_repaint();
        }
        None
    }
}

impl Drop for SettingsPreparationState {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

enum Screen {
    PreparingSettings(SettingsPreparationState),
    Settings {
        state: SettingsState,
        on_convert: StartConversion,
        handled: bool,
    },
    Progress(ProgressState),
}

/// Window title for the initial screen (also used for native options).
pub fn window_title(settings: bool, lang: Lang) -> String {
    if settings {
        tr(lang, "settings.window_title").to_string()
    } else {
        tr(lang, "progress.window_title").to_string()
    }
}

const SETTINGS_SIZE: [f32; 2] = [580.0, 700.0];
const PROGRESS_SIZE: [f32; 2] = [520.0, 400.0];

/// Native window options for the settings dialog or the progress window.
pub fn native_options(settings: bool, lang: Lang) -> eframe::NativeOptions {
    let size = if settings { SETTINGS_SIZE } else { PROGRESS_SIZE };
    let viewport = egui::ViewportBuilder::default()
        .with_title(window_title(settings, lang))
        .with_app_id("MediaConverter")
        .with_inner_size(size)
        .with_min_inner_size([420.0, 300.0])
        .with_resizable(true);
    eframe::NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    }
}

/// Root eframe application.
pub struct MediaConverterApp {
    screen: Screen,
    lang: Lang,
    outcome: Arc<Mutex<UiOutcome>>,
    closing: bool,
}

impl MediaConverterApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial: InitialScreen,
        lang: Lang,
        outcome: Arc<Mutex<UiOutcome>>,
    ) -> Self {
        fonts::install(&cc.egui_ctx);
        let screen = match initial {
            InitialScreen::Settings { init, on_convert } => Screen::Settings {
                state: SettingsState::new(init),
                on_convert,
                handled: false,
            },
            InitialScreen::SettingsPrepare(runner) => Screen::PreparingSettings(
                SettingsPreparationState::new(runner, lang, &cc.egui_ctx),
            ),
            InitialScreen::Progress(runner) => {
                Screen::Progress(ProgressState::new(runner, lang, &cc.egui_ctx))
            }
        };
        Self {
            screen,
            lang,
            outcome,
            closing: false,
        }
    }

    fn finish(&mut self, summary: BatchSummary) {
        let mut guard = self.outcome.lock().unwrap_or_else(|p| p.into_inner());
        guard.exit_code = Some(summary.exit_code);
        guard.summary = Some(summary);
    }

    fn finish_cancelled(&mut self) {
        let mut guard = self.outcome.lock().unwrap_or_else(|p| p.into_inner());
        guard.exit_code = Some(6);
        guard.summary = None;
    }
}

impl eframe::App for MediaConverterApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.closing {
            return;
        }
        let ctx = ui.ctx().clone();
        let lang = self.lang;
        let close_requested = ctx.input(|i| i.viewport().close_requested());

        // Evaluate the screen transition first so borrows stay simple.
        enum Transition {
            None,
            Close,
            CancelPreparation,
            FailedPreparation,
            ToSettings {
                init: SettingsInit,
                on_convert: StartConversion,
            },
            ToProgress(ProgressRunner),
        }
        let mut transition = Transition::None;

        match &mut self.screen {
            Screen::PreparingSettings(state) => {
                if close_requested {
                    log::info!("user closed the settings preparation window; cancelling preparation");
                    transition = Transition::CancelPreparation;
                } else {
                    let mut outcome = None;
                    egui::CentralPanel::default().show(ui, |ui| {
                        outcome = state.draw(&ctx, ui);
                    });
                    match outcome {
                        Some(PrepareOutcome::Ready(prepared)) => {
                            let PreparedSettings { init, on_convert } = *prepared;
                            transition = Transition::ToSettings { init, on_convert };
                        }
                        Some(PrepareOutcome::Cancelled) => {
                            log::info!("settings preparation cancelled");
                            transition = Transition::CancelPreparation;
                        }
                        Some(PrepareOutcome::Failed) => {
                            log::error!("settings preparation failed");
                            transition = Transition::FailedPreparation;
                        }
                        None => {}
                    }
                }
            }
            Screen::Settings {
                state,
                on_convert,
                handled,
            } => {
                if close_requested {
                    // Closing the settings dialog is an explicit user cancellation.
                    transition = Transition::Close;
                } else {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let action = state.ui(ui);
                        if action.cancel {
                            log::info!("user cancelled the settings dialog");
                            transition = Transition::Close;
                        } else if action.convert && !*handled {
                            if let Some(opts) = state.options() {
                                *handled = true;
                                let runner = on_convert(opts);
                                transition = Transition::ToProgress(runner);
                            }
                        }
                    });
                }
            }
            Screen::Progress(progress) => {
                let mut closed_with: Option<BatchSummary> = None;
                egui::CentralPanel::default().show(ui, |ui| {
                    if let Some(ProgressUi::Closed(summary)) = progress.ui(&ctx, ui) {
                        closed_with = Some(summary);
                    }
                });
                if let Some(summary) = closed_with {
                    log::info!(
                        "progress window closed: exit_code={} ok={}/{} failed_jobs={} cancelled={}",
                        summary.exit_code,
                        summary.ok_files,
                        summary.total_files,
                        summary.failed_jobs,
                        summary.cancelled
                    );
                    self.finish(summary);
                    transition = Transition::Close;
                }
            }
        }

        match transition {
            Transition::None => {}
            Transition::Close => {
                if matches!(self.screen, Screen::Settings { .. }) {
                    self.finish_cancelled();
                }
                self.closing = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Transition::CancelPreparation => {
                self.finish_cancelled();
                self.closing = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Transition::FailedPreparation => {
                {
                    let mut guard = self.outcome.lock().unwrap_or_else(|p| p.into_inner());
                    guard.exit_code = Some(1);
                    guard.summary = None;
                }
                self.closing = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Transition::ToSettings { init, on_convert } => {
                log::info!("settings preparation finished; opening settings dialog");
                self.screen = Screen::Settings {
                    state: SettingsState::new(init),
                    on_convert,
                    handled: false,
                };
                ctx.request_repaint();
            }
            Transition::ToProgress(runner) => {
                let total = runner.total_files;
                log::info!("starting conversion batch of {total} file(s)");
                self.screen = Screen::Progress(ProgressState::new(runner, lang, &ctx));
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(window_title(false, lang)));
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                    PROGRESS_SIZE[0],
                    PROGRESS_SIZE[1],
                )));
                ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
                    420.0, 300.0,
                )));
                ctx.request_repaint();
            }
        }
    }
}

/// Runs the eframe event loop for an initial screen. Returns the UI outcome
/// (exit code and optional final batch summary) or the eframe error.
pub fn run(initial: InitialScreen, lang: Lang) -> Result<UiOutcome, eframe::Error> {
    let settings = matches!(
        initial,
        InitialScreen::Settings { .. } | InitialScreen::SettingsPrepare(_)
    );
    let options = native_options(settings, lang);
    let outcome = Arc::new(Mutex::new(UiOutcome::default()));
    let outcome_for_app = outcome.clone();
    eframe::run_native(
        "MediaConverter",
        options,
        Box::new(move |cc| {
            Ok(Box::new(MediaConverterApp::new(
                cc,
                initial,
                lang,
                outcome_for_app,
            )))
        }),
    )?;
    let guard = outcome.lock().unwrap_or_else(|p| p.into_inner());
    Ok(guard.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn settings_preparation_reports_progress_and_cancel_outcome() {
        let ctx = egui::Context::default();
        let runner = SettingsPrepareRunner {
            total_files: 2,
            run: Box::new(|_cancel, sender| {
                sender.preparing(0, 2, "a.jpg".into());
                None
            }),
        };
        let mut state = SettingsPreparationState::new(runner, Lang::En, &ctx);
        state.start();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut outcome = None;
        while Instant::now() < deadline {
            state.poll_events();
            if let Some(o) = state.outcome.take() {
                outcome = Some(o);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(matches!(outcome, Some(PrepareOutcome::Cancelled)));
        assert_eq!(
            state.preparing.as_ref().map(|(d, t, n)| (*d, *t, n.as_str())),
            Some((0, 2, "a.jpg"))
        );
    }
}
