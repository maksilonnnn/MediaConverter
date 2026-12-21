//! Root eframe application: owns the active screen (settings dialog or progress
//! window), the event channel/worker glue and the final exit code.

use crate::fonts;
use crate::progress_view::{ProgressState, ProgressUi};
use crate::settings_view::{SettingsInit, SettingsState};
use mc_core::i18n::{tr, Lang};
use mc_core::plan::ConversionOptions;
use mc_core::queue::{BatchSummary, QueueEvent};
use mc_core::runner::CancelFlag;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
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
    Progress(ProgressRunner),
}

enum Screen {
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
            ToProgress(ProgressRunner),
        }
        let mut transition = Transition::None;

        match &mut self.screen {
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
    let settings = matches!(initial, InitialScreen::Settings { .. });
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
