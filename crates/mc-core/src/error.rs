//! Typed failure kinds shared between planner, queue and UI.

/// Why a file or job failed (localized through [`FailureKind::i18n_key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FailureKind {
    NoAudioTrack,
    NoVideoTrack,
    Unreadable,
    ProbeFailed,
    NoWritePermission,
    NoSpace,
    SubtitleCodecUnsupported,
    FfmpegFailed,
    Io,
    Cancelled,
}

impl FailureKind {
    pub fn i18n_key(self) -> &'static str {
        match self {
            FailureKind::NoAudioTrack => "reason.no_audio",
            FailureKind::NoVideoTrack => "reason.no_video",
            FailureKind::Unreadable => "reason.unreadable",
            FailureKind::ProbeFailed => "reason.probe_failed",
            FailureKind::NoWritePermission => "reason.no_write",
            FailureKind::NoSpace => "reason.no_space",
            FailureKind::SubtitleCodecUnsupported => "reason.subtitle_codec_unsupported",
            FailureKind::FfmpegFailed => "reason.ffmpeg_failed",
            FailureKind::Io => "reason.io",
            FailureKind::Cancelled => "reason.cancelled",
        }
    }

    /// Classifies an FFmpeg stderr tail into a short user-facing reason.
    pub fn from_ffmpeg_stderr(stderr: &str) -> FailureKind {
        let lower = stderr.to_ascii_lowercase();
        if lower.contains("no space left on device") {
            FailureKind::NoSpace
        } else if lower.contains("permission denied")
            || lower.contains("read-only file system")
            || lower.contains("operation not permitted")
            || lower.contains("error opening output file")
        {
            FailureKind::NoWritePermission
        } else if lower.contains("no such file or directory") {
            FailureKind::Unreadable
        } else if lower.contains("invalid data found when processing input")
            || lower.contains("error opening input")
        {
            FailureKind::Unreadable
        } else if lower.contains("subtitle codec") && lower.contains("is not supported") {
            // MKV subtitle streams are copied with `-c:s copy`; codecs such as
            // mov_text cannot be muxed into Matroska and must fail with a
            // dedicated, localized reason (spec §3.5).
            FailureKind::SubtitleCodecUnsupported
        } else {
            FailureKind::FfmpegFailed
        }
    }
}

/// Short localized reason for a failure kind.
pub fn localize_failure(lang: crate::i18n::Lang, kind: FailureKind) -> &'static str {
    crate::i18n::tr(lang, kind.i18n_key())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification() {
        assert_eq!(
            FailureKind::from_ffmpeg_stderr("av_interleaved_write_frame(): No space left on device"),
            FailureKind::NoSpace
        );
        assert_eq!(
            FailureKind::from_ffmpeg_stderr("Error opening output file out.mp4: Permission denied"),
            FailureKind::NoWritePermission
        );
        assert_eq!(
            FailureKind::from_ffmpeg_stderr("Error opening input file x.mp4: Invalid data found when processing input"),
            FailureKind::Unreadable
        );
        assert_eq!(
            FailureKind::from_ffmpeg_stderr(
                "[matroska @ 000001] Subtitle codec mov_text (94213) is not supported."
            ),
            FailureKind::SubtitleCodecUnsupported
        );
        assert_eq!(
            FailureKind::from_ffmpeg_stderr("Conversion failed!"),
            FailureKind::FfmpegFailed
        );
    }

    #[test]
    fn unsupported_subtitle_reason_is_localized() {
        use crate::i18n::{tr, Lang};
        assert_eq!(
            localize_failure(Lang::Ru, FailureKind::SubtitleCodecUnsupported),
            tr(Lang::Ru, "reason.subtitle_codec_unsupported")
        );
        assert_eq!(
            localize_failure(Lang::En, FailureKind::SubtitleCodecUnsupported),
            tr(Lang::En, "reason.subtitle_codec_unsupported")
        );
        assert_ne!(localize_failure(Lang::Ru, FailureKind::SubtitleCodecUnsupported), "");
        assert_ne!(localize_failure(Lang::En, FailureKind::SubtitleCodecUnsupported), "");
        assert_ne!(localize_failure(Lang::Ru, FailureKind::SubtitleCodecUnsupported), localize_failure(Lang::Ru, FailureKind::FfmpegFailed));
        assert_eq!(
            localize_failure(Lang::Ru, FailureKind::SubtitleCodecUnsupported),
            "формат субтитров не поддерживается контейнером MKV"
        );
        assert_eq!(
            localize_failure(Lang::En, FailureKind::SubtitleCodecUnsupported),
            "subtitle format is not supported by the MKV container"
        );
    }
}
