//! `ffprobe` invocation and parsing into [`MediaInfo`].

use crate::formats::SourceType;
use crate::paths::arg_path;
use crate::runner::{run_capture, CancelFlag, CaptureOutcome, ProcessApi, RunError};
use serde::Deserialize;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Maximum time one `ffprobe` invocation may run before it is killed by the watchdog.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// Result of probing one file: [`MediaInfo`] or a short failure classification.
pub type ProbeResult = Result<MediaInfo, crate::error::FailureKind>;

/// Everything the planner, argument builder and UI need to know about a source file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaInfo {
    pub format_name: String,
    pub duration_ms: Option<u64>,
    pub streams: Vec<StreamInfo>,
    pub chapters: Vec<ChapterInfo>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StreamInfo {
    /// Absolute stream index from ffprobe.
    pub index: u32,
    pub kind: StreamKind,
    pub codec: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub pix_fmt: Option<String>,
    /// Display rotation in degrees (video streams; from `side_data_list`).
    pub rotation: Option<f64>,
    pub channels: Option<u32>,
    pub language: Option<String>,
    pub title: Option<String>,
    /// 0-based ordinal among streams of the same kind (what `-map 0:<t>:<ordinal>` uses).
    pub type_ordinal: u32,
    pub disposition_default: bool,
    pub disposition_forced: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    Video,
    Audio,
    Subtitle,
    Other,
}

/// A subtitle stream with its text/graphic classification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleStream {
    /// 0-based ordinal among subtitle streams (`-map 0:s:<ordinal>`).
    pub ordinal: u32,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_text: bool,
}

impl SubtitleStream {
    /// Human description used after the colon in subtitle sidecar headers:
    /// language and title joined by ` — `; empty when neither is set.
    pub fn description(&self) -> Option<String> {
        let lang = self.language.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let title = self.title.as_deref().map(str::trim).filter(|s| !s.is_empty());
        match (lang, title) {
            (Some(l), Some(t)) => Some(format!("{l} — {t}")),
            (Some(l), None) => Some(l.to_string()),
            (None, Some(t)) => Some(t.to_string()),
            (None, None) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterInfo {
    pub title: Option<String>,
}

impl MediaInfo {
    pub fn video_streams(&self) -> impl Iterator<Item = &StreamInfo> {
        self.streams.iter().filter(|s| s.kind == StreamKind::Video)
    }

    pub fn audio_streams(&self) -> impl Iterator<Item = &StreamInfo> {
        self.streams.iter().filter(|s| s.kind == StreamKind::Audio)
    }

    pub fn audio_count(&self) -> usize {
        self.audio_streams().count()
    }

    pub fn has_video(&self) -> bool {
        self.video_streams().next().is_some()
    }

    pub fn first_video(&self) -> Option<&StreamInfo> {
        self.video_streams().next()
    }

    /// Subtitle streams in source order with text/graphic classification.
    pub fn subtitle_streams(&self) -> Vec<SubtitleStream> {
        self.streams
            .iter()
            .filter(|s| s.kind == StreamKind::Subtitle)
            .map(|s| SubtitleStream {
                ordinal: s.type_ordinal,
                codec: s.codec.clone(),
                language: s.language.clone(),
                title: s.title.clone(),
                is_text: is_text_subtitle_codec(&s.codec),
            })
            .collect()
    }

    pub fn text_subtitles(&self) -> Vec<SubtitleStream> {
        self.subtitle_streams().into_iter().filter(|s| s.is_text).collect()
    }

    pub fn graphic_subtitle_count(&self) -> usize {
        self.subtitle_streams().iter().filter(|s| !s.is_text).count()
    }

    /// Whether the first video stream carries an alpha channel (relevant for image sources).
    pub fn has_alpha(&self) -> bool {
        self.first_video()
            .and_then(|v| v.pix_fmt.as_deref())
            .map(pix_fmt_has_alpha)
            .unwrap_or(false)
    }

    /// Source type is only used to validate plan assumptions; derived from the caller's extension.
    pub fn source_type(&self) -> Option<SourceType> {
        let v = self.has_video();
        let a = self.audio_count() > 0;
        match (v, a) {
            (true, false) => Some(SourceType::Image),
            _ => None,
        }
    }
}

/// Pixel formats carrying an alpha channel (or a palette that may carry transparency).
pub fn pix_fmt_has_alpha(pix_fmt: &str) -> bool {
    let p = pix_fmt.to_ascii_lowercase();
    matches!(
        p.as_str(),
        "rgba" | "bgra" | "argb" | "abgr" | "gbrap" | "ya8" | "ya16le" | "ya16be" | "pal8"
    ) || p.starts_with("yuva")
        || p.starts_with("rgba64")
        || p.starts_with("bgra64")
        || p.starts_with("gbrap")
        || p.starts_with("ayuv")
        || p.starts_with("vuya")
}

/// Text subtitle codecs that FFmpeg can convert to SRT (Phase 0 whitelist).
pub const TEXT_SUBTITLE_CODECS: &[&str] = &[
    "ass", "ssa", "subrip", "srt", "mov_text", "webvtt", "text", "microdvd", "subviewer",
    "subviewer1", "sami", "realtext", "stl", "jacosub", "mpl2", "pjs", "vplayer", "ttml", "scc",
];

/// Graphic (bitmap) subtitle codecs that cannot be converted to text without OCR.
pub const GRAPHIC_SUBTITLE_CODECS: &[&str] = &[
    "hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle", "xsub", "dvb_teletext", "arib_caption",
];

/// Whether a subtitle codec is text-based (convertible to SRT by FFmpeg).
pub fn is_text_subtitle_codec(codec: &str) -> bool {
    TEXT_SUBTITLE_CODECS.contains(&codec)
}

/// Whether a subtitle codec is a known bitmap/graphic codec.
pub fn is_graphic_subtitle_codec(codec: &str) -> bool {
    GRAPHIC_SUBTITLE_CODECS.contains(&codec)
}

#[derive(Debug)]
pub enum ProbeError {
    /// Process could not be started / waited for.
    Run(RunError),
    /// ffprobe exited with a non-zero code.
    Exit { code: Option<i64>, stderr: String },
    /// Output was not valid ffprobe JSON or contained no usable format.
    Parse(String),
    Cancelled,
    /// The probe exceeded its timeout and the process was killed.
    Timeout,
}

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProbeError::Run(e) => write!(f, "ffprobe could not be started: {e}"),
            ProbeError::Exit { code, stderr } => {
                write!(f, "ffprobe exited with code {code:?}: {}", stderr.trim())
            }
            ProbeError::Parse(msg) => write!(f, "invalid ffprobe output: {msg}"),
            ProbeError::Cancelled => write!(f, "ffprobe cancelled"),
            ProbeError::Timeout => write!(f, "ffprobe timed out"),
        }
    }
}

impl std::error::Error for ProbeError {}

/// Builds ffprobe arguments (without the program path).
pub fn ffprobe_args(src: &Path) -> Vec<OsString> {
    vec![
        OsString::from("-v"),
        OsString::from("error"),
        OsString::from("-print_format"),
        OsString::from("json"),
        OsString::from("-show_format"),
        OsString::from("-show_streams"),
        OsString::from("-show_chapters"),
        arg_path(src),
    ]
}

/// Runs ffprobe on `src` and parses the result. The process is killed after
/// [`PROBE_TIMEOUT`] or when `cancel` is set.
pub fn probe_file(
    api: &dyn ProcessApi,
    ffprobe: &Path,
    src: &Path,
    cwd: Option<&Path>,
    cancel: &CancelFlag,
) -> Result<MediaInfo, ProbeError> {
    probe_file_with_timeout(api, ffprobe, src, cwd, cancel, PROBE_TIMEOUT)
}

enum ParseOrExit {
    Exit(Option<i64>, String),
    Parse(String),
}

fn parse_probe_outcome(outcome: &CaptureOutcome) -> Result<MediaInfo, ParseOrExit> {
    if outcome.exit_code != Some(0) {
        return Err(ParseOrExit::Exit(outcome.exit_code, outcome.stderr_string()));
    }
    parse_probe_json(&outcome.stdout_string()).map_err(ParseOrExit::Parse)
}

/// Classifies a failed probe into a user-facing failure kind.
pub fn probe_error_kind(err: &ProbeError) -> crate::error::FailureKind {
    match err {
        ProbeError::Cancelled => crate::error::FailureKind::Cancelled,
        ProbeError::Run(_) | ProbeError::Timeout => crate::error::FailureKind::ProbeFailed,
        ProbeError::Parse(_) => crate::error::FailureKind::Unreadable,
        ProbeError::Exit { stderr, .. } => {
            let lower = stderr.to_ascii_lowercase();
            if lower.contains("invalid data found")
                || lower.contains("moov atom not found")
                || lower.contains("end of file")
                || lower.contains("no such file")
                || lower.contains("error opening input")
                || lower.contains("could not find codec parameters")
                || lower.contains("invalid argument")
            {
                crate::error::FailureKind::Unreadable
            } else {
                crate::error::FailureKind::ProbeFailed
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawProbe {
    #[serde(default)]
    streams: Vec<RawStream>,
    format: Option<RawFormat>,
    #[serde(default)]
    chapters: Vec<RawChapter>,
}

#[derive(Debug, Deserialize)]
struct RawFormat {
    #[serde(default)]
    format_name: Option<String>,
    #[serde(default)]
    duration: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawChapter {
    #[serde(default)]
    tags: HashMap<String, serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct RawStream {
    #[serde(default)]
    index: u32,
    #[serde(default)]
    codec_type: Option<String>,
    #[serde(default)]
    codec_name: Option<String>,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    #[serde(default)]
    pix_fmt: Option<String>,
    #[serde(default)]
    channels: Option<u32>,
    #[serde(default)]
    duration: Option<String>,
    #[serde(default)]
    tags: HashMap<String, serde_json::Value>,
    #[serde(default)]
    side_data_list: Vec<RawSideData>,
    #[serde(default)]
    disposition: HashMap<String, serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct RawSideData {
    #[serde(default)]
    rotation: Option<f64>,
}

fn tag(tags: &HashMap<String, serde_json::Value>, name: &str) -> Option<String> {
    tags.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .and_then(|(_, v)| match v {
            serde_json::Value::String(s) => {
                let t = s.trim();
                if t.is_empty() { None } else { Some(t.to_string()) }
            }
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
}

/// Parses ffprobe JSON (`-print_format json -show_format -show_streams -show_chapters`).
pub fn parse_probe_json(json: &str) -> Result<MediaInfo, String> {
    let raw: RawProbe = serde_json::from_str(json).map_err(|e| format!("JSON parse error: {e}"))?;
    let format = raw.format.ok_or_else(|| "missing format section".to_string())?;
    let format_name = format.format_name.unwrap_or_default();
    if format_name.is_empty() && raw.streams.is_empty() {
        return Err("no format and no streams".to_string());
    }
    let format_duration_ms = format.duration.as_deref().and_then(parse_duration_ms);
    let mut audio_ord = 0u32;
    let mut subtitle_ord = 0u32;
    let mut video_ord = 0u32;
    let mut other_ord = 0u32;
    let mut streams = Vec::with_capacity(raw.streams.len());
    let mut min_stream_duration: Option<u64> = None;
    for s in raw.streams {
        let codec = s.codec_name.unwrap_or_default();
        let kind = match s.codec_type.as_deref() {
            Some("video") => {
                // Attached pictures (cover art) in audio files are video streams by type,
                // but the planner only uses audio streams for audio sources, so keep kind = Video.
                StreamKind::Video
            }
            Some("audio") => StreamKind::Audio,
            Some("subtitle") => StreamKind::Subtitle,
            _ => StreamKind::Other,
        };
        let type_ordinal = match kind {
            StreamKind::Video => {
                let o = video_ord;
                video_ord += 1;
                o
            }
            StreamKind::Audio => {
                let o = audio_ord;
                audio_ord += 1;
                o
            }
            StreamKind::Subtitle => {
                let o = subtitle_ord;
                subtitle_ord += 1;
                o
            }
            StreamKind::Other => {
                let o = other_ord;
                other_ord += 1;
                o
            }
        };
        if let Some(d) = s.duration.as_deref().and_then(parse_duration_ms) {
            if kind == StreamKind::Video || kind == StreamKind::Audio {
                min_stream_duration = Some(min_stream_duration.map_or(d, |m| m.min(d)));
            }
        }
        let rotation = s
            .side_data_list
            .iter()
            .find_map(|sd| sd.rotation)
            .filter(|r| r.is_finite());
        let disp = |k: &str| {
            s.disposition
                .iter()
                .find(|(dk, _)| dk.eq_ignore_ascii_case(k))
                .and_then(|(_, v)| v.as_i64())
                .map(|v| v != 0)
                .unwrap_or(false)
        };
        streams.push(StreamInfo {
            index: s.index,
            kind,
            codec,
            width: s.width.filter(|w| *w > 0),
            height: s.height.filter(|h| *h > 0),
            pix_fmt: s.pix_fmt,
            rotation,
            channels: s.channels,
            language: tag(&s.tags, "language"),
            title: tag(&s.tags, "title"),
            type_ordinal,
            disposition_default: disp("default"),
            disposition_forced: disp("forced"),
        });
    }
    // Prefer container duration; fall back to the shortest known A/V stream duration.
    let duration_ms = format_duration_ms.filter(|d| *d > 0).or_else(|| {
        // For audio-only outputs from multi-track files the format duration is authoritative;
        // only stream duration fallback is used when format duration is absent.
        min_stream_duration.filter(|d| *d > 0)
    });
    let chapters = raw
        .chapters
        .into_iter()
        .map(|c| ChapterInfo { title: tag(&c.tags, "title") })
        .collect();
    Ok(MediaInfo { format_name, duration_ms, streams, chapters })
}

/// Parses ffprobe duration strings like `"12.345000"` into milliseconds.
pub fn parse_duration_ms(s: &str) -> Option<u64> {
    let t = s.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("N/A") {
        return None;
    }
    let secs: f64 = t.parse().ok()?;
    if !secs.is_finite() || secs < 0.0 {
        return None;
    }
    Some((secs * 1000.0).round() as u64)
}

/// Convenience: probe error output formatting for logs.
pub fn format_probe_error(err: &ProbeError) -> String {
    err.to_string()
}

/// Runs ffprobe with an explicit timeout (production probing uses [`PROBE_TIMEOUT`]).
pub fn probe_file_with_timeout(
    api: &dyn ProcessApi,
    ffprobe: &Path,
    src: &Path,
    cwd: Option<&Path>,
    cancel: &CancelFlag,
    timeout: Duration,
) -> Result<MediaInfo, ProbeError> {
    let args = ffprobe_args(src);
    let outcome = run_capture(api, ffprobe, &args, cwd, cancel, Some(timeout)).map_err(ProbeError::Run)?;
    if outcome.cancelled {
        return Err(ProbeError::Cancelled);
    }
    if outcome.timed_out {
        return Err(ProbeError::Timeout);
    }
    parse_probe_outcome(&outcome).map_err(|e| match e {
        ParseOrExit::Exit(code, stderr) => ProbeError::Exit { code, stderr },
        ParseOrExit::Parse(msg) => ProbeError::Parse(msg),
    })
}

/// Lower-case file extension helper re-exported for convenience in tests.
pub fn path_stem(path: &Path) -> PathBuf {
    path.with_extension("")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "streams": [
        {"index": 0, "codec_name": "h264", "codec_type": "video", "width": 1920, "height": 1080,
         "pix_fmt": "yuv420p", "side_data_list": [{"side_data_type": "Display Matrix", "rotation": -90}],
         "disposition": {"default": 1, "forced": 0}},
        {"index": 1, "codec_name": "aac", "codec_type": "audio", "channels": 2, "tags": {"language": "rus", "title": "Director"}},
        {"index": 2, "codec_name": "ac3", "codec_type": "audio", "channels": 6, "tags": {"LANGUAGE": "eng"}},
        {"index": 3, "codec_name": "subrip", "codec_type": "subtitle", "tags": {"language": "rus", "title": "Forced"}},
        {"index": 4, "codec_name": "hdmv_pgs_subtitle", "codec_type": "subtitle", "tags": {"language": "eng"}},
        {"index": 5, "codec_name": "ass", "codec_type": "subtitle"}
      ],
      "format": {"format_name": "matroska,webm", "duration": "61.500000"},
      "chapters": [{"tags": {"title": "One"}}, {"tags": {"title": "Two"}}]
    }"#;

    #[test]
    fn parses_sample_multi_stream() {
        let info = parse_probe_json(SAMPLE).unwrap();
        assert_eq!(info.format_name, "matroska,webm");
        assert_eq!(info.duration_ms, Some(61_500));
        assert_eq!(info.chapters.len(), 2);
        assert_eq!(info.chapters[0].title.as_deref(), Some("One"));
        assert!(info.has_video());
        assert_eq!(info.audio_count(), 2);
        let v = info.first_video().unwrap();
        assert_eq!((v.width, v.height), (Some(1920), Some(1080)));
        assert_eq!(v.rotation, Some(-90.0));
        assert!(v.disposition_default);
        let audio: Vec<_> = info.audio_streams().collect();
        assert_eq!(audio[0].type_ordinal, 0);
        assert_eq!(audio[0].language.as_deref(), Some("rus"));
        assert_eq!(audio[0].title.as_deref(), Some("Director"));
        assert_eq!(audio[1].type_ordinal, 1);
        assert_eq!(audio[1].language.as_deref(), Some("eng"));
        assert_eq!(audio[1].channels, Some(6));
        let subs = info.subtitle_streams();
        assert_eq!(subs.len(), 3);
        assert_eq!(subs[0].ordinal, 0);
        assert!(subs[0].is_text);
        assert_eq!(subs[0].description().as_deref(), Some("rus — Forced"));
        assert_eq!(subs[1].ordinal, 1);
        assert!(!subs[1].is_text);
        assert_eq!(subs[1].description().as_deref(), Some("eng"));
        assert_eq!(subs[2].ordinal, 2);
        assert!(subs[2].is_text);
        assert_eq!(subs[2].description(), None);
        assert_eq!(info.text_subtitles().len(), 2);
        assert_eq!(info.graphic_subtitle_count(), 1);
    }

    #[test]
    fn alpha_detection() {
        for f in ["rgba", "bgra", "yuva420p", "yuva444p10le", "gbrap", "pal8", "ya8", "rgba64le"] {
            assert!(pix_fmt_has_alpha(f), "{f}");
        }
        for f in ["yuv420p", "rgb24", "bgr24", "gray", "yuvj420p", "gbrp"] {
            assert!(!pix_fmt_has_alpha(f), "{f}");
        }
    }

    #[test]
    fn text_and_graphic_codec_sets_are_disjoint() {
        for g in GRAPHIC_SUBTITLE_CODECS {
            assert!(!is_text_subtitle_codec(g));
            assert!(is_graphic_subtitle_codec(g));
        }
        for t in TEXT_SUBTITLE_CODECS {
            assert!(is_text_subtitle_codec(t));
            assert!(!is_graphic_subtitle_codec(t));
        }
    }

    #[test]
    fn duration_parsing() {
        assert_eq!(parse_duration_ms("0.500000"), Some(500));
        assert_eq!(parse_duration_ms("12.3456"), Some(12_346));
        assert_eq!(parse_duration_ms("N/A"), None);
        assert_eq!(parse_duration_ms(""), None);
        assert_eq!(parse_duration_ms("-1"), None);
        assert_eq!(parse_duration_ms("garbage"), None);
    }

    #[test]
    fn rejects_bad_json_and_empty() {
        assert!(parse_probe_json("not json").is_err());
        assert!(parse_probe_json("{}").is_err());
        assert!(parse_probe_json(r#"{"format":{}}"#).is_err());
        // Audio-only files are valid.
        let info = parse_probe_json(
            r#"{"streams":[{"index":0,"codec_type":"audio","codec_name":"mp3"}],"format":{"format_name":"mp3","duration":"3.0"}}"#,
        )
        .unwrap();
        assert!(!info.has_video());
        assert_eq!(info.audio_count(), 1);
        assert_eq!(info.duration_ms, Some(3000));
    }

    #[test]
    fn fallback_duration_from_streams_and_na() {
        let info = parse_probe_json(
            r#"{"streams":[{"index":0,"codec_type":"video","codec_name":"gif","width":100,"height":80},{"index":1,"codec_type":"audio","codec_name":"aac","duration":"4.25"}],"format":{"format_name":"matroska","duration":"N/A"}}"#,
        )
        .unwrap();
        assert_eq!(info.duration_ms, Some(4250));
    }

    use crate::runner::{ChildProcess, KillHandle, ProcessApi};
    use std::io;
    use std::sync::{Arc, Condvar, Mutex};

    struct BlockingChild {
        state: Arc<(Mutex<bool>, Condvar)>,
    }

    struct BlockingKill {
        state: Arc<(Mutex<bool>, Condvar)>,
    }

    impl KillHandle for BlockingKill {
        fn kill(&self) {
            let (lock, cv) = &*self.state;
            *lock.lock().unwrap() = true;
            cv.notify_all();
        }
    }

    impl ChildProcess for BlockingChild {
        fn take_stdout(&mut self) -> Option<Box<dyn io::Read + Send>> {
            None
        }
        fn take_stderr(&mut self) -> Option<Box<dyn io::Read + Send>> {
            None
        }
        fn kill_handle(&self) -> Arc<dyn KillHandle> {
            Arc::new(BlockingKill {
                state: self.state.clone(),
            })
        }
        fn wait(&mut self) -> io::Result<i64> {
            let (lock, cv) = &*self.state;
            let mut killed = lock.lock().unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !*killed && std::time::Instant::now() < deadline {
                let (g, _) = cv.wait_timeout(killed, Duration::from_millis(20)).unwrap();
                killed = g;
            }
            Ok(if *killed { 1 } else { 0 })
        }
    }

    struct BlockingProbe {
        spawned: Mutex<usize>,
        state: Arc<(Mutex<bool>, Condvar)>,
    }

    impl ProcessApi for BlockingProbe {
        fn spawn(
            &self,
            _program: &Path,
            _args: &[OsString],
            _cwd: Option<&Path>,
        ) -> io::Result<Box<dyn ChildProcess>> {
            *self.spawned.lock().unwrap() += 1;
            Ok(Box::new(BlockingChild {
                state: self.state.clone(),
            }))
        }
    }

    #[test]
    fn hanging_ffprobe_is_killed_after_timeout() {
        let api = BlockingProbe {
            spawned: Mutex::new(0),
            state: Arc::new((Mutex::new(false), Condvar::new())),
        };
        let cancel = CancelFlag::new();
        let start = std::time::Instant::now();
        let err = probe_file_with_timeout(
            &api,
            Path::new(r"C:\app\engine\ffprobe.exe"),
            Path::new(r"C:\in\clip.mp4"),
            None,
            &cancel,
            Duration::from_millis(60),
        )
        .unwrap_err();
        assert!(matches!(err, ProbeError::Timeout), "{err:?}");
        assert_eq!(err.to_string(), "ffprobe timed out");
        assert_eq!(probe_error_kind(&err), crate::error::FailureKind::ProbeFailed);
        assert_eq!(*api.spawned.lock().unwrap(), 1);
        assert!(*api.state.0.lock().unwrap(), "ffprobe must be killed on timeout");
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(PROBE_TIMEOUT, Duration::from_secs(30));
    }

    #[test]
    fn ffprobe_args_use_expected_flags() {
        let args: Vec<String> = ffprobe_args(Path::new(r"C:\a\b.mp4"))
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            vec!["-v", "error", "-print_format", "json", "-show_format", "-show_streams", "-show_chapters", r"C:\a\b.mp4"]
        );
    }
}
