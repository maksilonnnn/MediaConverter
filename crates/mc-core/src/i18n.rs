//! Localization catalog (Russian / English).
//!
//! Every user-visible string lives here. Both languages are stored in the same
//! entry, so key sets are identical by construction. Missing keys fall back to
//! English and emit a warning log record.

use std::collections::HashSet;
use std::sync::OnceLock;

/// Interface language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Ru,
    En,
}

impl Lang {
    /// Primary language id (`GetUserDefaultUILanguage() & 0x3FF`).
    /// Russian (0x19) selects `Ru`; everything else selects `En`.
    pub fn from_lang_id(lang_id: u32) -> Lang {
        if (lang_id & 0x3FF) == 0x19 {
            Lang::Ru
        } else {
            Lang::En
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::Ru => "ru",
            Lang::En => "en",
        }
    }

    pub fn from_code(s: &str) -> Option<Lang> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ru" => Some(Lang::Ru),
            "en" => Some(Lang::En),
            _ => None,
        }
    }
}

/// A plain string entry holding both languages.
pub struct Entry {
    pub key: &'static str,
    pub ru: &'static str,
    pub en: &'static str,
}

/// A pluralized string entry. `{n}` is replaced with the number.
/// Russian uses one/few/many, English uses one/other.
pub struct PluralEntry {
    pub key: &'static str,
    pub ru_one: &'static str,
    pub ru_few: &'static str,
    pub ru_many: &'static str,
    pub en_one: &'static str,
    pub en_other: &'static str,
}

macro_rules! e {
    ($key:expr, $ru:expr, $en:expr) => {
        Entry { key: $key, ru: $ru, en: $en }
    };
}

macro_rules! p {
    ($key:expr, $ru_one:expr, $ru_few:expr, $ru_many:expr, $en_one:expr, $en_other:expr) => {
        PluralEntry {
            key: $key,
            ru_one: $ru_one,
            ru_few: $ru_few,
            ru_many: $ru_many,
            en_one: $en_one,
            en_other: $en_other,
        }
    };
}

/// All non-plural strings.
pub static CATALOG: &[Entry] = &[
    // --- Explorer menu -----------------------------------------------------
    e!("menu.convert", "Конвертировать", "Convert"),
    e!("menu.settings", "С настройками…", "With settings…"),
    // --- Common buttons ----------------------------------------------------
    e!("btn.convert", "Конвертировать", "Convert"),
    e!("btn.cancel", "Отмена", "Cancel"),
    e!("btn.close", "Закрыть", "Close"),
    e!("btn.open_folder", "Открыть папку", "Open folder"),
    e!("btn.retry_failed", "Повторить неудачные", "Retry failed"),
    e!("btn.cancel_conversion", "Отменить", "Cancel"),
    e!("btn.yes_cancel", "Да, отменить", "Yes, cancel"),
    e!("btn.continue", "Продолжить", "Continue"),
    // --- Source types ------------------------------------------------------
    e!("type.image", "Изображения", "Images"),
    e!("type.video", "Видео", "Video"),
    e!("type.audio", "Аудио", "Audio"),
    // --- Quality -----------------------------------------------------------
    e!("quality.low", "Низкое", "Low"),
    e!("quality.medium", "Среднее", "Medium"),
    e!("quality.high", "Высокое", "High"),
    // --- Resolution --------------------------------------------------------
    e!("resolution.original", "Оригинальное", "Original"),
    e!("resolution.1080p", "1080p (1920×1080)", "1080p (1920×1080)"),
    e!("resolution.720p", "720p (1280×720)", "720p (1280×720)"),
    e!("resolution.480p", "480p (854×480)", "480p (854×480)"),
    // --- Settings dialog ---------------------------------------------------
    e!("settings.window_title", "MediaConverter — настройки", "MediaConverter — Settings"),
    e!("settings.heading.summary", "Сводка", "Summary"),
    e!("settings.files_type", "Тип файлов: {type}", "File type: {type}"),
    e!("settings.files_count", "Файлов в пакете: {n}", "Files in batch: {n}"),
    e!("settings.files_examples", "Примеры: {list}", "Examples: {list}"),
    e!(
        "settings.large_batch",
        "Большой пакет: {n} {files_word}. Конвертация может занять длительное время.",
        "Large batch: {n} {files_word}. Conversion may take a long time."
    ),
    e!("settings.target", "Целевой формат", "Target format"),
    e!("settings.quality", "Качество", "Quality"),
    e!(
        "settings.quality_note.png",
        "Для PNG уровень качества меняет только степень сжатия и скорость.",
        "For PNG the quality level changes only the compression level and speed."
    ),
    e!(
        "settings.quality_note.flac",
        "Для FLAC уровень качества меняет только степень сжатия и скорость (сжатие без потерь).",
        "For FLAC the quality level changes only the compression level and speed (lossless)."
    ),
    e!(
        "settings.quality_note.lossless",
        "Для формата {fmt} качество не меняется (сжатие без потерь).",
        "For {fmt} quality does not change (lossless compression)."
    ),
    e!("settings.resolution", "Разрешение", "Resolution"),
    e!(
        "settings.resolution_hint",
        "Уменьшение — только если исходник больше выбранной рамки; увеличения нет, пропорции сохраняются.",
        "Downscaling only when the source is larger than the selected frame; no upscaling, aspect ratio preserved."
    ),
    e!("settings.gif", "Параметры GIF", "GIF options"),
    e!("settings.gif_width", "Ширина, px (допустимо 160–1280)", "Width, px (160–1280 allowed)"),
    e!("settings.gif_fps", "Частота кадров, fps (допустимо 5–30)", "Frame rate, fps (5–30 allowed)"),
    e!(
        "settings.gif_defaults",
        "Значения по умолчанию для уровня «{quality}»: {w} px, {fps} fps.",
        "Defaults for the {quality} level: {w} px, {fps} fps."
    ),
    e!(
        "settings.gif_invalid",
        "Ширина должна быть целым числом от 160 до 1280, частота кадров — от 5 до 30.",
        "Width must be an integer from 160 to 1280 and frame rate from 5 to 30."
    ),
    e!("settings.audio_section", "Аудиодорожка", "Audio track"),
    e!(
        "settings.audio_all",
        "Все дорожки — по файлу на дорожку",
        "All tracks — one file per track"
    ),
    e!("settings.audio_track_n", "Только дорожка № {n}", "Only track #{n}"),
    e!(
        "settings.track_line",
        "{lang} — {title} ({codec}, каналов: {channels})",
        "{lang} — {title} ({codec}, {channels} ch)"
    ),
    e!("settings.track_no_lang", "язык не указан", "language not specified"),
    e!("settings.track_no_title", "без названия", "untitled"),
    e!(
        "settings.audio_unavailable",
        "Дорожка № {n} есть не во всех файлах пакета и недоступна для выбора.",
        "Track #{n} is not present in every file of the batch and cannot be selected."
    ),
    e!("settings.preview", "Ожидаемые имена", "Expected file names"),
    e!(
        "settings.preview_arrow",
        "{source} → {targets}",
        "{source} → {targets}"
    ),
    e!(
        "settings.preview_failed",
        "{source} → ошибка: {reason}",
        "{source} → error: {reason}"
    ),
    e!(
        "settings.preview_incompatible_note",
        "Файлы, к которым выбранный формат неприменим, будут помечены ошибкой; остальные файлы конвертируются.",
        "Files to which the selected format does not apply will be marked as failed; the other files will be converted."
    ),
    e!("settings.engine_checking", "Проверка движка FFmpeg…", "Checking the FFmpeg engine…"),
    // --- Progress window ---------------------------------------------------
    e!("progress.window_title", "MediaConverter — конвертация", "MediaConverter — Conversion"),
    e!("progress.stage.preparing", "Подготовка…", "Preparing…"),
    e!("progress.stage.extracting_subs", "Извлечение субтитров…", "Extracting subtitles…"),
    e!("progress.overall", "Готово файлов: {done} из {total}", "Files done: {done} of {total}"),
    e!("progress.current_file", "Текущий файл: {name}", "Current file: {name}"),
    e!("progress.current_job", "Задание {cur} из {total}", "Job {cur} of {total}"),
    e!("progress.active_jobs", "Активных заданий: {active} из {total}", "Active jobs: {active} of {total}"),
    e!("progress.unknown_duration", "Обработано: {time}", "Processed: {time}"),
    e!("progress.preparing_file", "Подготовка: {name}", "Preparing: {name}"),
    e!("progress.cancelling", "Отмена…", "Cancelling…"),
    e!("progress.done_title", "Готово: {ok} из {total}", "Done: {ok} of {total}"),
    e!(
        "progress.done_with_errors_title",
        "Завершено с ошибками: успешно {ok} из {total}",
        "Finished with errors: {ok} of {total} succeeded"
    ),
    e!(
        "progress.cancelled_title",
        "Отменено: успешно {ok} из {total}",
        "Cancelled: {ok} of {total} succeeded"
    ),
    e!("progress.errors_section", "Ошибки", "Errors"),
    e!("progress.warnings_section", "Предупреждения", "Warnings"),
    e!("progress.confirm_close", "Конвертация ещё выполняется. Отменить её и закрыть окно?", "Conversion is still running. Cancel it and close the window?"),
    e!("progress.file_entry", "{name} — {reason}", "{name} — {reason}"),
    e!("progress.warning_entry", "{name}: {warning}", "{name}: {warning}"),
    // --- Warnings ----------------------------------------------------------
    e!(
        "warn.graphics_only",
        "Текстовых субтитров нет; графические субтитры пропущены ({n} {tracks_word}).",
        "No text subtitles; graphic subtitles skipped ({n} {tracks_word})."
    ),
    e!(
        "warn.graphics_skipped",
        "Графические субтитры пропущены ({n} {tracks_word}); OCR не выполняется.",
        "Graphic subtitles skipped ({n} {tracks_word}); OCR is not performed."
    ),
    e!(
        "warn.subs_extract_failed",
        "Не удалось извлечь текстовые субтитры (дорожка {n}); файл субтитров не создан.",
        "Could not extract text subtitles (track {n}); the subtitle file was not created."
    ),
    e!(
        "warn.subs_write_failed",
        "Не удалось записать файл субтитров; MP4 сохранён.",
        "Could not write the subtitle file; the MP4 was saved."
    ),
    e!(
        "warn.subs_empty",
        "Текстовые субтитры не содержат реплик; файл субтитров не создан.",
        "Text subtitles contain no cues; the subtitle file was not created."
    ),
    // --- Per-file failure reasons -----------------------------------------
    e!("reason.no_audio", "в файле нет аудиодорожки", "no audio track in file"),
    e!("reason.no_video", "в файле нет видеопотока", "no video stream in file"),
    e!("reason.unreadable", "файл повреждён или не читается", "file is corrupted or unreadable"),
    e!("reason.probe_failed", "не удалось прочитать файл", "could not read the file"),
    e!("reason.no_write", "нет прав на запись в папку", "cannot write to the folder"),
    e!("reason.no_space", "недостаточно места на диске", "not enough disk space"),
    e!(
        "reason.subtitle_codec_unsupported",
        "формат субтитров не поддерживается контейнером MKV",
        "subtitle format is not supported by the MKV container"
    ),
    e!("reason.ffmpeg_failed", "ошибка FFmpeg", "FFmpeg error"),
    e!("reason.io", "ошибка файловой системы", "file system error"),
    e!("reason.cancelled", "отменено", "cancelled"),
    // --- Pre-run errors ----------------------------------------------------
    e!(
        "err.engine",
        "Движок FFmpeg повреждён или неполон. Переустановите MediaConverter.",
        "The FFmpeg engine is corrupted or incomplete. Reinstall MediaConverter."
    ),
    e!("err.bad_args", "Некорректные аргументы: {detail}", "Invalid arguments: {detail}"),
    e!("err.no_files", "Не указаны файлы для конвертации.", "No files were specified for conversion."),
    e!("err.target_required", "Не указан целевой формат (--to).", "Target format (--to) is not specified."),
    e!("err.file_not_found", "Файл не найден: {path}", "File not found: {path}"),
    e!("err.not_a_file", "Это не файл: {path}", "Not a file: {path}"),
    e!("err.unreadable", "Файл недоступен для чтения: {path}", "File is not readable: {path}"),
    e!("err.unsupported_ext", "Неподдерживаемый тип файла: {name}", "Unsupported file type: {name}"),
    e!(
        "err.mixed_families",
        "Выбранные файлы относятся к разным семьям форматов. Выберите файлы одного типа (например, .jpg и .jpeg).",
        "The selected files belong to different format families. Select files of one family (for example, .jpg and .jpeg)."
    ),
    e!(
        "err.incompatible_target",
        "Формат {fmt} недопустим для файлов этого типа.",
        "The {fmt} format is not available for this file type."
    ),
    e!(
        "err.same_target",
        "Формат {fmt} совпадает с исходным форматом файлов.",
        "The {fmt} format matches the source format of the files."
    ),
    e!(
        "err.log_at",
        "Подробности в логе: {path}",
        "Details in the log: {path}"
    ),
    e!("err.unexpected", "Непредвиденная ошибка: {detail}", "Unexpected error: {detail}"),
    e!(
        "err.paths_file",
        "Не удалось прочитать список файлов: {path}",
        "Could not read the file list: {path}"
    ),
    e!(
        "err.unknown_target",
        "Неизвестный целевой формат: {fmt}",
        "Unknown target format: {fmt}"
    ),
    e!(
        "err.conflict_modes",
        "Укажите только один режим: --fast, --settings, --install, --uninstall или --repair.",
        "Specify only one mode: --fast, --settings, --install, --uninstall or --repair."
    ),
    e!(
        "err.to_requires_fast",
        "Аргумент --to допустим только вместе с --fast.",
        "--to is only allowed together with --fast."
    ),
    e!(
        "err.no_ui_requires_fast",
        "Аргумент --no-ui допустим только вместе с --fast.",
        "--no-ui is only allowed together with --fast."
    ),
    e!(
        "err.app_dir_requires_install",
        "Аргумент --app-dir допустим только вместе с --install.",
        "--app-dir is only allowed together with --install."
    ),
    e!(
        "err.files_not_allowed",
        "Служебные команды не принимают список файлов.",
        "Service commands do not accept a file list."
    ),
    e!(
        "err.cli_syntax",
        "Некорректные аргументы командной строки.",
        "Invalid command-line arguments."
    ),
    e!(
        "err.app_dir_missing",
        "Каталог установки не найден: {path}",
        "Installation directory not found: {path}"
    ),
    e!("err.title", "MediaConverter", "MediaConverter"),
    e!(
        "err.registry",
        "Не удалось обновить контекстное меню в реестре. Подробности в логе.",
        "Could not update the context menu in the registry. Details are in the log."
    ),
    e!(
        "err.service_fs",
        "Не удалось записать данные приложения. Подробности в логе.",
        "Could not write application data. Details are in the log."
    ),
    // --- No-argument launch / help ----------------------------------------
    e!(
        "info.no_args",
        "Выберите медиафайлы в Проводнике → «Конвертировать».\n\nДля работы из командной строки запустите MediaConverter.exe --help.",
        "Select media files in Explorer → Convert.\n\nFor command-line use run MediaConverter.exe --help."
    ),
    e!(
        "help.text",
        "MediaConverter — конвертация медиафайлов\n\nИспользование:\n  MediaConverter.exe --fast --to <формат> <файлы…>\n  MediaConverter.exe --settings <файлы…>\n  MediaConverter.exe --no-ui --fast --to <формат> <файлы…>\n  MediaConverter.exe --paths-file <файл> ...\n\nСлужебные команды:\n  --install [--app-dir <каталог>]   зарегистрировать меню и проверить движок\n  --uninstall                       удалить меню и данные проверки движка\n  --repair                          перерегистрировать меню и перепроверить движок\n  --version                         показать версию\n  --help, -h                        показать эту справку\n\nФорматы (--to): jpg, png, webp, bmp, mp4, mkv, webm, avi, gif, mp3, wav, flac, m4a, ogg",
        "MediaConverter — media file conversion\n\nUsage:\n  MediaConverter.exe --fast --to <format> <files…>\n  MediaConverter.exe --settings <files…>\n  MediaConverter.exe --no-ui --fast --to <format> <files…>\n  MediaConverter.exe --paths-file <file> ...\n\nMaintenance commands:\n  --install [--app-dir <dir>]   register the menu and verify the engine\n  --uninstall                   remove the menu and engine check data\n  --repair                      re-register the menu and re-verify the engine\n  --version                     show the version\n  --help, -h                    show this help\n\nFormats (--to): jpg, png, webp, bmp, mp4, mkv, webm, avi, gif, mp3, wav, flac, m4a, ogg"
    ),
    // --- Subtitles sidecar -------------------------------------------------
    e!("subs.header", "=== Дорожка {n}: {desc} ===", "=== Track {n}: {desc} ==="),
    e!("subs.header_nodesc", "=== [Дорожка {n}] ===", "=== [Track {n}] ==="),
];

/// All plural entries.
pub static PLURALS: &[PluralEntry] = &[
    p!("plural.files", "файл", "файла", "файлов", "file", "files"),
    p!("plural.tracks", "дорожка", "дорожки", "дорожек", "track", "tracks"),
];

fn plain_index() -> &'static std::collections::HashMap<&'static str, &'static Entry> {
    static INDEX: OnceLock<std::collections::HashMap<&'static str, &'static Entry>> = OnceLock::new();
    INDEX.get_or_init(|| CATALOG.iter().map(|e| (e.key, e)).collect())
}

fn plural_index() -> &'static std::collections::HashMap<&'static str, &'static PluralEntry> {
    static INDEX: OnceLock<std::collections::HashMap<&'static str, &'static PluralEntry>> = OnceLock::new();
    INDEX.get_or_init(|| PLURALS.iter().map(|e| (e.key, e)).collect())
}

/// All keys (plain + plural) for catalog consistency tests.
pub fn all_keys() -> Vec<&'static str> {
    let mut keys: Vec<&'static str> = CATALOG.iter().map(|e| e.key).collect();
    keys.extend(PLURALS.iter().map(|e| e.key));
    keys
}

/// Looks up a plain string. Missing keys fall back to English and log a warning.
pub fn tr(lang: Lang, key: &str) -> &'static str {
    if let Some(entry) = plain_index().get(key) {
        return match lang {
            Lang::Ru => entry.ru,
            Lang::En => entry.en,
        };
    }
    log::warn!("i18n: missing key '{key}'");
    if let Some(pl) = plural_index().get(key) {
        return match lang {
            Lang::Ru => pl.ru_many,
            Lang::En => pl.en_other,
        };
    }
    ""
}

/// Replaces `{name}` placeholders in a template.
pub fn fill(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for (name, value) in args {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

/// Localized lookup followed by placeholder substitution.
pub fn trf(lang: Lang, key: &str, args: &[(&str, &str)]) -> String {
    fill(tr(lang, key), args)
}

/// Russian plural category: 0 = one, 1 = few, 2 = many.
pub fn plural_index_ru(n: u64) -> usize {
    let n10 = n % 10;
    let n100 = n % 100;
    if n10 == 1 && n100 != 11 {
        0
    } else if (2..=4).contains(&n10) && !(12..=14).contains(&n100) {
        1
    } else {
        2
    }
}

/// English plural category: 0 = one, 1 = other.
pub fn plural_index_en(n: u64) -> usize {
    if n == 1 {
        0
    } else {
        1
    }
}

/// Picks the plural form of `key` for `n`.
pub fn tr_plural(lang: Lang, key: &str, n: u64) -> &'static str {
    if let Some(entry) = plural_index().get(key) {
        return match lang {
            Lang::Ru => match plural_index_ru(n) {
                0 => entry.ru_one,
                1 => entry.ru_few,
                _ => entry.ru_many,
            },
            Lang::En => match plural_index_en(n) {
                0 => entry.en_one,
                _ => entry.en_other,
            },
        };
    }
    log::warn!("i18n: missing plural key '{key}'");
    ""
}

/// Plural phrase with `{n}` substituted, e.g. `21 файл` / `2 files`.
pub fn plural_phrase(lang: Lang, key: &str, n: u64) -> String {
    fill(tr_plural(lang, key, n), &[("n", &n.to_string())])
}

/// Checks catalog invariants (used by tests).
pub fn catalog_problems() -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen = HashSet::new();
    for e in CATALOG {
        if !seen.insert(e.key) {
            problems.push(format!("duplicate key {}", e.key));
        }
        if e.ru.trim().is_empty() || e.en.trim().is_empty() {
            problems.push(format!("empty translation for {}", e.key));
        }
        // Placeholders must match between languages.
        let ph = |s: &str| -> Vec<String> {
            let mut v: Vec<String> = Vec::new();
            let mut rest = s;
            while let Some(start) = rest.find('{') {
                rest = &rest[start + 1..];
                if let Some(end) = rest.find('}') {
                    v.push(rest[..end].to_string());
                    rest = &rest[end + 1..];
                } else {
                    break;
                }
            }
            v.sort();
            v
        };
        if ph(e.ru) != ph(e.en) {
            problems.push(format!("placeholder mismatch for {}", e.key));
        }
    }
    for e in PLURALS {
        if !seen.insert(e.key) {
            problems.push(format!("duplicate key {}", e.key));
        }
        if [e.ru_one, e.ru_few, e.ru_many, e.en_one, e.en_other].iter().any(|s| s.trim().is_empty()) {
            problems.push(format!("empty plural translation for {}", e.key));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_consistent() {
        let problems = catalog_problems();
        assert!(problems.is_empty(), "catalog problems: {problems:?}");
    }

    #[test]
    fn russian_plural_rules() {
        let cases = [
            (0, 2), (1, 0), (2, 1), (3, 1), (4, 1), (5, 2), (10, 2), (11, 2), (12, 2), (13, 2), (14, 2),
            (15, 2), (20, 2), (21, 0), (22, 1), (24, 1), (25, 2), (31, 0), (101, 0), (102, 1), (111, 2),
            (112, 2), (121, 0), (1001, 0), (1011, 2),
        ];
        for (n, expected) in cases {
            assert_eq!(plural_index_ru(n), expected, "n={n}");
        }
    }

    #[test]
    fn english_plural_rules() {
        assert_eq!(plural_index_en(0), 1);
        assert_eq!(plural_index_en(1), 0);
        assert_eq!(plural_index_en(2), 1);
        assert_eq!(plural_index_en(21), 1);
    }

    #[test]
    fn plural_phrases() {
        assert_eq!(plural_phrase(Lang::Ru, "plural.files", 1), "файл");
        assert_eq!(plural_phrase(Lang::Ru, "plural.files", 2), "файла");
        assert_eq!(plural_phrase(Lang::Ru, "plural.files", 5), "файлов");
        assert_eq!(plural_phrase(Lang::Ru, "plural.files", 21), "файл");
        assert_eq!(plural_phrase(Lang::En, "plural.files", 1), "file");
        assert_eq!(plural_phrase(Lang::En, "plural.files", 2), "files");
    }

    #[test]
    fn templates_and_lookup() {
        assert_eq!(tr(Lang::Ru, "menu.convert"), "Конвертировать");
        assert_eq!(tr(Lang::En, "menu.convert"), "Convert");
        assert_eq!(
            trf(Lang::Ru, "err.incompatible_target", &[("fmt", "GIF")]),
            "Формат GIF недопустим для файлов этого типа."
        );
        assert_eq!(
            trf(Lang::En, "progress.done_title", &[("ok", "3"), ("total", "5")]),
            "Done: 3 of 5"
        );
        assert_eq!(tr_plural(Lang::Ru, "plural.tracks", 2), "дорожки");
        assert_eq!(tr_plural(Lang::En, "plural.tracks", 2), "tracks");
    }

    #[test]
    fn lang_detection() {
        assert_eq!(Lang::from_lang_id(0x0419), Lang::Ru);
        assert_eq!(Lang::from_lang_id(0x0409), Lang::En);
        assert_eq!(Lang::from_lang_id(0x0422), Lang::En);
        assert_eq!(Lang::from_code("RU"), Some(Lang::Ru));
        assert_eq!(Lang::from_code("en"), Some(Lang::En));
        assert_eq!(Lang::from_code("de"), None);
        assert_eq!(Lang::Ru.code(), "ru");
        assert_eq!(Lang::En.code(), "en");
    }

    #[test]
    fn every_key_resolves_in_both_languages() {
        for key in all_keys() {
            assert!(!tr(Lang::Ru, key).is_empty(), "ru missing for {key}");
            assert!(!tr(Lang::En, key).is_empty(), "en missing for {key}");
        }
    }
}
