//! Settings dialog: summary, target format, quality, video resolution, GIF options,
//! audio track selection and expected output names.
//!
//! The view is pure UI state: it receives probed metadata and a preview callback from
//! `mc-app` and never invokes FFmpeg or touches the file system itself.

use crate::fmt;
use mc_core::error::localize_failure;
use mc_core::formats::{gif_defaults, Quality, ResolutionLimit, SourceType, TargetFormat};
use mc_core::i18n::{tr, tr_plural, trf, Lang};
use mc_core::plan::{AudioTrackChoice, ConversionOptions, PreviewEntry, TrackChoiceInfo};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Batch size above which the "large batch" warning is shown.
pub const LARGE_BATCH_THRESHOLD: usize = 20;

pub const GIF_WIDTH_MIN: u32 = 160;
pub const GIF_WIDTH_MAX: u32 = 1280;
pub const GIF_FPS_MIN: u32 = 5;
pub const GIF_FPS_MAX: u32 = 30;

/// Data supplied by `mc-app` to initialize the dialog.
pub struct SettingsInit {
    pub lang: Lang,
    pub source_type: SourceType,
    pub files: Vec<PathBuf>,
    /// Allowed, visible target formats in canonical order (default = first).
    pub targets: Vec<TargetFormat>,
    pub track_choices: Vec<TrackChoiceInfo>,
    pub max_audio_tracks: usize,
    /// Computes expected output names for the current options (via `mc-core::plan`).
    pub preview: Arc<dyn Fn(&ConversionOptions) -> Vec<PreviewEntry> + Send + Sync>,
}

/// User action produced by one frame of the dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SettingsAction {
    pub convert: bool,
    pub cancel: bool,
}

pub struct SettingsState {
    lang: Lang,
    source_type: SourceType,
    files: Vec<PathBuf>,
    targets: Vec<TargetFormat>,
    track_choices: Vec<TrackChoiceInfo>,
    max_audio_tracks: usize,
    preview_fn: Arc<dyn Fn(&ConversionOptions) -> Vec<PreviewEntry> + Send + Sync>,

    pub target: TargetFormat,
    pub quality: Quality,
    pub resolution: ResolutionLimit,
    gif_width_text: String,
    gif_fps_text: String,
    audio_choice: AudioTrackChoice,

    last_target: TargetFormat,
    cached_options: Option<ConversionOptions>,
    preview_entries: Vec<PreviewEntry>,
}

fn parse_gif_params(width_text: &str, fps_text: &str) -> Option<(u32, u32)> {
    let w: u32 = width_text.trim().parse().ok()?;
    let f: u32 = fps_text.trim().parse().ok()?;
    if (GIF_WIDTH_MIN..=GIF_WIDTH_MAX).contains(&w) && (GIF_FPS_MIN..=GIF_FPS_MAX).contains(&f) {
        Some((w, f))
    } else {
        None
    }
}

impl SettingsState {
    pub fn new(init: SettingsInit) -> Self {
        let target = init.targets.first().copied().unwrap_or(TargetFormat::Jpg);
        let quality = Quality::Medium;
        let (w, fps) = gif_defaults(quality);
        Self {
            lang: init.lang,
            source_type: init.source_type,
            files: init.files,
            targets: init.targets,
            track_choices: init.track_choices,
            max_audio_tracks: init.max_audio_tracks,
            preview_fn: init.preview,
            target,
            quality,
            resolution: ResolutionLimit::Original,
            gif_width_text: w.to_string(),
            gif_fps_text: fps.to_string(),
            audio_choice: AudioTrackChoice::All,
            last_target: target,
            cached_options: None,
            preview_entries: Vec::new(),
        }
    }

    /// Builds the current options; `None` when GIF parameters are invalid.
    pub fn options(&self) -> Option<ConversionOptions> {
        let (gif_width, gif_fps) = if self.target == TargetFormat::Gif {
            let (w, fps) = parse_gif_params(&self.gif_width_text, &self.gif_fps_text)?;
            (Some(w), Some(fps))
        } else {
            (None, None)
        };
        let audio_track = if self.target.is_audio() && self.max_audio_tracks >= 2 {
            match self.audio_choice {
                AudioTrackChoice::Only(n)
                    if self
                        .track_choices
                        .iter()
                        .any(|c| c.number == n && c.available_in_all) =>
                {
                    AudioTrackChoice::Only(n)
                }
                AudioTrackChoice::Only(n) if n > 0 => AudioTrackChoice::All,
                _ => AudioTrackChoice::All,
            }
        } else {
            AudioTrackChoice::All
        };
        Some(ConversionOptions {
            target: self.target,
            quality: self.quality,
            resolution: if self.target.is_video() && self.target != TargetFormat::Gif {
                self.resolution
            } else {
                ResolutionLimit::Original
            },
            gif_width,
            gif_fps,
            audio_track,
        })
    }

    fn refresh_preview(&mut self) {
        let Some(opts) = self.options() else {
            self.cached_options = None;
            self.preview_entries.clear();
            return;
        };
        if self.cached_options.as_ref() != Some(&opts) {
            self.preview_entries = (self.preview_fn)(&opts);
            self.cached_options = Some(opts);
        }
    }

    fn on_quality_changed(&mut self) {
        let (w, fps) = gif_defaults(self.quality);
        self.gif_width_text = w.to_string();
        self.gif_fps_text = fps.to_string();
    }

    fn on_target_changed(&mut self) {
        if self.target == TargetFormat::Gif {
            let (w, fps) = gif_defaults(self.quality);
            self.gif_width_text = w.to_string();
            self.gif_fps_text = fps.to_string();
        }
    }

    fn ui_summary(&self, ui: &mut egui::Ui) {
        let lang = self.lang;
        ui.heading(tr(lang, "settings.heading.summary"));
        ui.label(trf(
            lang,
            "settings.files_type",
            &[("type", tr(lang, self.source_type.i18n_key()))],
        ));
        let n = self.files.len();
        ui.label(trf(lang, "settings.files_count", &[("n", &n.to_string())]));
        let examples: Vec<String> = self
            .files
            .iter()
            .take(3)
            .map(|p| file_name(p))
            .collect();
        if !examples.is_empty() {
            ui.label(trf(
                lang,
                "settings.files_examples",
                &[("list", &examples.join(", "))],
            ));
        }
        if n > LARGE_BATCH_THRESHOLD {
            let word = tr_plural(lang, "plural.files", n as u64);
            ui.colored_label(
                egui::Color32::from_rgb(220, 160, 40),
                trf(
                    lang,
                    "settings.large_batch",
                    &[("n", &n.to_string()), ("files_word", word)],
                ),
            );
        }
    }

    fn ui_quality(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let lossless_no_effect = matches!(self.target, TargetFormat::Wav | TargetFormat::Bmp);
        ui.label(egui::RichText::new(tr(lang, "settings.quality")).strong());
        let before = self.quality;
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!lossless_no_effect, |ui| {
                ui.radio_value(&mut self.quality, Quality::Low, tr(lang, "quality.low"));
                ui.radio_value(&mut self.quality, Quality::Medium, tr(lang, "quality.medium"));
                ui.radio_value(&mut self.quality, Quality::High, tr(lang, "quality.high"));
            });
        });
        if self.quality != before {
            self.on_quality_changed();
        }
        if lossless_no_effect {
            let fmt_name = target_display_name(self.target, false);
            ui.label(trf(
                lang,
                "settings.quality_note.lossless",
                &[("fmt", &fmt_name)],
            ));
        } else if self.target == TargetFormat::Png {
            ui.label(tr(lang, "settings.quality_note.png"));
        } else if self.target == TargetFormat::Flac {
            ui.label(tr(lang, "settings.quality_note.flac"));
        }
    }

    fn ui_resolution(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        ui.label(egui::RichText::new(tr(lang, "settings.resolution")).strong());
        egui::ComboBox::from_id_salt("settings_resolution")
            .selected_text(tr(lang, self.resolution.i18n_key()))
            .show_ui(ui, |ui| {
                for limit in ResolutionLimit::ALL {
                    ui.selectable_value(&mut self.resolution, limit, tr(lang, limit.i18n_key()));
                }
            });
        ui.small(tr(lang, "settings.resolution_hint"));
    }

    fn ui_gif(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        ui.label(egui::RichText::new(tr(lang, "settings.gif")).strong());
        ui.horizontal(|ui| {
            ui.label(tr(lang, "settings.gif_width"));
            ui.add(egui::TextEdit::singleline(&mut self.gif_width_text).desired_width(64.0));
            ui.add_space(12.0);
            ui.label(tr(lang, "settings.gif_fps"));
            ui.add(egui::TextEdit::singleline(&mut self.gif_fps_text).desired_width(48.0));
        });
        if parse_gif_params(&self.gif_width_text, &self.gif_fps_text).is_none() {
            ui.colored_label(
                egui::Color32::from_rgb(230, 90, 90),
                tr(lang, "settings.gif_invalid"),
            );
        }
        let (dw, df) = gif_defaults(self.quality);
        ui.small(trf(
            lang,
            "settings.gif_defaults",
            &[
                ("quality", tr(lang, self.quality.i18n_key())),
                ("w", &dw.to_string()),
                ("fps", &df.to_string()),
            ],
        ));
    }

    fn ui_audio(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        ui.label(egui::RichText::new(tr(lang, "settings.audio_section")).strong());
        ui.radio_value(
            &mut self.audio_choice,
            AudioTrackChoice::All,
            tr(lang, "settings.audio_all"),
        );
        for choice in &self.track_choices {
            let sample = &choice.sample;
            let lang_text = sample
                .language
                .clone()
                .unwrap_or_else(|| tr(lang, "settings.track_no_lang").to_string());
            let title_text = sample
                .title
                .clone()
                .unwrap_or_else(|| tr(lang, "settings.track_no_title").to_string());
            let channels = sample
                .channels
                .map(|c| c.to_string())
                .unwrap_or_else(|| "—".to_string());
            let line = trf(
                lang,
                "settings.track_line",
                &[
                    ("lang", &lang_text),
                    ("title", &title_text),
                    ("codec", &sample.codec),
                    ("channels", &channels),
                ],
            );
            let label = format!("{} — {}", trf(lang, "settings.audio_track_n", &[("n", &choice.number.to_string())]), line);
            ui.horizontal(|ui| {
                ui.add_enabled_ui(choice.available_in_all, |ui| {
                    ui.radio_value(
                        &mut self.audio_choice,
                        AudioTrackChoice::Only(choice.number),
                        label,
                    );
                });
            });
            if !choice.available_in_all {
                ui.small(
                    egui::RichText::new(trf(
                        lang,
                        "settings.audio_unavailable",
                        &[("n", &choice.number.to_string())],
                    ))
                    .color(egui::Color32::from_rgb(220, 160, 40)),
                );
            }
        }
    }

    fn ui_preview(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        ui.label(egui::RichText::new(tr(lang, "settings.preview")).strong());
        egui::ScrollArea::vertical()
            .id_salt("settings_preview_scroll")
            .max_height(140.0)
            .show(ui, |ui| {
                for entry in &self.preview_entries {
                    let source = file_name(&entry.source);
                    if let Some(failure) = entry.failure {
                        let reason = localize_failure(lang, failure);
                        ui.label(trf(
                            lang,
                            "settings.preview_failed",
                            &[("source", &source), ("reason", reason)],
                        ));
                    } else {
                        let mut names: Vec<String> = entry
                            .outputs
                            .iter()
                            .map(|p| file_name(p))
                            .collect();
                        if let Some(sub) = &entry.subtitle {
                            names.push(file_name(sub));
                        }
                        let target = if names.is_empty() {
                            "—".to_string()
                        } else {
                            names.join(", ")
                        };
                        ui.label(trf(
                            lang,
                            "settings.preview_arrow",
                            &[("source", &source), ("targets", &target)],
                        ));
                    }
                }
            });
    }

    /// Draws the full settings dialog inside `ui`.
    pub fn ui(&mut self, ui: &mut egui::Ui) -> SettingsAction {
        let lang = self.lang;
        let mut action = SettingsAction::default();

        if self.target != self.last_target {
            self.last_target = self.target;
            self.on_target_changed();
        }
        self.refresh_preview();

        // Footer is drawn FIRST and pinned to the bottom of the available area,
        // so the buttons stay visible at any window size and content length.
        // TopBottomPanel draws its own separator line above the buttons.
        egui::Panel::bottom("settings_buttons").show(ui, |ui| {
                ui.horizontal(|ui| {
                    let valid = self.options().is_some();
                    if ui
                        .add_enabled(valid, egui::Button::new(tr(lang, "btn.convert")))
                        .clicked()
                    {
                        action.convert = true;
                    }
                    if ui.button(tr(lang, "btn.cancel")).clicked() {
                        action.cancel = true;
                    }
                });
            });

        // Content scrolls in the remaining height above the footer.
        egui::ScrollArea::vertical()
            .id_salt("settings_main_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.ui_summary(ui);
                ui.add_space(6.0);
                ui.separator();

                ui.label(egui::RichText::new(tr(lang, "settings.target")).strong());
                egui::ComboBox::from_id_salt("settings_target")
                    .selected_text(target_display_name(self.target, true))
                    .show_ui(ui, |ui| {
                        for target in &self.targets {
                            ui.selectable_value(
                                &mut self.target,
                                *target,
                                target_display_name(*target, false),
                            );
                        }
                    });
                ui.add_space(6.0);

                self.ui_quality(ui);
                ui.add_space(6.0);

                if self.target.is_video() && self.target != TargetFormat::Gif {
                    self.ui_resolution(ui);
                    ui.add_space(6.0);
                }
                if self.target == TargetFormat::Gif {
                    self.ui_gif(ui);
                    ui.add_space(6.0);
                }
                if self.target.is_audio() && self.max_audio_tracks >= 2 {
                    self.ui_audio(ui);
                    ui.add_space(6.0);
                }

                ui.separator();
                self.ui_preview(ui);
                ui.add_space(4.0);
                if self
                    .preview_entries
                    .iter()
                    .any(|e| e.failure.is_some())
                {
                    ui.small(tr(lang, "settings.preview_incompatible_note"));
                }
            });

        action
    }
}

/// File name for display without touching the file system.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Localized display name of a target format. `compact` gives e.g. `WEBP` instead
/// of `WEBP (lossy)` in the combo box; menu items always use the canonical name.
pub fn target_display_name(target: TargetFormat, compact: bool) -> String {
    if compact {
        target.display_name().to_string()
    } else {
        target.display_name().to_string()
    }
}

/// Formats a duration in milliseconds using the shared formatter (used in previews).
pub fn preview_duration(ms: u64) -> String {
    fmt::duration(ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn make_init(lang: Lang, targets: Vec<TargetFormat>, tracks: Vec<TrackChoiceInfo>) -> (SettingsInit, Arc<Mutex<Vec<ConversionOptions>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        let max_audio_tracks = tracks.len();
        let init = SettingsInit {
            lang,
            source_type: SourceType::Video,
            files: vec![PathBuf::from(r"C:\d\clip.mp4"), PathBuf::from(r"C:\d\clip2.mp4")],
            targets,
            track_choices: tracks,
            max_audio_tracks,
            preview: Arc::new(move |opts| {
                seen2.lock().unwrap().push(opts.clone());
                vec![PreviewEntry {
                    source: PathBuf::from(r"C:\d\clip.mp4"),
                    outputs: vec![PathBuf::from(r"C:\d\clip (audio 1).mp3")],
                    subtitle: None,
                    failure: None,
                }]
            }),
        };
        (init, seen)
    }

    #[test]
    fn defaults_are_first_target_medium_original() {
        let (init, _) = make_init(Lang::Ru, vec![TargetFormat::Mp4, TargetFormat::Mkv], vec![]);
        let state = SettingsState::new(init);
        let opts = state.options().unwrap();
        assert_eq!(opts.target, TargetFormat::Mp4);
        assert_eq!(opts.quality, Quality::Medium);
        assert_eq!(opts.resolution, ResolutionLimit::Original);
        assert_eq!(opts.audio_track, AudioTrackChoice::All);
        assert_eq!(opts.gif_width, None);
    }

    #[test]
    fn gif_validation_and_defaults() {
        let (init, _) = make_init(Lang::En, vec![TargetFormat::Gif], vec![]);
        let mut state = SettingsState::new(init);
        assert_eq!(state.options().unwrap().effective_gif(), (480, 15));
        state.gif_width_text = "100".into();
        assert!(state.options().is_none());
        state.gif_width_text = "640".into();
        state.gif_fps_text = "20".into();
        let o = state.options().unwrap();
        assert_eq!((o.gif_width, o.gif_fps), (Some(640), Some(20)));
        state.gif_fps_text = "31".into();
        assert!(state.options().is_none());
        state.gif_fps_text = "30".into();
        state.quality = Quality::High;
        state.on_quality_changed();
        assert_eq!((state.gif_width_text.as_str(), state.gif_fps_text.as_str()), ("640", "20"));
        state.quality = Quality::Low;
        state.on_quality_changed();
        assert_eq!((state.gif_width_text.as_str(), state.gif_fps_text.as_str()), ("360", "10"));
    }

    #[test]
    fn unavailable_track_cannot_be_selected() {
        let tracks = vec![
            TrackChoiceInfo {
                number: 1,
                available_in_all: true,
                sample: mc_core::plan::TrackSample {
                    language: Some("rus".into()),
                    title: None,
                    codec: "aac".into(),
                    channels: Some(2),
                },
            },
            TrackChoiceInfo {
                number: 2,
                available_in_all: false,
                sample: mc_core::plan::TrackSample {
                    language: Some("eng".into()),
                    title: None,
                    codec: "aac".into(),
                    channels: Some(2),
                },
            },
        ];
        let (init, _) = make_init(Lang::Ru, vec![TargetFormat::Mp3], tracks);
        let mut state = SettingsState::new(init);
        assert_eq!(state.options().unwrap().audio_track, AudioTrackChoice::All);
        state.audio_choice = AudioTrackChoice::Only(2);
        assert_eq!(state.options().unwrap().audio_track, AudioTrackChoice::All);
        state.audio_choice = AudioTrackChoice::Only(1);
        assert_eq!(
            state.options().unwrap().audio_track,
            AudioTrackChoice::Only(1)
        );
        // Non-audio targets ignore the audio choice.
        state.target = TargetFormat::Mkv;
        assert_eq!(state.options().unwrap().audio_track, AudioTrackChoice::All);
        // Preview is recomputed when options change.
        let (init, seen) = make_init(Lang::En, vec![TargetFormat::Mp4, TargetFormat::Mkv], vec![]);
        let mut state = SettingsState::new(init);
        state.refresh_preview();
        state.refresh_preview();
        assert_eq!(seen.lock().unwrap().len(), 1);
        state.target = TargetFormat::Mkv;
        state.refresh_preview();
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn resolution_only_for_video_containers() {
        let (init, _) = make_init(Lang::En, vec![TargetFormat::Mp4, TargetFormat::Gif], vec![]);
        let mut state = SettingsState::new(init);
        state.resolution = ResolutionLimit::P720;
        assert_eq!(state.options().unwrap().resolution, ResolutionLimit::P720);
        state.target = TargetFormat::Gif;
        assert_eq!(state.options().unwrap().resolution, ResolutionLimit::Original);
    }

    fn render_settings(state: &mut SettingsState, size: [f32; 2]) -> egui::FullOutput {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(size[0], size[1]),
            )),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = state.ui(ui);
            });
        });
        output.textures_delta.clear();
        output
    }

    fn collect_texts(
        shape: &egui::Shape,
        clip: egui::Rect,
        out: &mut Vec<(String, egui::Rect, egui::Rect)>,
    ) {
        match shape {
            egui::Shape::Text(text) => out.push((
                text.galley.text().to_string(),
                text.visual_bounding_rect(),
                clip,
            )),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_texts(shape, clip, out);
                }
            }
            _ => {}
        }
    }

    fn collect_output_texts(output: &egui::FullOutput) -> Vec<String> {
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            let mut items = Vec::new();
            collect_texts(&clipped.shape, clipped.clip_rect, &mut items);
            texts.extend(items.into_iter().map(|(text, _, _)| text));
        }
        texts
    }

    fn assert_buttons_visible_in_output(output: &egui::FullOutput, size: [f32; 2]) {
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_texts(&clipped.shape, clipped.clip_rect, &mut texts);
        }
        for label in ["Конвертировать", "Отмена"] {
            let matches: Vec<_> = texts.iter().filter(|(text, _, _)| text == label).collect();
            assert_eq!(
                matches.len(),
                1,
                "expected one visible {label:?} label at {size:?}, got {matches:?}"
            );
            let (_, rect, clip) = matches[0];
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0], size[1]));
            assert!(
                screen.contains_rect(*rect),
                "{label:?} at {size:?} is outside the window: {rect:?}"
            );
            assert!(
                clip.contains_rect(*rect),
                "{label:?} at {size:?} is clipped: rect={rect:?} clip={clip:?}"
            );
        }
    }

    fn assert_action_buttons_visible(size: [f32; 2]) {
        let (init, _) = make_init(Lang::Ru, vec![TargetFormat::Mp4, TargetFormat::Mkv], vec![]);
        let mut state = SettingsState::new(init);
        let output = render_settings(&mut state, size);
        assert_buttons_visible_in_output(&output, size);
    }

    #[test]
    fn action_buttons_are_visible_inside_default_window() {
        assert_action_buttons_visible([580.0, 700.0]);
    }

    #[test]
    fn action_buttons_are_visible_at_minimum_window_size() {
        assert_action_buttons_visible([420.0, 300.0]);
    }

    #[test]
    fn large_batch_warning_is_rendered_and_footer_stays_visible() {
        let warning_for = |n: usize| {
            trf(
                Lang::Ru,
                "settings.large_batch",
                &[
                    ("n", &n.to_string()),
                    (
                        "files_word",
                        tr_plural(Lang::Ru, "plural.files", n as u64),
                    ),
                ],
            )
        };
        for size in [[580.0, 700.0], [420.0, 300.0]] {
            let make_batch = |count: usize| {
                let (mut init, _) =
                    make_init(Lang::Ru, vec![TargetFormat::Mp4, TargetFormat::Mkv], vec![]);
                init.files = (1..=count)
                    .map(|i| PathBuf::from(format!(r"C:\d\clip{i:02}.mp4")))
                    .collect();
                SettingsState::new(init)
            };

            let mut at_threshold = make_batch(20);
            let output = render_settings(&mut at_threshold, size);
            assert_buttons_visible_in_output(&output, size);
            let texts = collect_output_texts(&output);
            assert!(
                texts.iter().any(|t| t == "Файлов в пакете: 20"),
                "missing file count at {size:?}: {texts:?}"
            );
            assert!(
                !texts.iter().any(|t| t == &warning_for(20)),
                "large-batch warning must not appear for 20 files at {size:?}"
            );

            let mut over_threshold = make_batch(21);
            let output = render_settings(&mut over_threshold, size);
            assert_buttons_visible_in_output(&output, size);
            let texts = collect_output_texts(&output);
            let warning = warning_for(21);
            assert!(
                texts.iter().any(|t| t == &warning),
                "missing large-batch warning {warning:?} at {size:?}: {texts:?}"
            );
        }
    }

    #[test]
    fn gif_section_is_rendered_and_footer_stays_visible() {
        for size in [[580.0, 700.0], [420.0, 300.0]] {
            let (init, _) = make_init(Lang::Ru, vec![TargetFormat::Gif], vec![]);
            let mut state = SettingsState::new(init);
            let output = render_settings(&mut state, size);
            assert_buttons_visible_in_output(&output, size);
            let texts = collect_output_texts(&output);
            let heading = tr(Lang::Ru, "settings.gif");
            let width_label = tr(Lang::Ru, "settings.gif_width");
            let fps_label = tr(Lang::Ru, "settings.gif_fps");
            let defaults = trf(
                Lang::Ru,
                "settings.gif_defaults",
                &[
                    ("quality", tr(Lang::Ru, Quality::Medium.i18n_key())),
                    ("w", "480"),
                    ("fps", "15"),
                ],
            );
            for expected in [heading, width_label, fps_label] {
                assert!(
                    texts.iter().any(|t| t == expected),
                    "missing GIF label {expected:?} at {size:?}: {texts:?}"
                );
            }
            assert!(
                texts.iter().any(|t| t == &defaults),
                "missing GIF defaults {defaults:?} at {size:?}: {texts:?}"
            );
        }
    }

    fn track_choice(
        number: u32,
        available_in_all: bool,
        language: Option<&str>,
    ) -> TrackChoiceInfo {
        TrackChoiceInfo {
            number,
            available_in_all,
            sample: mc_core::plan::TrackSample {
                language: language.map(str::to_string),
                title: Some(format!("Title {number}")),
                codec: "aac".into(),
                channels: Some(2),
            },
        }
    }

    #[test]
    fn audio_track_section_is_rendered_and_footer_stays_visible() {
        for size in [[580.0, 700.0], [420.0, 300.0]] {
            let tracks = vec![
                track_choice(1, true, Some("rus")),
                track_choice(2, false, None),
            ];
            let (init, _) = make_init(Lang::Ru, vec![TargetFormat::Mp3], tracks);
            let mut state = SettingsState::new(init);
            let output = render_settings(&mut state, size);
            assert_buttons_visible_in_output(&output, size);
            let texts = collect_output_texts(&output);
            let heading = tr(Lang::Ru, "settings.audio_section");
            let all = tr(Lang::Ru, "settings.audio_all");
            for expected in [heading, all] {
                assert!(
                    texts.iter().any(|t| t == expected),
                    "missing audio label {expected:?} at {size:?}: {texts:?}"
                );
            }
            if size[1] < 600.0 {
                // At the minimum window size the scroll area clips lower tracks;
                // the footer must still be visible (checked above).
                continue;
            }
            let unavailable = trf(Lang::Ru, "settings.audio_unavailable", &[("n", "2")]);
            assert!(
                texts.iter().any(|t| t == &unavailable),
                "missing unavailable-track note {unavailable:?} at {size:?}: {texts:?}"
            );
            let track1 = format!(
                "{} — {}",
                trf(Lang::Ru, "settings.audio_track_n", &[("n", "1")]),
                trf(
                    Lang::Ru,
                    "settings.track_line",
                    &[
                        ("lang", "rus"),
                        ("title", "Title 1"),
                        ("codec", "aac"),
                        ("channels", "2"),
                    ],
                )
            );
            let track2 = format!(
                "{} — {}",
                trf(Lang::Ru, "settings.audio_track_n", &[("n", "2")]),
                trf(
                    Lang::Ru,
                    "settings.track_line",
                    &[
                        ("lang", tr(Lang::Ru, "settings.track_no_lang")),
                        ("title", "Title 2"),
                        ("codec", "aac"),
                        ("channels", "2"),
                    ],
                )
            );
            for expected in [&track1, &track2] {
                assert!(
                    texts.iter().any(|t| t == expected),
                    "missing track line {expected:?} at {size:?}: {texts:?}"
                );
            }
        }
    }
}
