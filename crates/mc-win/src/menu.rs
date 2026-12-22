//! Explorer menu model built from the single format table in `mc-core`.
//!
//! The COM handler (Plan B) uses the same model: the root command title, the
//! list of format subcommands and the "With settings…" action.

use mc_core::formats::{
    ext_info, is_target_hidden, targets_for, visible_targets_for_ext, SourceType,
    TargetFormat, EXTENSIONS,
};
use mc_core::i18n::{tr, Lang};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Technical key of the "With settings…" subcommand (`zz_settings`).
pub const SETTINGS_KEY: &str = "zz_settings";
/// Maximum command line length (UTF-16 units) we pass directly to CreateProcessW.
/// Win32 allows 32767 including the terminating NUL; keep a safety margin and use
/// `--paths-file` above it.
pub const MAX_DIRECT_COMMAND_LINE: usize = 30_000;

/// Action performed by a menu item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuCommand {
    /// Quick conversion: `--fast --to <target> <files...>`.
    Fast(TargetFormat),
    /// Open settings dialog: `--settings <files...>`.
    Settings,
}

impl MenuCommand {
    /// Leading CLI arguments of the command (without files or `--paths-file`).
    pub fn base_args(self) -> Vec<OsString> {
        match self {
            MenuCommand::Fast(target) => vec![
                OsString::from("--fast"),
                OsString::from("--to"),
                OsString::from(target.id()),
            ],
            MenuCommand::Settings => vec![OsString::from("--settings")],
        }
    }

    /// User-visible verb for this command in the given interface language.
    pub fn verb(self, lang: Lang) -> String {
        match self {
            MenuCommand::Fast(target) => target.display_name().to_string(),
            MenuCommand::Settings => tr(lang, "menu.settings").to_string(),
        }
    }
}

/// One invokable menu entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    /// Technical registry key name: `NN_fmt_<id>` or `zz_settings`.
    pub technical_key: String,
    pub verb: String,
    pub command: MenuCommand,
    /// Whether a separator should precede this item (true for "With settings…").
    pub separator_before: bool,
}

/// Group of items shown under one optional section title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuSection {
    pub title: Option<String>,
    pub items: Vec<MenuItem>,
}

/// Complete cascaded menu model for a source extension (or alias family).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuSpec {
    pub ext: String,
    pub source_type: SourceType,
    pub family: String,
    pub title: String,
    pub sections: Vec<MenuSection>,
    pub exe_path: PathBuf,
}

/// Technical registry key for a canonical menu index (1-based within the source type).
pub fn format_key(menu_index: u8, target: TargetFormat) -> String {
    format!("{:02}_fmt_{}", menu_index, target.id())
}

impl MenuSpec {
    /// Builds the menu model for a single supported extension.
    /// Returns `None` for unsupported extensions.
    pub fn for_ext(ext: &str, lang: Lang, exe_path: &Path) -> Option<MenuSpec> {
        let info = ext_info(ext)?;
        let mut format_items = Vec::new();
        for (index, target) in visible_targets_for_ext(info.ext) {
            format_items.push(MenuItem {
                technical_key: format_key(index, target),
                verb: target.display_name().to_string(),
                command: MenuCommand::Fast(target),
                separator_before: false,
            });
        }
        let settings = MenuItem {
            technical_key: SETTINGS_KEY.to_string(),
            verb: tr(lang, "menu.settings").to_string(),
            command: MenuCommand::Settings,
            separator_before: true,
        };
        Some(MenuSpec {
            ext: info.ext.to_string(),
            source_type: info.source_type,
            family: info.family.to_string(),
            title: tr(lang, "menu.convert").to_string(),
            sections: vec![
                MenuSection { title: None, items: format_items },
                MenuSection { title: None, items: vec![settings] },
            ],
            exe_path: exe_path.to_path_buf(),
        })
    }

    /// Builds the menu model for an alias family using its first registered extension.
    /// All extensions in a multi-extension family share the same source type and hidden targets.
    pub fn for_family(family: &str, lang: Lang, exe_path: &Path) -> Option<MenuSpec> {
        let info = EXTENSIONS.iter().find(|e| e.family == family)?;
        let mut spec = MenuSpec::for_ext(info.ext, lang, exe_path)?;
        spec.ext = info.ext.to_string();
        Some(spec)
    }

    /// Flat list of all format items in display order.
    pub fn format_items(&self) -> impl Iterator<Item = &MenuItem> {
        self.sections
            .iter()
            .flat_map(|s| s.items.iter())
            .filter(|i| matches!(i.command, MenuCommand::Fast(_)))
    }

    /// The "With settings…" item.
    pub fn settings_item(&self) -> Option<&MenuItem> {
        self.sections
            .iter()
            .flat_map(|s| s.items.iter())
            .find(|i| i.command == MenuCommand::Settings)
    }
}

/// Result of validating that all selected files share one supported alias family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionInfo {
    pub family: &'static str,
    pub representative_ext: &'static str,
    pub source_type: SourceType,
}

/// Validates extensions of all selected files. Returns `None` when the selection is empty,
/// contains an unsupported extension, or mixes alias families.
pub fn selection_info_from_extensions<'a, I>(exts: I) -> Option<SelectionInfo>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut iter = exts.into_iter();
    let first = ext_info(iter.next()?)?;
    let info = SelectionInfo {
        family: first.family,
        representative_ext: first.ext,
        source_type: first.source_type,
    };
    for ext in iter {
        let next = ext_info(ext)?;
        if next.family != info.family {
            return None;
        }
    }
    Some(info)
}

/// Visible format targets for an alias family, in canonical menu order with 1-based
/// menu indexes (same as [`visible_targets_for_ext`] for any member of the family).
pub fn visible_targets_for_family(family: &str) -> Vec<(u8, TargetFormat)> {
    let Some(info) = EXTENSIONS.iter().find(|e| e.family == family) else {
        return Vec::new();
    };
    visible_targets_for_ext(info.ext)
}

/// Whether `target` is a visible/valid menu target for a selection in `family`.
pub fn target_allowed_for_family(family: &str, target: TargetFormat) -> bool {
    visible_targets_for_family(family).iter().any(|(_, t)| *t == target)
}

/// Whether `target` is a visible/valid menu target for the source extension `ext`.
pub fn target_allowed_for_ext(ext: &str, target: TargetFormat) -> bool {
    ext_info(ext)
        .map(|info| {
            targets_for(info.source_type).contains(&target) && !is_target_hidden(info.ext, target)
        })
        .unwrap_or(false)
}

/// Static-cascade command line (documented for Plan A compatibility and unit tests).
/// `files_token` is usually `%1`. Quotes the executable path.
pub fn static_command_line(exe_path: &Path, command: MenuCommand, files_token: &str) -> String {
    let exe = exe_path.display();
    match command {
        MenuCommand::Fast(target) => {
            format!("\"{exe}\" --fast --to {} \"{files_token}\"", target.id())
        }
        MenuCommand::Settings => format!("\"{exe}\" --settings \"{files_token}\""),
    }
}

/// CLI arguments passed to `MediaConverter.exe` for a menu command.
/// When `paths_file` is `Some`, the paths are passed through `--paths-file` instead of
/// positional arguments.
pub fn spawn_args(command: MenuCommand, paths: &[PathBuf], paths_file: Option<&Path>) -> Vec<OsString> {
    let mut args = command.base_args();
    match paths_file {
        Some(file) => {
            args.push(OsString::from("--paths-file"));
            args.push(file.as_os_str().to_os_string());
        }
        None => {
            args.extend(paths.iter().map(|p| p.as_os_str().to_os_string()));
        }
    }
    args
}

/// Whether launching `command` for `paths` requires `--paths-file` because the direct
/// command line would approach the Win32 32767-unit limit.
///
/// Paths containing CR/LF characters cannot be represented in the one-path-per-line
/// file format, so they are always passed directly (such names are pathological and
/// not valid for normal Windows media files in practice).
pub fn needs_paths_file(exe_path: &Path, command: MenuCommand, paths: &[PathBuf]) -> bool {
    if paths
        .iter()
        .any(|p| p.as_os_str().to_string_lossy().contains(['\r', '\n']))
    {
        return false;
    }
    let args = spawn_args(command, paths, None);
    let mut full: Vec<OsString> = Vec::with_capacity(args.len() + 1);
    full.push(exe_path.as_os_str().to_os_string());
    full.extend(args);
    // +1 for the terminating NUL that CreateProcessW adds.
    crate::process::command_line_units(&full) + 1 > MAX_DIRECT_COMMAND_LINE
}

/// All target-format subcommands exposed by the root COM handler, in canonical
/// `TargetFormat::ALL` order. Their `GetState` hides formats not applicable to the
/// current selection.
pub fn all_format_subcommands() -> Vec<MenuCommand> {
    TargetFormat::ALL.iter().map(|t| MenuCommand::Fast(*t)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_core::formats::{allowed_targets_for_ext, default_target_for_ext};
    use std::collections::HashSet;

    fn exe() -> PathBuf {
        PathBuf::from(r"C:\Users\user\AppData\Local\Programs\MediaConverter\MediaConverter.exe")
    }

    #[test]
    fn every_supported_extension_has_expected_menu() {
        assert_eq!(EXTENSIONS.len(), 39);
        let mut seen_families = HashSet::new();
        for info in EXTENSIONS {
            for lang in [Lang::Ru, Lang::En] {
                let spec = MenuSpec::for_ext(info.ext, lang, &exe()).expect("supported ext");
                assert_eq!(spec.title, tr(lang, "menu.convert"));
                assert_eq!(spec.source_type, info.source_type);
                assert_eq!(spec.family, info.family);
                assert_eq!(spec.exe_path, exe());
                let expected: Vec<TargetFormat> = allowed_targets_for_ext(info.ext);
                let actual: Vec<TargetFormat> = spec
                    .format_items()
                    .map(|i| match i.command {
                        MenuCommand::Fast(t) => t,
                        _ => unreachable!(),
                    })
                    .collect();
                assert_eq!(actual, expected, "ext {}", info.ext);
                assert!(!actual.contains(&TargetFormat::Jpg) || !is_target_hidden(info.ext, TargetFormat::Jpg));
                // Each format item carries its canonical key and verb.
                for item in spec.format_items() {
                    let MenuCommand::Fast(t) = item.command else { unreachable!() };
                    let idx = mc_core::formats::menu_index(info.source_type, t).unwrap();
                    assert_eq!(item.technical_key, format!("{:02}_fmt_{}", idx, t.id()));
                    assert_eq!(item.verb, t.display_name());
                    assert!(!item.separator_before);
                }
                // Settings is last, verbose, keyed zz_settings and preceded by a separator.
                let settings = spec.settings_item().unwrap();
                assert_eq!(settings.technical_key, "zz_settings");
                assert_eq!(settings.verb, tr(lang, "menu.settings"));
                assert!(settings.separator_before);
                let all: Vec<&MenuItem> = spec.sections.iter().flat_map(|s| s.items.iter()).collect();
                assert_eq!(all.last().unwrap().command, MenuCommand::Settings);
                assert!(!spec.format_items().any(|i| i.technical_key == SETTINGS_KEY));
            }
            seen_families.insert(info.family);
        }
        assert_eq!(seen_families.len(), 29); // 39 extensions, 10 multi-extension families
    }

    #[test]
    fn spec_examples_png_mp4_mp3() {
        let png = MenuSpec::for_ext("png", Lang::Ru, &exe()).unwrap();
        let keys: Vec<&str> = png.format_items().map(|i| i.technical_key.as_str()).collect();
        assert_eq!(keys, ["01_fmt_jpg", "03_fmt_webp", "04_fmt_bmp"]);
        let keys: Vec<&str> = png.format_items().map(|i| i.verb.as_str()).collect();
        assert_eq!(keys, ["JPG", "WEBP", "BMP"]);
        assert_eq!(png.settings_item().unwrap().verb, "С настройками…");

        let mp4 = MenuSpec::for_ext("mp4", Lang::Ru, &exe()).unwrap();
        let keys: Vec<&str> = mp4.format_items().map(|i| i.technical_key.as_str()).collect();
        assert_eq!(
            keys,
            ["02_fmt_mkv", "03_fmt_webm", "04_fmt_avi", "05_fmt_gif", "06_fmt_mp3"]
        );
        let mp4_en = MenuSpec::for_ext("mp4", Lang::En, &exe()).unwrap();
        assert_eq!(mp4_en.title, "Convert");
        assert_eq!(mp4_en.settings_item().unwrap().verb, "With settings…");

        let mp3 = MenuSpec::for_ext("mp3", Lang::Ru, &exe()).unwrap();
        let keys: Vec<&str> = mp3.format_items().map(|i| i.technical_key.as_str()).collect();
        assert_eq!(keys, ["02_fmt_wav", "03_fmt_flac", "04_fmt_m4a", "05_fmt_ogg"]);
        assert_eq!(mp3.format_items().map(|i| i.verb.as_str()).collect::<Vec<_>>(), ["WAV", "FLAC", "M4A (AAC)", "OGG (Vorbis)"]);
    }

    #[test]
    fn alias_hiding_rules() {
        for ext in ["jpg", "jpeg", "jfif"] {
            assert!(!allowed_targets_for_ext(ext).contains(&TargetFormat::Jpg), "{ext}");
        }
        assert!(allowed_targets_for_ext("png").contains(&TargetFormat::Jpg));
        for ext in ["mp4", "m4v"] {
            assert!(!allowed_targets_for_ext(ext).contains(&TargetFormat::Mp4), "{ext}");
        }
        assert!(allowed_targets_for_ext("mov").contains(&TargetFormat::Mp4));
        assert!(!allowed_targets_for_ext("mkv").contains(&TargetFormat::Mkv));
        for ext in ["ogg", "oga"] {
            assert!(!allowed_targets_for_ext(ext).contains(&TargetFormat::Ogg), "{ext}");
        }
        assert!(allowed_targets_for_ext("opus").contains(&TargetFormat::Ogg));
        for ext in ["m4a", "aac"] {
            assert!(!allowed_targets_for_ext(ext).contains(&TargetFormat::M4a), "{ext}");
        }
        for ext in ["tif", "tiff", "mov", "gif", "opus", "webm", "avi", "flac", "wav"] {
            assert!(!allowed_targets_for_ext(ext).is_empty(), "{ext}");
        }
        // Images are never offered video/audio targets.
        for t in mc_core::formats::targets_for(SourceType::Image) {
            assert!(t.is_image());
        }
        assert!(default_target_for_ext("png") == Some(TargetFormat::Jpg));
        assert!(default_target_for_ext("jpg") == Some(TargetFormat::Png));
        assert!(default_target_for_ext("mp4") == Some(TargetFormat::Mkv));
        assert!(default_target_for_ext("mp3") == Some(TargetFormat::Wav));
        assert!(default_target_for_ext("txt").is_none());
    }

    #[test]
    fn family_menus_match_members() {
        for (family, exts) in mc_core::formats::MULTI_EXT_FAMILIES {
            let spec = MenuSpec::for_family(family, Lang::Ru, &exe()).unwrap();
            for ext in exts.iter() {
                let member = MenuSpec::for_ext(ext, Lang::Ru, &exe()).unwrap();
                assert_eq!(spec.format_items().collect::<Vec<_>>(), member.format_items().collect::<Vec<_>>(), "family {family} ext {ext}");
            }
            let targets = visible_targets_for_family(family);
            assert!(!targets.is_empty());
            for (idx, t) in &targets {
                assert_eq!(*idx, mc_core::formats::menu_index(spec.source_type, *t).unwrap());
            }
        }
        assert!(MenuSpec::for_family("nope", Lang::Ru, &exe()).is_none());
    }

    #[test]
    fn selection_family_rules() {
        let ok = |exts: &[&str]| selection_info_from_extensions(exts.iter().copied());
        assert_eq!(ok(&["jpg"]).unwrap().family, "JPG");
        assert_eq!(ok(&["jpg", "jpeg", "jfif"]).unwrap().family, "JPG");
        assert_eq!(ok(&["JPG", "Jpeg"]).unwrap().family, "JPG");
        assert_eq!(ok(&["mp4", "m4v"]).unwrap().family, "MP4");
        assert_eq!(ok(&["m4a", "aac"]).unwrap().family, "M4A");
        assert_eq!(ok(&["ogg", "oga"]).unwrap().family, "OGG");
        assert_eq!(ok(&["tif", "tiff"]).unwrap().family, "TIFF");
        assert_eq!(ok(&["mpg", "mpeg"]).unwrap().family, "MPEG-PS");
        assert_eq!(ok(&["ts", "mts", "m2ts"]).unwrap().family, "MPEG-TS");
        assert_eq!(ok(&["aif", "aiff"]).unwrap().family, "AIFF");
        // Single-family groups with only one extension still work.
        assert_eq!(ok(&["png", "png"]).unwrap().family, "PNG");
        assert_eq!(ok(&["opus"]).unwrap().family, "OPUS");
        // Different families or unsupported extensions hide the menu.
        assert!(ok(&["jpg", "png"]).is_none());
        assert!(ok(&["mp4", "mkv"]).is_none());
        assert!(ok(&["ogg", "opus"]).is_none());
        assert!(ok(&["mov", "mp4"]).is_none());
        assert!(ok(&["mp3", "flac"]).is_none());
        assert!(ok(&["png", "txt"]).is_none());
        assert!(ok(&["mp4", "exe"]).is_none());
        assert!(ok(&["jpg", "jpeg", "png"]).is_none());
        assert!(ok(&[]).is_none());
        assert!(ok(&["txt"]).is_none());
        // Family-specific hidden target (including multi-extension families).
        for family in ["JPG", "MP4", "M4A", "OGG"] {
            let hidden = match family {
                "JPG" => TargetFormat::Jpg,
                "MP4" => TargetFormat::Mp4,
                "M4A" => TargetFormat::M4a,
                "OGG" => TargetFormat::Ogg,
                _ => unreachable!(),
            };
            assert!(!target_allowed_for_family(family, hidden), "{family}");
        }
        assert!(target_allowed_for_family("MP4", TargetFormat::Mkv));
        assert!(target_allowed_for_family("PNG", TargetFormat::Jpg));
        assert!(target_allowed_for_family("TIFF", TargetFormat::Jpg));
        // Video targets are not valid for images / audio.
        assert!(!target_allowed_for_family("PNG", TargetFormat::Mp4));
        assert!(!target_allowed_for_family("MP3", TargetFormat::Mp4));
        assert!(!target_allowed_for_family("PNG", TargetFormat::Mp3));
        assert!(target_allowed_for_family("MP4", TargetFormat::Mp3));
        assert!(target_allowed_for_ext("jpeg", TargetFormat::Webp));
        assert!(!target_allowed_for_ext("jpeg", TargetFormat::Jpg));
        assert!(!target_allowed_for_ext("nope", TargetFormat::Jpg));
    }

    #[test]
    fn static_command_lines_match_spec() {
        let exe = PathBuf::from(r"C:\Users\user\AppData\Local\Programs\MediaConverter\MediaConverter.exe");
        assert_eq!(
            static_command_line(&exe, MenuCommand::Fast(TargetFormat::Jpg), "%1"),
            "\"C:\\Users\\user\\AppData\\Local\\Programs\\MediaConverter\\MediaConverter.exe\" --fast --to jpg \"%1\""
        );
        assert_eq!(
            static_command_line(&exe, MenuCommand::Settings, "%1"),
            "\"C:\\Users\\user\\AppData\\Local\\Programs\\MediaConverter\\MediaConverter.exe\" --settings \"%1\""
        );
        assert_eq!(
            static_command_line(&exe, MenuCommand::Fast(TargetFormat::M4a), "%1"),
            "\"C:\\Users\\user\\AppData\\Local\\Programs\\MediaConverter\\MediaConverter.exe\" --fast --to m4a \"%1\""
        );
    }

    #[test]
    fn spawn_args_direct_and_paths_file() {
        let files = vec![PathBuf::from(r"C:\a\one.png"), PathBuf::from(r"C:\a\two words.png")];
        let args = spawn_args(MenuCommand::Fast(TargetFormat::Jpg), &files, None);
        assert_eq!(
            args,
            vec![
                OsString::from("--fast"),
                OsString::from("--to"),
                OsString::from("jpg"),
                OsString::from(r"C:\a\one.png"),
                OsString::from(r"C:\a\two words.png"),
            ]
        );
        let pf = PathBuf::from(r"C:\Temp\mc-paths-1.txt");
        let args = spawn_args(MenuCommand::Settings, &files, Some(&pf));
        assert_eq!(
            args,
            vec![
                OsString::from("--settings"),
                OsString::from("--paths-file"),
                OsString::from(r"C:\Temp\mc-paths-1.txt"),
            ]
        );
        assert_eq!(
            MenuCommand::Fast(TargetFormat::Webm).base_args(),
            vec![OsString::from("--fast"), OsString::from("--to"), OsString::from("webm")]
        );
        assert_eq!(MenuCommand::Settings.base_args(), vec![OsString::from("--settings")]);
    }

    #[test]
    fn paths_file_threshold() {
        let exe = exe();
        let one = vec![PathBuf::from(r"C:\a\one.png")];
        assert!(!needs_paths_file(&exe, MenuCommand::Fast(TargetFormat::Jpg), &one));
        let mut many = Vec::new();
        for i in 0..400 {
            many.push(PathBuf::from(format!(
                r"C:\Users\user\Videos\long folder name\clip number {i:04} with a fairly long descriptive name.mp4"
            )));
        }
        assert!(needs_paths_file(&exe, MenuCommand::Fast(TargetFormat::Mkv), &many));
        assert!(!needs_paths_file(&exe, MenuCommand::Fast(TargetFormat::Jpg), &[PathBuf::from("C:\\odd\nname.png")]));
    }

    #[test]
    fn all_format_subcommands_cover_every_target_once() {
        let cmds = all_format_subcommands();
        let targets: Vec<TargetFormat> = cmds
            .iter()
            .map(|c| match c {
                MenuCommand::Fast(t) => *t,
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(targets, TargetFormat::ALL.to_vec());
        assert_eq!(targets.len(), 14);
    }

    #[test]
    fn ext_info_lookup_is_case_insensitive_and_complete() {
        for info in EXTENSIONS {
            for variant in [
                info.ext.to_string(),
                info.ext.to_ascii_uppercase(),
                format!(".{}", info.ext),
                format!(".{}", info.ext.to_ascii_uppercase()),
            ] {
                let found = ext_info(&variant).unwrap_or_else(|| panic!("lookup failed: {variant}"));
                assert_eq!(found.ext, info.ext, "lookup {variant}");
                assert_eq!(found.source_type, info.source_type, "lookup {variant}");
                assert_eq!(found.family, info.family, "lookup {variant}");
            }
            assert_eq!(mc_core::formats::source_family(info.ext), Some(info.family));
        }
        for unknown in ["", ".", "txt", "exe", "heic", "avif", "a\\b"] {
            assert!(ext_info(unknown).is_none(), "unexpectedly accepted {unknown:?}");
        }
    }
}
