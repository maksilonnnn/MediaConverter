//! Declarative table of supported extensions, source types, alias families and target formats.
//!
//! This is the single source of truth shared by the Explorer menu, CLI validation and planner.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Classified source type of an input file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SourceType {
    Image,
    Video,
    Audio,
}

impl SourceType {
    /// Key for the localized type name (`type.image`, `type.video`, `type.audio`).
    pub fn i18n_key(self) -> &'static str {
        match self {
            SourceType::Image => "type.image",
            SourceType::Video => "type.video",
            SourceType::Audio => "type.audio",
        }
    }
}

/// Extension entry: lower-case extension (without dot), its source type and alias family id.
#[derive(Debug, Clone, Copy)]
pub struct ExtInfo {
    pub ext: &'static str,
    pub source_type: SourceType,
    pub family: &'static str,
}

/// All supported extensions (39 total: 11 image, 15 video, 13 audio).
pub static EXTENSIONS: &[ExtInfo] = &[
    // Images
    ExtInfo { ext: "jpg", source_type: SourceType::Image, family: "JPG" },
    ExtInfo { ext: "jpeg", source_type: SourceType::Image, family: "JPG" },
    ExtInfo { ext: "jfif", source_type: SourceType::Image, family: "JPG" },
    ExtInfo { ext: "png", source_type: SourceType::Image, family: "PNG" },
    ExtInfo { ext: "webp", source_type: SourceType::Image, family: "WEBP" },
    ExtInfo { ext: "bmp", source_type: SourceType::Image, family: "BMP" },
    ExtInfo { ext: "gif", source_type: SourceType::Image, family: "GIF" },
    ExtInfo { ext: "tif", source_type: SourceType::Image, family: "TIFF" },
    ExtInfo { ext: "tiff", source_type: SourceType::Image, family: "TIFF" },
    ExtInfo { ext: "tga", source_type: SourceType::Image, family: "TGA" },
    ExtInfo { ext: "ico", source_type: SourceType::Image, family: "ICO" },
    // Video
    ExtInfo { ext: "mp4", source_type: SourceType::Video, family: "MP4" },
    ExtInfo { ext: "m4v", source_type: SourceType::Video, family: "MP4" },
    ExtInfo { ext: "mov", source_type: SourceType::Video, family: "MOV" },
    ExtInfo { ext: "mkv", source_type: SourceType::Video, family: "MKV" },
    ExtInfo { ext: "webm", source_type: SourceType::Video, family: "WEBM" },
    ExtInfo { ext: "avi", source_type: SourceType::Video, family: "AVI" },
    ExtInfo { ext: "wmv", source_type: SourceType::Video, family: "WMV" },
    ExtInfo { ext: "flv", source_type: SourceType::Video, family: "FLV" },
    ExtInfo { ext: "mpg", source_type: SourceType::Video, family: "MPEG-PS" },
    ExtInfo { ext: "mpeg", source_type: SourceType::Video, family: "MPEG-PS" },
    ExtInfo { ext: "ts", source_type: SourceType::Video, family: "MPEG-TS" },
    ExtInfo { ext: "mts", source_type: SourceType::Video, family: "MPEG-TS" },
    ExtInfo { ext: "m2ts", source_type: SourceType::Video, family: "MPEG-TS" },
    ExtInfo { ext: "3gp", source_type: SourceType::Video, family: "3GP" },
    ExtInfo { ext: "ogv", source_type: SourceType::Video, family: "OGV" },
    // Audio
    ExtInfo { ext: "mp3", source_type: SourceType::Audio, family: "MP3" },
    ExtInfo { ext: "wav", source_type: SourceType::Audio, family: "WAV" },
    ExtInfo { ext: "flac", source_type: SourceType::Audio, family: "FLAC" },
    ExtInfo { ext: "m4a", source_type: SourceType::Audio, family: "M4A" },
    ExtInfo { ext: "aac", source_type: SourceType::Audio, family: "M4A" },
    ExtInfo { ext: "ogg", source_type: SourceType::Audio, family: "OGG" },
    ExtInfo { ext: "oga", source_type: SourceType::Audio, family: "OGG" },
    ExtInfo { ext: "opus", source_type: SourceType::Audio, family: "OPUS" },
    ExtInfo { ext: "wma", source_type: SourceType::Audio, family: "WMA" },
    ExtInfo { ext: "aiff", source_type: SourceType::Audio, family: "AIFF" },
    ExtInfo { ext: "aif", source_type: SourceType::Audio, family: "AIFF" },
    ExtInfo { ext: "mka", source_type: SourceType::Audio, family: "MKA" },
    ExtInfo { ext: "ac3", source_type: SourceType::Audio, family: "AC3" },
];

/// Alias families with more than one extension.
pub static MULTI_EXT_FAMILIES: &[(&str, &[&str])] = &[
    ("JPG", &["jpg", "jpeg", "jfif"]),
    ("TIFF", &["tif", "tiff"]),
    ("MP4", &["mp4", "m4v"]),
    ("MPEG-PS", &["mpg", "mpeg"]),
    ("MPEG-TS", &["ts", "mts", "m2ts"]),
    ("M4A", &["m4a", "aac"]),
    ("OGG", &["ogg", "oga"]),
    ("AIFF", &["aif", "aiff"]),
];

/// Normalizes an extension: trims whitespace, strips a leading dot and lowercases ASCII.
pub fn normalize_ext(ext: &str) -> String {
    ext.trim().trim_start_matches('.').to_ascii_lowercase()
}

/// Extracts the normalized extension of a path, if any.
pub fn ext_from_path(path: &Path) -> Option<String> {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .filter(|e| !e.is_empty())
}

/// Looks up a supported extension (case-insensitive, with or without leading dot).
pub fn ext_info(ext: &str) -> Option<&'static ExtInfo> {
    let norm = normalize_ext(ext);
    EXTENSIONS.iter().find(|e| e.ext == norm)
}

/// Classifies a path by its extension.
pub fn classify_path(path: &Path) -> Option<&'static ExtInfo> {
    ext_from_path(path).and_then(|e| ext_info(&e))
}

/// Returns the alias family id for an extension, or `None` when unsupported.
pub fn source_family(ext: &str) -> Option<&'static str> {
    ext_info(ext).map(|e| e.family)
}

/// Returns the alias family id for a path, or `None` when unsupported.
pub fn source_family_of_path(path: &Path) -> Option<&'static str> {
    classify_path(path).map(|e| e.family)
}

/// Target (output) formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TargetFormat {
    Jpg,
    Png,
    Webp,
    Bmp,
    Mp4,
    Mkv,
    Webm,
    Avi,
    Gif,
    Mp3,
    Wav,
    Flac,
    M4a,
    Ogg,
}

impl TargetFormat {
    pub const ALL: [TargetFormat; 14] = [
        TargetFormat::Jpg,
        TargetFormat::Png,
        TargetFormat::Webp,
        TargetFormat::Bmp,
        TargetFormat::Mp4,
        TargetFormat::Mkv,
        TargetFormat::Webm,
        TargetFormat::Avi,
        TargetFormat::Gif,
        TargetFormat::Mp3,
        TargetFormat::Wav,
        TargetFormat::Flac,
        TargetFormat::M4a,
        TargetFormat::Ogg,
    ];

    /// Canonical identifier used by `--to` and output extensions.
    pub fn id(self) -> &'static str {
        match self {
            TargetFormat::Jpg => "jpg",
            TargetFormat::Png => "png",
            TargetFormat::Webp => "webp",
            TargetFormat::Bmp => "bmp",
            TargetFormat::Mp4 => "mp4",
            TargetFormat::Mkv => "mkv",
            TargetFormat::Webm => "webm",
            TargetFormat::Avi => "avi",
            TargetFormat::Gif => "gif",
            TargetFormat::Mp3 => "mp3",
            TargetFormat::Wav => "wav",
            TargetFormat::Flac => "flac",
            TargetFormat::M4a => "m4a",
            TargetFormat::Ogg => "ogg",
        }
    }

    pub fn extension(self) -> &'static str {
        self.id()
    }

    /// Display name used in menus and the settings dialog (never localized).
    pub fn display_name(self) -> &'static str {
        match self {
            TargetFormat::Jpg => "JPG",
            TargetFormat::Png => "PNG",
            TargetFormat::Webp => "WEBP",
            TargetFormat::Bmp => "BMP",
            TargetFormat::Mp4 => "MP4",
            TargetFormat::Mkv => "MKV",
            TargetFormat::Webm => "WEBM",
            TargetFormat::Avi => "AVI",
            TargetFormat::Gif => "GIF",
            TargetFormat::Mp3 => "MP3",
            TargetFormat::Wav => "WAV",
            TargetFormat::Flac => "FLAC",
            TargetFormat::M4a => "M4A (AAC)",
            TargetFormat::Ogg => "OGG (Vorbis)",
        }
    }

    /// Parses a canonical target id (ASCII case-insensitive); aliases are rejected.
    pub fn parse_id(s: &str) -> Option<TargetFormat> {
        let lower = s.to_ascii_lowercase();
        TargetFormat::ALL.iter().copied().find(|t| t.id() == lower)
    }

    pub fn is_image(self) -> bool {
        matches!(self, TargetFormat::Jpg | TargetFormat::Png | TargetFormat::Webp | TargetFormat::Bmp)
    }

    /// Video container targets (MP4, MKV, WEBM, AVI) that carry video + audio.
    pub fn is_video_container(self) -> bool {
        matches!(self, TargetFormat::Mp4 | TargetFormat::Mkv | TargetFormat::Webm | TargetFormat::Avi)
    }

    pub fn is_video(self) -> bool {
        self.is_video_container() || self == TargetFormat::Gif
    }

    /// Audio-only output formats (one output file per selected audio track).
    pub fn is_audio(self) -> bool {
        matches!(self, TargetFormat::Mp3 | TargetFormat::Wav | TargetFormat::Flac | TargetFormat::M4a | TargetFormat::Ogg)
    }
}

/// Target formats available for a source type, in the canonical order of §2.1.
pub fn targets_for(source_type: SourceType) -> &'static [TargetFormat] {
    match source_type {
        SourceType::Image => &[TargetFormat::Jpg, TargetFormat::Png, TargetFormat::Webp, TargetFormat::Bmp],
        SourceType::Video => &[
            TargetFormat::Mp4,
            TargetFormat::Mkv,
            TargetFormat::Webm,
            TargetFormat::Avi,
            TargetFormat::Gif,
            TargetFormat::Mp3,
        ],
        SourceType::Audio => &[
            TargetFormat::Mp3,
            TargetFormat::Wav,
            TargetFormat::Flac,
            TargetFormat::M4a,
            TargetFormat::Ogg,
        ],
    }
}

/// A target format is compatible with a source type when it is listed for that type.
pub fn is_compatible(source_type: SourceType, target: TargetFormat) -> bool {
    targets_for(source_type).contains(&target)
}

/// 1-based position of a target within the canonical menu order of its source type.
pub fn menu_index(source_type: SourceType, target: TargetFormat) -> Option<u8> {
    targets_for(source_type)
        .iter()
        .position(|t| *t == target)
        .map(|i| (i + 1) as u8)
}

/// Whether the menu item for `target` is hidden for files with extension `ext`
/// (target matches the source extension or its alias family, §3.1).
pub fn is_target_hidden(ext: &str, target: TargetFormat) -> bool {
    let norm = normalize_ext(ext);
    match target {
        TargetFormat::Jpg => matches!(norm.as_str(), "jpg" | "jpeg" | "jfif"),
        TargetFormat::Png => norm == "png",
        TargetFormat::Webp => norm == "webp",
        TargetFormat::Bmp => norm == "bmp",
        TargetFormat::Mp4 => matches!(norm.as_str(), "mp4" | "m4v"),
        TargetFormat::Mkv => norm == "mkv",
        TargetFormat::Webm => norm == "webm",
        TargetFormat::Avi => norm == "avi",
        TargetFormat::Gif => false,
        TargetFormat::Mp3 => norm == "mp3",
        TargetFormat::Wav => norm == "wav",
        TargetFormat::Flac => norm == "flac",
        TargetFormat::M4a => matches!(norm.as_str(), "m4a" | "aac"),
        TargetFormat::Ogg => matches!(norm.as_str(), "ogg" | "oga"),
    }
}

/// Whether `target` coincides with the source extension family for a batch extension `ext`.
/// Equivalent to `is_target_hidden(ext, target)`.
pub fn target_matches_source(ext: &str, target: TargetFormat) -> bool {
    is_target_hidden(ext, target)
}

/// Visible menu targets for an extension in canonical order (with 1-based menu index).
pub fn visible_targets_for_ext(ext: &str) -> Vec<(u8, TargetFormat)> {
    let Some(info) = ext_info(ext) else { return Vec::new() };
    targets_for(info.source_type)
        .iter()
        .enumerate()
        .filter(|(_, t)| !is_target_hidden(&info.ext, **t))
        .map(|(i, t)| ((i + 1) as u8, *t))
        .collect()
}

/// All allowed target formats for an extension in the dialog (compatible, not hidden).
pub fn allowed_targets_for_ext(ext: &str) -> Vec<TargetFormat> {
    visible_targets_for_ext(ext).into_iter().map(|(_, t)| t).collect()
}

/// Default target shown first in the settings dialog: the first available (not hidden)
/// target in canonical order for the source type of the extension.
pub fn default_target_for_ext(ext: &str) -> Option<TargetFormat> {
    allowed_targets_for_ext(ext).into_iter().next()
}

/// Quality level (§3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Quality {
    Low,
    Medium,
    High,
}

impl Default for Quality {
    fn default() -> Self {
        Quality::Medium
    }
}

impl Quality {
    /// Localization key for the quality level name.
    pub fn i18n_key(self) -> &'static str {
        match self {
            Quality::Low => "quality.low",
            Quality::Medium => "quality.medium",
            Quality::High => "quality.high",
        }
    }
}

/// Resolution limit for video container targets (§2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ResolutionLimit {
    Original,
    P1080,
    P720,
    P480,
}

impl Default for ResolutionLimit {
    fn default() -> Self {
        ResolutionLimit::Original
    }
}

impl ResolutionLimit {
    pub const ALL: [ResolutionLimit; 4] = [
        ResolutionLimit::Original,
        ResolutionLimit::P1080,
        ResolutionLimit::P720,
        ResolutionLimit::P480,
    ];

    /// Frame bounds (width × height) or `None` for the original resolution.
    pub fn frame(self) -> Option<(u32, u32)> {
        match self {
            ResolutionLimit::Original => None,
            ResolutionLimit::P1080 => Some((1920, 1080)),
            ResolutionLimit::P720 => Some((1280, 720)),
            ResolutionLimit::P480 => Some((854, 480)),
        }
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            ResolutionLimit::Original => "resolution.original",
            ResolutionLimit::P1080 => "resolution.1080p",
            ResolutionLimit::P720 => "resolution.720p",
            ResolutionLimit::P480 => "resolution.480p",
        }
    }
}

pub const GIF_WIDTH_MIN: u32 = 160;
pub const GIF_WIDTH_MAX: u32 = 1280;
pub const GIF_FPS_MIN: u32 = 5;
pub const GIF_FPS_MAX: u32 = 30;

/// Default GIF width/fps for a quality level (§3.3).
pub fn gif_defaults(quality: Quality) -> (u32, u32) {
    match quality {
        Quality::Low => (360, 10),
        Quality::Medium => (480, 15),
        Quality::High => (640, 20),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn extension_counts_match_spec() {
        let images = EXTENSIONS.iter().filter(|e| e.source_type == SourceType::Image).count();
        let videos = EXTENSIONS.iter().filter(|e| e.source_type == SourceType::Video).count();
        let audios = EXTENSIONS.iter().filter(|e| e.source_type == SourceType::Audio).count();
        assert_eq!((images, videos, audios), (11, 15, 13));
        assert_eq!(EXTENSIONS.len(), 39);
        let unique: HashSet<&str> = EXTENSIONS.iter().map(|e| e.ext).collect();
        assert_eq!(unique.len(), 39);
    }

    #[test]
    fn families_match_spec() {
        for (fam, exts) in MULTI_EXT_FAMILIES {
            for e in *exts {
                assert_eq!(source_family(e), Some(*fam), "family of {e}");
                assert_eq!(source_family_of_path(Path::new(&format!("a.{e}"))), Some(*fam));
            }
        }
        // Singletons are their own family (family identifiers are upper-case).
        for ext in ["png", "webp", "gif", "mov", "mkv", "opus", "mka", "tga"] {
            assert_eq!(source_family(ext), Some(ext.to_ascii_uppercase().as_str()));
        }
        assert_eq!(source_family("exe"), None);
        assert_eq!(source_family("heic"), None);
    }

    #[test]
    fn family_never_spans_source_types() {
        for info in EXTENSIONS {
            for other in EXTENSIONS.iter().filter(|o| o.family == info.family) {
                assert_eq!(info.source_type, other.source_type, "family {} mixes types", info.family);
            }
        }
    }

    #[test]
    fn target_lists_and_ids() {
        assert_eq!(targets_for(SourceType::Image).len(), 4);
        assert_eq!(targets_for(SourceType::Video).len(), 6);
        assert_eq!(targets_for(SourceType::Audio).len(), 5);
        for t in TargetFormat::ALL {
            assert_eq!(TargetFormat::parse_id(t.id()), Some(t));
            assert_eq!(TargetFormat::parse_id(&t.id().to_ascii_uppercase()), Some(t));
        }
        assert_eq!(TargetFormat::parse_id("jpeg"), None);
        assert_eq!(TargetFormat::parse_id("aac"), None);
        assert_eq!(TargetFormat::M4a.display_name(), "M4A (AAC)");
        assert_eq!(TargetFormat::Ogg.display_name(), "OGG (Vorbis)");
        assert_eq!(TargetFormat::Mp4.display_name(), "MP4");
    }

    #[test]
    fn hidden_targets_match_spec() {
        let hidden = |ext: &str| -> Vec<&'static str> {
            TargetFormat::ALL
                .iter()
                .filter(|t| is_target_hidden(ext, **t))
                .map(|t| t.id())
                .collect()
        };
        assert_eq!(hidden("jpg"), vec!["jpg"]);
        assert_eq!(hidden("jpeg"), vec!["jpg"]);
        assert_eq!(hidden("jfif"), vec!["jpg"]);
        assert_eq!(hidden("jpg"), hidden("jpeg"));
        assert_eq!(hidden("m4a"), vec!["m4a"]);
        assert_eq!(hidden("aac"), vec!["m4a"]);
        assert_eq!(hidden("ogg"), vec!["ogg"]);
        assert_eq!(hidden("oga"), vec!["ogg"]);
        assert_eq!(hidden("opus"), Vec::<&str>::new());
        assert_eq!(hidden("mov"), Vec::<&str>::new());
        assert_eq!(hidden("mp4"), vec!["mp4"]);
        assert_eq!(hidden("m4v"), vec!["mp4"]);
        assert_eq!(hidden("tif"), Vec::<&str>::new());
        assert_eq!(hidden("gif"), Vec::<&str>::new());
        assert_eq!(hidden("exe"), Vec::<&str>::new());
    }

    #[test]
    fn visible_targets_examples() {
        let ids = |ext: &str| -> Vec<(u8, &'static str)> {
            visible_targets_for_ext(ext).into_iter().map(|(n, t)| (n, t.id())).collect()
        };
        assert_eq!(ids("png"), vec![(1, "jpg"), (3, "webp"), (4, "bmp")]);
        assert_eq!(
            ids("mp4"),
            vec![(2, "mkv"), (3, "webm"), (4, "avi"), (5, "gif"), (6, "mp3")]
        );
        assert_eq!(ids("m4v"), vec![(2, "mkv"), (3, "webm"), (4, "avi"), (5, "gif"), (6, "mp3")]);
        assert_eq!(ids("mp3"), vec![(2, "wav"), (3, "flac"), (4, "m4a"), (5, "ogg")]);
        assert_eq!(ids("gif"), vec![(1, "jpg"), (2, "png"), (3, "webp"), (4, "bmp")]);
        assert_eq!(default_target_for_ext("jpg"), Some(TargetFormat::Png));
        assert_eq!(default_target_for_ext("mp4"), Some(TargetFormat::Mkv));
        assert_eq!(default_target_for_ext("mp3"), Some(TargetFormat::Wav));
        assert_eq!(default_target_for_ext("png"), Some(TargetFormat::Jpg));
        assert_eq!(default_target_for_ext("ogg"), Some(TargetFormat::Mp3));
        assert_eq!(default_target_for_ext("m4a"), Some(TargetFormat::Mp3));
        assert_eq!(default_target_for_ext("exe"), None);
    }

    #[test]
    fn compatibility_matrix() {
        assert!(is_compatible(SourceType::Video, TargetFormat::Mp3));
        assert!(!is_compatible(SourceType::Image, TargetFormat::Gif));
        assert!(!is_compatible(SourceType::Image, TargetFormat::Mp3));
        assert!(!is_compatible(SourceType::Audio, TargetFormat::Mp4));
        assert!(!is_compatible(SourceType::Audio, TargetFormat::Gif));
        assert!(is_compatible(SourceType::Audio, TargetFormat::Ogg));
        assert_eq!(menu_index(SourceType::Video, TargetFormat::Mp3), Some(6));
        assert_eq!(menu_index(SourceType::Audio, TargetFormat::Mp3), Some(1));
        assert_eq!(menu_index(SourceType::Image, TargetFormat::Webp), Some(3));
        assert_eq!(menu_index(SourceType::Image, TargetFormat::Mp3), None);
    }

    #[test]
    fn gif_defaults_table() {
        assert_eq!(gif_defaults(Quality::Low), (360, 10));
        assert_eq!(gif_defaults(Quality::Medium), (480, 15));
        assert_eq!(gif_defaults(Quality::High), (640, 20));
    }
}
