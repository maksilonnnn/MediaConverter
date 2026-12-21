//! Command-line parsing and validation (spec §4.4).
//!
//! Parsing is done with clap (derive) using `OsString` values so UTF-16 paths are
//! preserved. All validation failures map to exit code 2 and a localized key.

use clap::Parser;
use mc_core::formats::TargetFormat;
use mc_core::i18n::{tr, trf, Lang};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Validated command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    Help,
    Version,
    NoArgs,
    Fast {
        target: TargetFormat,
        no_ui: bool,
        files: Vec<PathBuf>,
    },
    Settings {
        files: Vec<PathBuf>,
    },
    Install {
        app_dir: Option<PathBuf>,
    },
    Uninstall,
    Repair,
}

impl CliCommand {
    /// Whether this command runs the conversion pipeline without any UI.
    pub fn is_no_ui(&self) -> bool {
        matches!(self, CliCommand::Fast { no_ui: true, .. })
    }
}

/// Argument error (exit code 2) with a localized message key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError {
    pub key: &'static str,
    pub args: Vec<(&'static str, String)>,
    pub detail: Option<String>,
    /// Whether the raw command line contained `--no-ui` (suppresses message boxes).
    pub no_ui_hint: bool,
}

impl CliError {
    pub fn new(key: &'static str, no_ui_hint: bool) -> Self {
        Self {
            key,
            args: Vec::new(),
            detail: None,
            no_ui_hint,
        }
    }

    pub fn with_arg(key: &'static str, name: &'static str, value: impl Into<String>, no_ui_hint: bool) -> Self {
        Self {
            key,
            args: vec![(name, value.into())],
            detail: None,
            no_ui_hint,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn message(&self, lang: Lang) -> String {
        if self.args.is_empty() {
            tr(lang, self.key).to_string()
        } else {
            let args: Vec<(&str, &str)> = self
                .args
                .iter()
                .map(|(k, v)| (*k, v.as_str()))
                .collect();
            trf(lang, self.key, &args)
        }
    }
}

#[derive(Debug, clap::Parser)]
#[command(
    name = "MediaConverter",
    disable_help_flag = true,
    disable_version_flag = true,
    no_binary_name = true,
    allow_external_subcommands = false
)]
struct RawArgs {
    #[arg(long)]
    fast: bool,
    #[arg(long)]
    to: Option<OsString>,
    #[arg(long)]
    settings: bool,
    #[arg(long = "no-ui")]
    no_ui: bool,
    #[arg(long = "paths-file")]
    paths_file: Option<PathBuf>,
    #[arg(long)]
    install: bool,
    #[arg(long = "app-dir")]
    app_dir: Option<PathBuf>,
    #[arg(long)]
    uninstall: bool,
    #[arg(long)]
    repair: bool,
    #[arg(long)]
    version: bool,
    #[arg(short = 'h', long = "help")]
    help: bool,
    #[arg(value_name = "FILES")]
    files: Vec<PathBuf>,
}

fn paths_file_error(path: &Path, no_ui: bool, detail: Option<String>) -> CliError {
    let mut err = CliError::with_arg(
        "err.paths_file",
        "path",
        path.display().to_string(),
        no_ui,
    );
    err.detail = detail;
    err
}

fn read_paths_file(path: &Path, no_ui: bool) -> Result<Vec<PathBuf>, CliError> {
    let bytes = std::fs::read(path)
        .map_err(|e| paths_file_error(path, no_ui, Some(e.to_string())))?;
    let text = String::from_utf8(bytes)
        .map_err(|e| paths_file_error(path, no_ui, Some(e.to_string())))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        out.push(PathBuf::from(line));
    }
    // The list is consumed once: delete the temporary file after reading.
    if let Err(e) = std::fs::remove_file(path) {
        log::warn!("could not delete paths file {}: {e}", path.display());
    }
    Ok(out)
}

/// Parses command-line arguments (without the program name) into a validated command.
pub fn parse<I>(args: I) -> Result<CliCommand, CliError>
where
    I: IntoIterator<Item = OsString>,
{
    let args: Vec<OsString> = args.into_iter().collect();
    let no_ui_scan = args.iter().any(|a| a == "--no-ui");
    let raw = match RawArgs::try_parse_from(&args) {
        Ok(raw) => raw,
        Err(e) => {
            return Err(
                CliError::new("err.cli_syntax", no_ui_scan).with_detail(e.to_string())
            );
        }
    };
    let no_ui = raw.no_ui;

    // Help/version short-circuit like conventional CLI tools and never touch state.
    if raw.help {
        return Ok(CliCommand::Help);
    }
    if raw.version {
        return Ok(CliCommand::Version);
    }

    let mode_count = [raw.fast, raw.settings, raw.install, raw.uninstall, raw.repair]
        .iter()
        .filter(|b| **b)
        .count();
    if mode_count > 1 {
        return Err(CliError::new("err.conflict_modes", no_ui_scan));
    }
    if mode_count == 0 {
        if raw.to.is_some() {
            return Err(CliError::new("err.to_requires_fast", no_ui_scan));
        }
        if raw.no_ui {
            return Err(CliError::new("err.no_ui_requires_fast", no_ui_scan));
        }
        if raw.app_dir.is_some() {
            return Err(CliError::new("err.app_dir_requires_install", no_ui_scan));
        }
        if raw.files.is_empty() && raw.paths_file.is_none() {
            return Ok(CliCommand::NoArgs);
        }
        return Err(
            CliError::new("err.cli_syntax", no_ui_scan).with_detail("no mode selected")
        );
    }

    if raw.to.is_some() && !raw.fast {
        return Err(CliError::new("err.to_requires_fast", no_ui_scan));
    }
    if raw.no_ui && !raw.fast {
        return Err(CliError::new("err.no_ui_requires_fast", no_ui_scan));
    }
    if raw.app_dir.is_some() && !raw.install {
        return Err(CliError::new("err.app_dir_requires_install", no_ui_scan));
    }

    if raw.install || raw.uninstall || raw.repair {
        if !raw.files.is_empty() || raw.paths_file.is_some() {
            return Err(CliError::new("err.files_not_allowed", no_ui_scan));
        }
        if raw.install {
            return Ok(CliCommand::Install { app_dir: raw.app_dir });
        }
        if raw.uninstall {
            return Ok(CliCommand::Uninstall);
        }
        return Ok(CliCommand::Repair);
    }

    let mut files = raw.files;
    if let Some(pf) = &raw.paths_file {
        files.extend(read_paths_file(pf, no_ui)?);
    }

    if raw.fast {
        let Some(to) = raw.to else {
            return Err(CliError::new("err.target_required", no_ui));
        };
        let to_text = to.to_string_lossy().into_owned();
        let Some(target) = to.to_str().and_then(TargetFormat::parse_id) else {
            return Err(CliError::with_arg("err.unknown_target", "fmt", to_text, no_ui));
        };
        if files.is_empty() {
            return Err(CliError::new("err.no_files", no_ui));
        }
        return Ok(CliCommand::Fast {
            target,
            no_ui,
            files,
        });
    }

    // --settings
    if files.is_empty() {
        return Err(CliError::new("err.no_files", no_ui));
    }
    Ok(CliCommand::Settings { files })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    fn err_key(args: &[&str]) -> &'static str {
        parse(os(args)).unwrap_err().key
    }

    #[test]
    fn empty_is_no_args() {
        assert_eq!(parse(Vec::new()).unwrap(), CliCommand::NoArgs);
    }

    #[test]
    fn fast_parses_target_and_files() {
        let cmd = parse(os(&["--fast", "--to", "JPG", r"C:\a.png", r"C:\b.png"])).unwrap();
        assert_eq!(
            cmd,
            CliCommand::Fast {
                target: TargetFormat::Jpg,
                no_ui: false,
                files: vec![PathBuf::from(r"C:\a.png"), PathBuf::from(r"C:\b.png")],
            }
        );
    }

    #[test]
    fn fast_no_ui_and_all_canonical_targets() {
        for t in TargetFormat::ALL {
            let cmd = parse(os(&["--fast", "--no-ui", "--to", t.id(), "a.png"])).unwrap();
            assert!(matches!(cmd, CliCommand::Fast { target, no_ui: true, .. } if target == t));
        }
    }

    #[test]
    fn aliases_are_rejected_as_targets() {
        for bad in ["jpeg", "aac", "tif", "mpeg", "unknown"] {
            assert_eq!(err_key(&["--fast", "--to", bad, "a.png"]), "err.unknown_target");
        }
    }

    #[test]
    fn settings_parses_files() {
        assert_eq!(
            parse(os(&["--settings", "a.png", "b.png"])).unwrap(),
            CliCommand::Settings {
                files: vec![PathBuf::from("a.png"), PathBuf::from("b.png")]
            }
        );
    }

    #[test]
    fn service_commands() {
        assert_eq!(parse(os(&["--install"])).unwrap(), CliCommand::Install { app_dir: None });
        assert_eq!(
            parse(os(&["--install", "--app-dir", r"C:\Apps\MC"])).unwrap(),
            CliCommand::Install { app_dir: Some(PathBuf::from(r"C:\Apps\MC")) }
        );
        assert_eq!(parse(os(&["--uninstall"])).unwrap(), CliCommand::Uninstall);
        assert_eq!(parse(os(&["--repair"])).unwrap(), CliCommand::Repair);
        assert_eq!(parse(os(&["--version"])).unwrap(), CliCommand::Version);
        assert_eq!(parse(os(&["--help"])).unwrap(), CliCommand::Help);
        assert_eq!(parse(os(&["-h"])).unwrap(), CliCommand::Help);
    }

    #[test]
    fn conflicts_and_constraints() {
        assert_eq!(err_key(&["--fast", "--to", "jpg", "--settings", "a.png"]), "err.conflict_modes");
        assert_eq!(err_key(&["--fast", "--to", "jpg", "--uninstall"]), "err.conflict_modes");
        assert_eq!(err_key(&["--install", "--repair"]), "err.conflict_modes");
        assert_eq!(err_key(&["--settings", "--to", "jpg", "a.png"]), "err.to_requires_fast");
        assert_eq!(err_key(&["--settings", "--no-ui", "a.png"]), "err.no_ui_requires_fast");
        assert_eq!(err_key(&["--no-ui"]), "err.no_ui_requires_fast");
        assert_eq!(err_key(&["--repair", "--app-dir", "x"]), "err.app_dir_requires_install");
        assert_eq!(err_key(&["--uninstall", "--app-dir", "x"]), "err.app_dir_requires_install");
        assert_eq!(err_key(&["--fast", "--to", "jpg", "--settings", "--no-ui"]), "err.conflict_modes");
    }

    #[test]
    fn missing_values_files_and_targets() {
        assert_eq!(err_key(&["--fast", "a.png"]), "err.target_required");
        assert_eq!(err_key(&["--fast", "--to", "jpg"]), "err.no_files");
        assert_eq!(err_key(&["--settings"]), "err.no_files");
        assert_eq!(err_key(&["--fast", "--to"]), "err.cli_syntax");
        assert_eq!(err_key(&["--fast", "--to", "jpg", "--bogus", "a.png"]), "err.cli_syntax");
        assert_eq!(err_key(&["--install", "a.png"]), "err.files_not_allowed");
        assert_eq!(err_key(&["--uninstall", "a.png"]), "err.files_not_allowed");
        assert_eq!(err_key(&["--repair", "--paths-file", "x.txt"]), "err.files_not_allowed");
        assert_eq!(err_key(&["a.png"]), "err.cli_syntax");
    }

    #[test]
    fn no_ui_hint_is_set_on_errors_in_no_ui_mode() {
        let e = parse(os(&["--no-ui", "--fast", "--to", "jpg"])).unwrap_err();
        assert_eq!(e.key, "err.no_files");
        assert!(e.no_ui_hint);
        let e = parse(os(&["--no-ui", "--fast", "--to"])).unwrap_err();
        assert_eq!(e.key, "err.cli_syntax");
        assert!(e.no_ui_hint);
    }

    #[test]
    fn paths_file_with_bom_blank_lines_and_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let pf = dir.path().join("paths.txt");
        let mut content = Vec::from(&b"\xEF\xBB\xBF"[..]);
        content.extend_from_slice("C:\\a.png\r\n\r\n   \nC:\\b b.png\n".as_bytes());
        std::fs::write(&pf, content).unwrap();
        let cmd = parse(vec![
            OsString::from("--fast"),
            OsString::from("--to"),
            OsString::from("jpg"),
            OsString::from("--paths-file"),
            pf.clone().into_os_string(),
        ])
        .unwrap();
        assert_eq!(
            cmd,
            CliCommand::Fast {
                target: TargetFormat::Jpg,
                no_ui: false,
                files: vec![PathBuf::from(r"C:\a.png"), PathBuf::from(r"C:\b b.png")],
            }
        );
        assert!(!pf.exists(), "paths file must be deleted after reading");
    }

    #[test]
    fn paths_file_missing_is_syntax_error_and_no_ui_hint() {
        let dir = tempfile::tempdir().unwrap();
        let pf = dir.path().join("missing.txt");
        let e = parse(vec![
            OsString::from("--no-ui"),
            OsString::from("--fast"),
            OsString::from("--to"),
            OsString::from("jpg"),
            OsString::from("--paths-file"),
            pf.into_os_string(),
        ])
        .unwrap_err();
        assert_eq!(e.key, "err.paths_file");
        assert!(e.no_ui_hint);
    }

    #[test]
    fn error_messages_are_localized() {
        let e = CliError::with_arg("err.unknown_target", "fmt", "jpeg", false);
        assert!(e.message(Lang::Ru).contains("jpeg"));
        assert!(e.message(Lang::En).contains("Unknown target format"));
    }
}
