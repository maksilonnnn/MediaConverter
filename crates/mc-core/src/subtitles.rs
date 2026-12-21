//! Subtitle sidecar support (MP4 only): SRT extraction, SRT parsing, markup stripping,
//! building the combined `<name>-subtitles.txt` document and atomic sidecar writing.

use crate::args::extract_subtitle_args;
use crate::i18n::{fill, tr, tr_plural, trf, Lang};
use crate::naming::{stem_of, subtitle_name, temp_name};
use crate::paths::FsOps;
use crate::probe::SubtitleStream;
use crate::runner::{run_capture, CancelFlag, ProcessApi};
use std::path::{Path, PathBuf};

/// One parsed subtitle cue with a normalized SRT timing line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    /// `HH:MM:SS,mmm --> HH:MM:SS,mmm` (position parameters removed).
    pub timing: String,
    /// Cleaned text lines joined with `\n` (markup removed, never empty).
    pub text: String,
}

/// A text track ready for inclusion in the sidecar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedTrack {
    /// 1-based number among text subtitle tracks in the source.
    pub text_number: u32,
    /// Language/title description (`<lang> — <title>`), if any.
    pub description: Option<String>,
    pub cues: Vec<Cue>,
}

impl ExtractedTrack {
    /// Localized section header line, e.g. `=== Дорожка 1: rus — Режиссёрская версия ===`.
    pub fn header(&self, lang: Lang) -> String {
        let n = self.text_number.to_string();
        match self.description.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(desc) => trf(lang, "subs.header", &[("n", &n), ("desc", desc)]),
            None => trf(lang, "subs.header_nodesc", &[("n", &n)]),
        }
    }
}

/// Warnings produced by the subtitle stage of an MP4 job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubtitleWarning {
    /// No text tracks at all, graphic tracks were skipped.
    GraphicsOnly(u32),
    /// Text tracks exist, graphic tracks were skipped as well.
    GraphicsSkipped(u32),
    /// Extracting the text track with this 1-based number failed; no txt was created.
    ExtractFailed(u32),
    /// Writing/renaming the sidecar failed; the MP4 is intact.
    WriteFailed,
    /// Text tracks contained no cues; no txt was created.
    Empty,
}

impl SubtitleWarning {
    pub fn i18n_key(&self) -> &'static str {
        match self {
            SubtitleWarning::GraphicsOnly(_) => "warn.graphics_only",
            SubtitleWarning::GraphicsSkipped(_) => "warn.graphics_skipped",
            SubtitleWarning::ExtractFailed(_) => "warn.subs_extract_failed",
            SubtitleWarning::WriteFailed => "warn.subs_write_failed",
            SubtitleWarning::Empty => "warn.subs_empty",
        }
    }

    /// Localized user-facing message.
    pub fn message(&self, lang: Lang) -> String {
        match self {
            SubtitleWarning::GraphicsOnly(n) | SubtitleWarning::GraphicsSkipped(n) => {
                let n_str = n.to_string();
                let word = tr_plural(lang, "plural.tracks", *n as u64);
                trf(lang, self.i18n_key(), &[("n", &n_str), ("tracks_word", word)])
            }
            SubtitleWarning::ExtractFailed(n) => {
                let n_str = n.to_string();
                trf(lang, self.i18n_key(), &[("n", &n_str)])
            }
            SubtitleWarning::WriteFailed | SubtitleWarning::Empty => tr(lang, self.i18n_key()).to_string(),
        }
    }
}

/// Removes HTML-like tags (`<i>`, `<font ...>`, `</b>`, ...) and ASS override blocks (`{...}`)
/// from one line of subtitle text.
pub fn strip_markup(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '<' => {
                // Only treat `<...>` as a markup tag when it starts like one (`<i`, `</font`, ...);
                // a bare less-than sign in subtitle text is kept as-is.
                let tag_start = chars.get(i + 1..).and_then(|rest| {
                    let rest = if rest.first() == Some(&'/') { &rest[1..] } else { rest };
                    rest.first()
                });
                let looks_like_tag = tag_start.is_some_and(|c| c.is_ascii_alphabetic());
                if looks_like_tag {
                    if let Some(close) = chars[i + 1..].iter().position(|c| *c == '>') {
                        i += 1 + close + 1;
                    } else {
                        out.push('<');
                        i += 1;
                    }
                } else {
                    out.push('<');
                    i += 1;
                }
            }
            '{' => {
                if let Some(close) = chars[i + 1..].iter().position(|c| *c == '}') {
                    i += 1 + close + 1;
                } else {
                    out.push('{');
                    i += 1;
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Parses `HH:MM:SS,mmm` or `HH:MM:SS.mmm` into (h, m, s, ms).
fn parse_timecode(tok: &str) -> Option<(u32, u32, u32, u32)> {
    let t = tok.trim();
    let mut parts = t.split(':');
    let h: u32 = parts.next()?.trim().parse().ok()?;
    let m: u32 = parts.next()?.trim().parse().ok()?;
    let sec_ms = parts.next()?.trim();
    if parts.next().is_some() || m >= 60 {
        return None;
    }
    let (sec_str, ms_str) = sec_ms.split_once([',', '.'])?;
    let s: u32 = sec_str.trim().parse().ok()?;
    if s >= 60 {
        return None;
    }
    let ms_trim: String = ms_str.trim().chars().take(3).collect();
    if ms_trim.is_empty() || !ms_trim.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut ms: u32 = ms_trim.parse().ok()?;
    // Pad right for fewer than 3 digits: "5" -> 500 ms.
    for _ in ms_trim.len()..3 {
        ms *= 10;
    }
    Some((h, m, s, ms))
}

fn format_timecode(t: (u32, u32, u32, u32)) -> String {
    format!("{:02}:{:02}:{:02},{:03}", t.0, t.1, t.2, t.3)
}

/// Parses a timing line `<t1> --> <t2> [position params]` and normalizes it.
pub fn parse_timing_line(line: &str) -> Option<String> {
    let (left, right) = line.split_once("-->")?;
    let t1 = left.split_whitespace().last()?;
    let t2 = right.split_whitespace().next()?;
    let a = parse_timecode(t1)?;
    let b = parse_timecode(t2)?;
    Some(format!("{} --> {}", format_timecode(a), format_timecode(b)))
}

fn clean_cue_text(lines: &[&str]) -> String {
    let cleaned: Vec<String> = lines
        .iter()
        .map(|l| strip_markup(l).trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    cleaned.join("\n")
}

fn is_index_line(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && t.chars().all(|c| c.is_ascii_digit())
}

/// Parses SRT text into cues. Cues whose text is empty after markup stripping are dropped.
pub fn parse_srt(srt: &str) -> Vec<Cue> {
    let normalized = srt.trim_start_matches('\u{FEFF}').replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut cues = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some(timing) = parse_timing_line(lines[i]) else {
            i += 1;
            continue;
        };
        i += 1;
        let mut text_lines: Vec<&str> = Vec::new();
        while i < lines.len() {
            let raw = lines[i];
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                i += 1;
                break;
            }
            // Next cue without a separating blank line.
            if parse_timing_line(raw).is_some() {
                break;
            }
            if is_index_line(trimmed) && i + 1 < lines.len() && lines[i + 1].contains("-->") {
                break;
            }
            text_lines.push(raw);
            i += 1;
        }
        let text = clean_cue_text(&text_lines);
        if !text.is_empty() {
            cues.push(Cue { timing, text });
        }
    }
    cues
}

/// Builds the complete sidecar document (with UTF-8 BOM and CRLF line endings).
/// Returns `None` when there are no cues in any track (no file should be created).
pub fn build_txt(lang: Lang, tracks: &[ExtractedTrack]) -> Option<String> {
    let included: Vec<&ExtractedTrack> = tracks.iter().filter(|t| !t.cues.is_empty()).collect();
    if included.is_empty() {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    for (ti, track) in included.iter().enumerate() {
        if ti > 0 {
            lines.push(String::new());
        }
        lines.push(track.header(lang));
        lines.push(String::new());
        for (ci, cue) in track.cues.iter().enumerate() {
            if ci > 0 {
                lines.push(String::new());
            }
            lines.push(cue.timing.clone());
            for text_line in cue.text.split('\n') {
                lines.push(text_line.to_string());
            }
        }
    }
    let mut doc = String::new();
    doc.push('\u{FEFF}');
    doc.push_str(&lines.join("\r\n"));
    doc.push_str("\r\n");
    Some(doc)
}

/// Input for [`extract_and_write`].
pub struct ExtractionRequest<'a> {
    pub api: &'a dyn ProcessApi,
    pub ffmpeg: &'a Path,
    pub working_dir: Option<&'a Path>,
    pub source: &'a Path,
    /// All text subtitle streams of the source in source order.
    pub text_tracks: &'a [SubtitleStream],
    /// Number of graphic subtitle streams that will be skipped.
    pub graphic_count: u32,
    /// Destination folder (same as the MP4 folder).
    pub dest_dir: &'a Path,
    /// Final (already renamed) MP4 path; the sidecar base name derives from it.
    pub mp4_final_path: &'a Path,
    pub lang: Lang,
    pub cancel: &'a CancelFlag,
    pub fs: &'a dyn FsOps,
}

/// Outcome of the subtitle stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractionOutcome {
    Done { warnings: Vec<SubtitleWarning>, sidecar: Option<PathBuf> },
    /// User cancelled while a track was being extracted; nothing was written.
    Cancelled,
}

fn graphics_warning(graphic_count: u32, has_text_tracks: bool) -> Option<SubtitleWarning> {
    if graphic_count == 0 {
        None
    } else if has_text_tracks {
        Some(SubtitleWarning::GraphicsSkipped(graphic_count))
    } else {
        Some(SubtitleWarning::GraphicsOnly(graphic_count))
    }
}

/// Extracts every text track to SRT (one FFmpeg process per track) and, when all succeed
/// and at least one cue exists, writes the combined sidecar atomically without overwriting.
pub fn extract_and_write(req: &ExtractionRequest<'_>) -> ExtractionOutcome {
    let mut warnings = Vec::new();
    let has_text = !req.text_tracks.is_empty();
    let mut srt_outputs: Vec<String> = Vec::new();
    for (idx, track) in req.text_tracks.iter().enumerate() {
        let text_number = (idx + 1) as u32;
        let args = extract_subtitle_args(req.source, track.ordinal);
        let outcome = match run_capture(req.api, req.ffmpeg, &args, req.working_dir, req.cancel, None) {
            Ok(o) => o,
            Err(e) => {
                log::warn!(
                    "subtitle extraction failed to start for track {} of {}: {e}",
                    text_number,
                    req.source.display()
                );
                warnings.push(SubtitleWarning::ExtractFailed(text_number));
                if let Some(g) = graphics_warning(req.graphic_count, has_text) {
                    warnings.push(g);
                }
                return ExtractionOutcome::Done { warnings, sidecar: None };
            }
        };
        if outcome.cancelled {
            return ExtractionOutcome::Cancelled;
        }
        if !outcome.success() {
            let stderr = outcome.stderr_string();
            log::warn!(
                "subtitle extraction failed for track {} ({}) of {}: exit={:?} stderr: {}",
                text_number,
                track.codec,
                req.source.display(),
                outcome.exit_code,
                stderr.trim()
            );
            warnings.push(SubtitleWarning::ExtractFailed(text_number));
            if let Some(g) = graphics_warning(req.graphic_count, has_text) {
                warnings.push(g);
            }
            return ExtractionOutcome::Done { warnings, sidecar: None };
        }
        srt_outputs.push(outcome.stdout_string());
    }

    let tracks: Vec<ExtractedTrack> = req
        .text_tracks
        .iter()
        .zip(srt_outputs.iter())
        .enumerate()
        .map(|(idx, (stream, srt))| ExtractedTrack {
            text_number: (idx + 1) as u32,
            description: stream.description(),
            cues: parse_srt(srt),
        })
        .collect();
    let Some(doc) = build_txt(req.lang, &tracks) else {
        warnings.push(SubtitleWarning::Empty);
        if let Some(g) = graphics_warning(req.graphic_count, has_text) {
            warnings.push(g);
        }
        return ExtractionOutcome::Done { warnings, sidecar: None };
    };

    // Write to a unique temp file in the destination folder, then rename without overwrite.
    let temp = req.dest_dir.join(temp_name());
    if let Err(e) = req.fs.write_file(&temp, doc.as_bytes()) {
        log::warn!("could not write subtitle temp file {}: {e}", temp.display());
        warnings.push(SubtitleWarning::WriteFailed);
        if let Some(g) = graphics_warning(req.graphic_count, has_text) {
            warnings.push(g);
        }
        return ExtractionOutcome::Done { warnings, sidecar: None };
    }
    let mp4_stem = stem_of(req.mp4_final_path);
    let mut collision = 0u32;
    loop {
        let candidate = req.dest_dir.join(subtitle_name(&mp4_stem, collision));
        match req.fs.rename_noreplace(&temp, &candidate) {
            Ok(crate::paths::RenameOutcome::Ok) => {
                if let Some(g) = graphics_warning(req.graphic_count, has_text) {
                    warnings.push(g);
                }
                return ExtractionOutcome::Done { warnings, sidecar: Some(candidate) };
            }
            Ok(crate::paths::RenameOutcome::AlreadyExists) => {
                collision += 1;
            }
            Err(e) => {
                log::warn!("could not rename subtitle sidecar to {}: {e}", candidate.display());
                let _ = req.fs.remove_file(&temp);
                warnings.push(SubtitleWarning::WriteFailed);
                if let Some(g) = graphics_warning(req.graphic_count, has_text) {
                    warnings.push(g);
                }
                return ExtractionOutcome::Done { warnings, sidecar: None };
            }
        }
    }
}

/// Formats the tracked warning for logs (stable English diagnostic plus message).
pub fn warning_log_line(lang: Lang, warning: &SubtitleWarning) -> String {
    format!("{} ({})", warning.message(lang), warning.i18n_key())
}

// Keep `fill` used in case future message templates need extra placeholders.
#[allow(dead_code)]
fn _unused_fill(t: &str) -> String {
    fill(t, &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_html_and_ass_markup() {
        assert_eq!(strip_markup("<i>Hello</i> <b>world</b>"), "Hello world");
        assert_eq!(strip_markup(r##"<font color="#ffffff">Colored</font>"##), "Colored");
        assert_eq!(strip_markup(r"{\an8}Top text"), "Top text");
        assert_eq!(strip_markup("a < b and c > d"), "a < b and c > d");
        assert_eq!(strip_markup("literal {brace"), "literal {brace");
    }

    #[test]
    fn timing_line_normalization_and_position_params() {
        assert_eq!(
            parse_timing_line("00:00:01,000 --> 00:00:03,500").as_deref(),
            Some("00:00:01,000 --> 00:00:03,500")
        );
        assert_eq!(
            parse_timing_line("00:00:01.000 --> 00:00:03.5 X1:100 X2:200 Y1:10 Y2:20").as_deref(),
            Some("00:00:01,000 --> 00:00:03,500")
        );
        assert_eq!(
            parse_timing_line("  0:00:01,05 --> 0:00:02,999  ").as_deref(),
            Some("00:00:01,050 --> 00:00:02,999")
        );
        assert_eq!(parse_timing_line("01:02:03,004 --> 01:02:05,006").as_deref(), Some("01:02:03,004 --> 01:02:05,006"));
        assert_eq!(parse_timing_line("garbage --> line"), None);
        assert_eq!(parse_timing_line("00:00:01,000"), None);
    }

    #[test]
    fn parses_srt_and_drops_empty_cues() {
        let srt = "\u{FEFF}1\r\n00:00:01,000 --> 00:00:02,000\r\n<i>First</i>\r\nsecond line\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\n<font color=\"red\">{\\an8}</font>\r\n\r\n3\r\n00:00:05,000 --> 00:00:06,000\r\n{\\i1}<b>Third</b>\r\n";
        let cues = parse_srt(srt);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].timing, "00:00:01,000 --> 00:00:02,000");
        assert_eq!(cues[0].text, "First\nsecond line");
        assert_eq!(cues[1].timing, "00:00:05,000 --> 00:00:06,000");
        assert_eq!(cues[1].text, "Third");
    }

    #[test]
    fn parses_cues_without_blank_lines_or_with_index_only() {
        let srt = "1\n00:00:01,000 --> 00:00:02,000\nOne\n2\n00:00:03,000 --> 00:00:04,000\nTwo\n";
        let cues = parse_srt(srt);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[1].text, "Two");
        let srt2 = "00:00:01,000 --> 00:00:02,000\nA\n\n00:00:02,500 --> 00:00:03,000\nB\n";
        assert_eq!(parse_srt(srt2).len(), 2);
    }

    #[test]
    fn build_single_track_document() {
        let tracks = vec![ExtractedTrack {
            text_number: 1,
            description: Some("rus — Режиссёрская версия".into()),
            cues: vec![
                Cue { timing: "00:00:01,000 --> 00:00:03,000".into(), text: "Привет".into() },
                Cue { timing: "00:00:04,000 --> 00:00:05,000".into(), text: "Мир".into() },
            ],
        }];
        let doc = build_txt(Lang::Ru, &tracks).unwrap();
        assert!(doc.starts_with('\u{FEFF}'));
        assert!(doc.contains("\r\n"));
        assert!(!doc.replace("\r\n", "").contains('\n'));
        let expected = "\u{FEFF}=== Дорожка 1: rus — Режиссёрская версия ===\r\n\r\n00:00:01,000 --> 00:00:03,000\r\nПривет\r\n\r\n00:00:04,000 --> 00:00:05,000\r\nМир\r\n";
        assert_eq!(doc, expected);
    }

    #[test]
    fn build_multi_track_document_with_localized_headers() {
        let tracks = vec![
            ExtractedTrack {
                text_number: 1,
                description: Some("rus".into()),
                cues: vec![Cue { timing: "00:00:01,000 --> 00:00:02,000".into(), text: "Первый".into() }],
            },
            ExtractedTrack {
                text_number: 2,
                description: None,
                cues: vec![
                    Cue { timing: "00:00:01,000 --> 00:00:02,000".into(), text: "First".into() },
                    Cue { timing: "00:00:03,000 --> 00:00:04,000".into(), text: "Second".into() },
                ],
            },
        ];
        let ru = build_txt(Lang::Ru, &tracks).unwrap();
        let en = build_txt(Lang::En, &tracks).unwrap();
        let expected_ru = "\u{FEFF}=== Дорожка 1: rus ===\r\n\r\n00:00:01,000 --> 00:00:02,000\r\nПервый\r\n\r\n=== [Дорожка 2] ===\r\n\r\n00:00:01,000 --> 00:00:02,000\r\nFirst\r\n\r\n00:00:03,000 --> 00:00:04,000\r\nSecond\r\n";
        let expected_en = "\u{FEFF}=== Track 1: rus ===\r\n\r\n00:00:01,000 --> 00:00:02,000\r\nПервый\r\n\r\n=== [Track 2] ===\r\n\r\n00:00:01,000 --> 00:00:02,000\r\nFirst\r\n\r\n00:00:03,000 --> 00:00:04,000\r\nSecond\r\n";
        assert_eq!(ru, expected_ru);
        assert_eq!(en, expected_en);
        // Every blank-line boundary is CRLF-CRLF.
        assert!(!ru.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn empty_tracks_produce_none() {
        assert_eq!(build_txt(Lang::Ru, &[]), None);
        let tracks = vec![ExtractedTrack { text_number: 1, description: None, cues: vec![] }];
        assert_eq!(build_txt(Lang::Ru, &tracks), None);
    }

    #[test]
    fn header_descriptions() {
        let mk = |lang: Option<&str>, title: Option<&str>| SubtitleStream {
            ordinal: 0,
            codec: "subrip".into(),
            language: lang.map(str::to_string),
            title: title.map(str::to_string),
            is_text: true,
        };
        assert_eq!(mk(Some("rus"), Some("Director")).description().as_deref(), Some("rus — Director"));
        assert_eq!(mk(Some("eng"), None).description().as_deref(), Some("eng"));
        assert_eq!(mk(None, Some("Only title")).description().as_deref(), Some("Only title"));
        assert_eq!(mk(None, None).description(), None);
        assert_eq!(mk(Some("  "), Some("")).description(), None);
    }

    #[test]
    fn warning_messages_are_localized_with_plurals() {
        assert_eq!(
            SubtitleWarning::GraphicsOnly(1).message(Lang::Ru),
            "Текстовых субтитров нет; графические субтитры пропущены (1 дорожка)."
        );
        assert_eq!(
            SubtitleWarning::GraphicsSkipped(2).message(Lang::Ru),
            "Графические субтитры пропущены (2 дорожки); OCR не выполняется."
        );
        assert_eq!(
            SubtitleWarning::GraphicsSkipped(5).message(Lang::Ru),
            "Графические субтитры пропущены (5 дорожек); OCR не выполняется."
        );
        assert_eq!(
            SubtitleWarning::GraphicsOnly(2).message(Lang::En),
            "No text subtitles; graphic subtitles skipped (2 tracks)."
        );
        assert_eq!(
            SubtitleWarning::ExtractFailed(2).message(Lang::Ru),
            "Не удалось извлечь текстовые субтитры (дорожка 2); файл субтитров не создан."
        );
        assert_eq!(
            SubtitleWarning::WriteFailed.message(Lang::En),
            "Could not write the subtitle file; the MP4 was saved."
        );
        assert_eq!(
            SubtitleWarning::Empty.message(Lang::Ru),
            "Текстовые субтитры не содержат реплик; файл субтитров не создан."
        );
    }
}
