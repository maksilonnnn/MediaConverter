//! Batch planning: validates the target for the source type, expands multi-track
//! audio into separate jobs, checks required streams and pre-computes output names.

use crate::error::FailureKind;
use crate::formats::{
    classify_path, gif_defaults, is_compatible, normalize_ext, TargetFormat, Quality, ResolutionLimit,
};
use crate::naming::{stem_of, NameReservations, OutputNaming};
use crate::paths::FsOps;
use crate::probe::MediaInfo;
use std::path::{Path, PathBuf};

/// Result of probing one input file.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbedFile {
    pub path: PathBuf,
    pub result: Result<MediaInfo, FailureKind>,
}

impl ProbedFile {
    pub fn info(&self) -> Option<&MediaInfo> {
        self.result.as_ref().ok()
    }
}

/// Audio track selection for audio-only targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioTrackChoice {
    #[default]
    All,
    /// 1-based display track number (among audio streams).
    Only(u32),
}

/// Options chosen in the settings dialog (or the fixed fast-mode defaults).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversionOptions {
    pub target: TargetFormat,
    pub quality: Quality,
    pub resolution: ResolutionLimit,
    /// `None` = quality-level default (quality, fps).
    pub gif_width: Option<u32>,
    pub gif_fps: Option<u32>,
    pub audio_track: AudioTrackChoice,
}

impl ConversionOptions {
    /// Fast mode: medium quality, original resolution, default GIF parameters, all tracks.
    pub fn fast(target: TargetFormat) -> Self {
        ConversionOptions {
            target,
            quality: Quality::Medium,
            resolution: ResolutionLimit::Original,
            gif_width: None,
            gif_fps: None,
            audio_track: AudioTrackChoice::All,
        }
    }

    /// Effective GIF width/fps (explicit values or defaults for the quality level).
    pub fn effective_gif(&self) -> (u32, u32) {
        let (dw, df) = gif_defaults(self.quality);
        (self.gif_width.unwrap_or(dw), self.gif_fps.unwrap_or(df))
    }
}

/// Target cannot be used for this batch at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    EmptyBatch,
    UnsupportedSource(PathBuf),
    IncompatibleTarget { target: TargetFormat },
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlanError::EmptyBatch => write!(f, "empty batch"),
            PlanError::UnsupportedSource(p) => write!(f, "unsupported source type: {}", p.display()),
            PlanError::IncompatibleTarget { target } => {
                write!(f, "target {} is not available for this source type", target.display_name())
            }
        }
    }
}

impl std::error::Error for PlanError {}

/// One planned output file (a video file, an image, or one audio track).
#[derive(Debug, Clone, PartialEq)]
pub struct JobPlan {
    /// Index into [`BatchPlan::probed`] and the input file list.
    pub source_index: usize,
    pub source: PathBuf,
    pub target: TargetFormat,
    pub quality: Quality,
    pub resolution: ResolutionLimit,
    pub gif_width: u32,
    pub gif_fps: u32,
    pub naming: OutputNaming,
    /// 0-based ordinal among audio streams for audio-only targets.
    pub audio_ordinal: Option<u32>,
    pub duration_ms: Option<u64>,
    /// MP4 only: text subtitle tracks exist and must be extracted after conversion.
    pub subtitle_extract: bool,
    pub text_subtitle_count: u32,
    pub graphic_subtitle_count: u32,
    /// Expected output path (with collision suffixes) for previews.
    pub planned_output: PathBuf,
    /// MP4 only: expected sidecar path when `subtitle_extract` is true.
    pub planned_subtitle: Option<PathBuf>,
}

impl JobPlan {
    pub fn is_audio_only(&self) -> bool {
        self.target.is_audio()
    }

    pub fn output_ext(&self) -> &'static str {
        self.target.extension()
    }
}

/// A source file that cannot be converted for a stream/read reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFailure {
    pub source_index: usize,
    pub source: PathBuf,
    pub failure: FailureKind,
}

/// Complete batch execution plan.
#[derive(Debug, Clone, PartialEq)]
pub struct BatchPlan {
    pub probed: Vec<ProbedFile>,
    pub target: TargetFormat,
    pub quality: Quality,
    pub resolution: ResolutionLimit,
    pub gif_width: u32,
    pub gif_fps: u32,
    pub audio_track: AudioTrackChoice,
    pub jobs: Vec<JobPlan>,
    pub failures: Vec<PlannedFailure>,
}

impl BatchPlan {
    pub fn total_files(&self) -> usize {
        self.probed.len()
    }

    pub fn job_count(&self) -> usize {
        self.jobs.len()
    }

    /// Duration weights for the overall progress bar (unknown durations use the average).
    pub fn job_weights(&self) -> Vec<u64> {
        let durations: Vec<Option<u64>> = self.jobs.iter().map(|j| j.duration_ms).collect();
        crate::progress::compute_weights(&durations)
    }
}

/// A per-source preview of expected outputs for the settings dialog.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewEntry {
    pub source: PathBuf,
    pub outputs: Vec<PathBuf>,
    pub subtitle: Option<PathBuf>,
    pub failure: Option<FailureKind>,
}

fn resolve_source_type(probed: &[ProbedFile]) -> Result<crate::formats::SourceType, PlanError> {
    let Some(first) = probed.first() else {
        return Err(PlanError::EmptyBatch);
    };
    let info = classify_path(&first.path).ok_or_else(|| PlanError::UnsupportedSource(first.path.clone()))?;
    Ok(info.source_type)
}

/// Builds a [`BatchPlan`] for the given probed files and options.
pub fn plan_batch(
    probed: &[ProbedFile],
    options: &ConversionOptions,
    fs: &dyn FsOps,
) -> Result<BatchPlan, PlanError> {
    let source_type = resolve_source_type(probed)?;
    if !is_compatible(source_type, options.target) {
        return Err(PlanError::IncompatibleTarget { target: options.target });
    }
    let (gif_width, gif_fps) = options.effective_gif();
    let mut jobs = Vec::new();
    let mut failures = Vec::new();
    let mut reservations = NameReservations::new();

    for (source_index, file) in probed.iter().enumerate() {
        // Every file in a batch must be of the same source type (guaranteed by validation,
        // re-checked here so a wrong call cannot produce nonsensical plans).
        let Some(ext_info) = classify_path(&file.path) else {
            failures.push(PlannedFailure {
                source_index,
                source: file.path.clone(),
                failure: FailureKind::Unreadable,
            });
            continue;
        };
        if ext_info.source_type != source_type || !is_compatible(ext_info.source_type, options.target) {
            return Err(PlanError::IncompatibleTarget { target: options.target });
        }
        let info = match &file.result {
            Ok(info) => info,
            Err(kind) => {
                failures.push(PlannedFailure {
                    source_index,
                    source: file.path.clone(),
                    failure: *kind,
                });
                continue;
            }
        };
        let target = options.target;
        let dir = file.path.parent().map(Path::to_path_buf).unwrap_or_default();
        let stem = stem_of(&file.path);

        if target.is_audio() {
            let audio: Vec<_> = info.audio_streams().collect();
            if audio.is_empty() {
                failures.push(PlannedFailure {
                    source_index,
                    source: file.path.clone(),
                    failure: FailureKind::NoAudioTrack,
                });
                continue;
            }
            let selected: Vec<&crate::probe::StreamInfo> = match options.audio_track {
                AudioTrackChoice::All => audio.clone(),
                AudioTrackChoice::Only(n) => {
                    let idx = (n as usize).checked_sub(1);
                    match idx.and_then(|i| audio.get(i)) {
                        Some(s) => vec![*s],
                        None => {
                            failures.push(PlannedFailure {
                                source_index,
                                source: file.path.clone(),
                                failure: FailureKind::NoAudioTrack,
                            });
                            continue;
                        }
                    }
                }
            };
            let multi = audio.len() > 1;
            for stream in selected {
                let naming = if multi {
                    OutputNaming::AudioTrack(stream.type_ordinal + 1)
                } else {
                    OutputNaming::Regular
                };
                let planned_output =
                    reservations.reserve_output(&dir, &stem, naming, target.extension(), fs);
                jobs.push(JobPlan {
                    source_index,
                    source: file.path.clone(),
                    target,
                    quality: options.quality,
                    resolution: options.resolution,
                    gif_width,
                    gif_fps,
                    naming,
                    audio_ordinal: Some(stream.type_ordinal),
                    duration_ms: info.duration_ms,
                    subtitle_extract: false,
                    text_subtitle_count: 0,
                    graphic_subtitle_count: 0,
                    planned_output,
                    planned_subtitle: None,
                });
            }
        } else {
            // Video container, GIF, or image target: the first video stream is mandatory.
            if !info.has_video() {
                failures.push(PlannedFailure {
                    source_index,
                    source: file.path.clone(),
                    failure: FailureKind::NoVideoTrack,
                });
                continue;
            }
            let naming = OutputNaming::Regular;
            let planned_output = reservations.reserve_output(&dir, &stem, naming, target.extension(), fs);
            let is_mp4 = target == TargetFormat::Mp4;
            let text_subtitle_count = if is_mp4 { info.text_subtitles().len() as u32 } else { 0 };
            let graphic_subtitle_count = if is_mp4 { info.graphic_subtitle_count() as u32 } else { 0 };
            let subtitle_extract = is_mp4 && text_subtitle_count > 0;
            let planned_subtitle = if subtitle_extract {
                Some(reservations.reserve_subtitle(&planned_output, fs))
            } else {
                None
            };
            jobs.push(JobPlan {
                source_index,
                source: file.path.clone(),
                target,
                quality: options.quality,
                resolution: options.resolution,
                gif_width,
                gif_fps,
                naming,
                audio_ordinal: None,
                duration_ms: info.duration_ms,
                subtitle_extract,
                text_subtitle_count,
                graphic_subtitle_count,
                planned_output,
                planned_subtitle,
            });
        }
    }

    Ok(BatchPlan {
        probed: probed.to_vec(),
        target: options.target,
        quality: options.quality,
        resolution: options.resolution,
        gif_width,
        gif_fps,
        audio_track: options.audio_track,
        jobs,
        failures,
    })
}

/// Plans the batch and collapses the result into per-source preview entries (input order).
pub fn preview_batch(
    probed: &[ProbedFile],
    options: &ConversionOptions,
    fs: &dyn FsOps,
) -> Result<Vec<PreviewEntry>, PlanError> {
    let plan = plan_batch(probed, options, fs)?;
    let mut entries: Vec<PreviewEntry> = probed
        .iter()
        .map(|f| PreviewEntry {
            source: f.path.clone(),
            outputs: Vec::new(),
            subtitle: None,
            failure: None,
        })
        .collect();
    for job in &plan.jobs {
        if let Some(entry) = entries.get_mut(job.source_index) {
            entry.outputs.push(job.planned_output.clone());
            if entry.subtitle.is_none() && job.planned_subtitle.is_some() {
                entry.subtitle = job.planned_subtitle.clone();
            }
        }
    }
    for f in &plan.failures {
        if let Some(entry) = entries.get_mut(f.source_index) {
            entry.failure = Some(f.failure);
        }
    }
    Ok(entries)
}

/// Information about an audio track number across the batch (for the settings dialog).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackSample {
    pub language: Option<String>,
    pub title: Option<String>,
    pub codec: String,
    pub channels: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackChoiceInfo {
    /// 1-based track number shown in the dialog.
    pub number: u32,
    /// True when every readable file in the batch has an audio stream with this ordinal.
    pub available_in_all: bool,
    /// Details from the first readable file that has this track.
    pub sample: TrackSample,
}

/// Lists audio track numbers 1..=max over all successfully probed files.
pub fn audio_track_choices(probed: &[ProbedFile]) -> Vec<TrackChoiceInfo> {
    let infos: Vec<&MediaInfo> = probed.iter().filter_map(|f| f.info()).collect();
    let max_tracks = infos.iter().map(|i| i.audio_count()).max().unwrap_or(0);
    let mut out = Vec::new();
    for n in 1..=max_tracks {
        let available_in_all = infos.iter().all(|i| i.audio_count() >= n);
        let sample = infos
            .iter()
            .find_map(|i| i.audio_streams().nth(n - 1))
            .map(|s| TrackSample {
                language: s.language.clone(),
                title: s.title.clone(),
                codec: s.codec.clone(),
                channels: s.channels,
            })
            .unwrap_or(TrackSample { language: None, title: None, codec: String::new(), channels: None });
        out.push(TrackChoiceInfo { number: n as u32, available_in_all, sample });
    }
    out
}

/// Maximum number of audio tracks across readable files of the batch.
pub fn max_audio_tracks(probed: &[ProbedFile]) -> usize {
    probed.iter().filter_map(|f| f.info()).map(|i| i.audio_count()).max().unwrap_or(0)
}

/// Validates a fast-mode target against the batch's family extension (already validated
/// to be one family). Returns the first violation found.
pub fn validate_target_for_extension(
    ext: &str,
    target: TargetFormat,
) -> Result<(), TargetValidationError> {
    let norm = normalize_ext(ext);
    let Some(info) = crate::formats::ext_info(&norm) else {
        return Err(TargetValidationError::UnsupportedExtension);
    };
    if !is_compatible(info.source_type, target) {
        return Err(TargetValidationError::Incompatible);
    }
    if crate::formats::is_target_hidden(&norm, target) {
        return Err(TargetValidationError::SameAsSource);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetValidationError {
    UnsupportedExtension,
    Incompatible,
    SameAsSource,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::FailureKind;
    use crate::paths::MemFs;
    use crate::probe::{MediaInfo, StreamInfo, StreamKind};

    fn audio_stream(ord: u32, lang: &str) -> StreamInfo {
        StreamInfo {
            index: ord + 1,
            kind: StreamKind::Audio,
            codec: "aac".into(),
            width: None,
            height: None,
            pix_fmt: None,
            rotation: None,
            channels: Some(2),
            language: Some(lang.into()),
            title: None,
            type_ordinal: ord,
            disposition_default: false,
            disposition_forced: false,
        }
    }

    fn video_stream() -> StreamInfo {
        StreamInfo {
            index: 0,
            kind: StreamKind::Video,
            codec: "h264".into(),
            width: Some(1280),
            height: Some(720),
            pix_fmt: Some("yuv420p".into()),
            rotation: None,
            channels: None,
            language: None,
            title: None,
            type_ordinal: 0,
            disposition_default: true,
            disposition_forced: false,
        }
    }

    fn sub_stream(ord: u32, codec: &str) -> StreamInfo {
        StreamInfo {
            index: 10 + ord,
            kind: StreamKind::Subtitle,
            codec: codec.into(),
            width: None,
            height: None,
            pix_fmt: None,
            rotation: None,
            channels: None,
            language: Some("rus".into()),
            title: None,
            type_ordinal: ord,
            disposition_default: false,
            disposition_forced: false,
        }
    }

    fn info(streams: Vec<StreamInfo>, duration_ms: Option<u64>) -> MediaInfo {
        MediaInfo { format_name: "test".into(), duration_ms, streams, chapters: vec![] }
    }

    fn ok(path: &str, streams: Vec<StreamInfo>) -> ProbedFile {
        ProbedFile {
            path: PathBuf::from(path),
            result: Ok(info(streams, Some(5000))),
        }
    }

    #[test]
    fn video_to_mp3_multitrack_produces_one_job_per_track() {
        let fs = MemFs::new();
        let probed = vec![ok(r"C:\d\clip.mp4", vec![video_stream(), audio_stream(0, "rus"), audio_stream(1, "eng")])];
        let plan = plan_batch(&probed, &ConversionOptions::fast(TargetFormat::Mp3), &fs).unwrap();
        assert_eq!(plan.jobs.len(), 2);
        assert_eq!(plan.jobs[0].audio_ordinal, Some(0));
        assert_eq!(plan.jobs[0].planned_output, PathBuf::from(r"C:\d\clip (audio 1).mp3"));
        assert_eq!(plan.jobs[1].audio_ordinal, Some(1));
        assert_eq!(plan.jobs[1].planned_output, PathBuf::from(r"C:\d\clip (audio 2).mp3"));
        assert!(plan.failures.is_empty());
    }

    #[test]
    fn single_track_keeps_plain_name() {
        let fs = MemFs::new();
        let probed = vec![ok(r"C:\d\clip.mp4", vec![video_stream(), audio_stream(0, "rus")])];
        let plan = plan_batch(&probed, &ConversionOptions::fast(TargetFormat::Mp3), &fs).unwrap();
        assert_eq!(plan.jobs.len(), 1);
        assert_eq!(plan.jobs[0].naming, OutputNaming::Regular);
        assert_eq!(plan.jobs[0].planned_output, PathBuf::from(r"C:\d\clip.mp3"));
    }

    #[test]
    fn audio_container_multitrack_and_only_track() {
        let fs = MemFs::new();
        let probed = vec![ok(r"C:\d\book.mka", vec![audio_stream(0, "rus"), audio_stream(1, "eng"), audio_stream(2, "deu")])];
        let all = plan_batch(&probed, &ConversionOptions::fast(TargetFormat::M4a), &fs).unwrap();
        assert_eq!(all.jobs.len(), 3);
        let names: Vec<_> = all.jobs.iter().map(|j| j.planned_output.clone()).collect();
        assert_eq!(
            names,
            vec![
                PathBuf::from(r"C:\d\book (audio 1).m4a"),
                PathBuf::from(r"C:\d\book (audio 2).m4a"),
                PathBuf::from(r"C:\d\book (audio 3).m4a")
            ]
        );
        let mut opts = ConversionOptions::fast(TargetFormat::M4a);
        opts.audio_track = AudioTrackChoice::Only(2);
        let only = plan_batch(&probed, &opts, &fs).unwrap();
        assert_eq!(only.jobs.len(), 1);
        assert_eq!(only.jobs[0].audio_ordinal, Some(1));
        // Naming stays tied to the source track number.
        assert_eq!(only.jobs[0].planned_output, PathBuf::from(r"C:\d\book (audio 2).m4a"));
    }

    #[test]
    fn only_track_missing_marks_failure() {
        let fs = MemFs::new();
        let mut opts = ConversionOptions::fast(TargetFormat::Mp3);
        opts.audio_track = AudioTrackChoice::Only(2);
        let probed = vec![
            ok(r"C:\d\a.mp4", vec![video_stream(), audio_stream(0, "rus")]),
            ok(r"C:\d\b.mp4", vec![video_stream(), audio_stream(0, "rus"), audio_stream(1, "eng")]),
        ];
        let plan = plan_batch(&probed, &opts, &fs).unwrap();
        assert_eq!(plan.jobs.len(), 1);
        assert_eq!(plan.jobs[0].source_index, 1);
        assert_eq!(plan.jobs[0].planned_output, PathBuf::from(r"C:\d\b (audio 2).mp3"));
        assert_eq!(plan.failures.len(), 1);
        assert_eq!(plan.failures[0].source_index, 0);
        assert_eq!(plan.failures[0].failure, FailureKind::NoAudioTrack);
    }

    #[test]
    fn missing_streams_are_planned_as_failures() {
        let fs = MemFs::new();
        // Video container without video stream (audio book in .mp4)
        let probed = vec![ok(r"C:\d\book.mp4", vec![audio_stream(0, "rus")])];
        let v = plan_batch(&probed, &ConversionOptions::fast(TargetFormat::Mkv), &fs).unwrap();
        assert!(v.jobs.is_empty());
        assert_eq!(v.failures[0].failure, FailureKind::NoVideoTrack);
        let a = plan_batch(&probed, &ConversionOptions::fast(TargetFormat::Mp3), &fs).unwrap();
        assert_eq!(a.jobs.len(), 1);
        assert!(a.failures.is_empty());
        // Video without audio: container ok, mp3 fails
        let silent = vec![ok(r"C:\d\silent.mp4", vec![video_stream()])];
        assert_eq!(plan_batch(&silent, &ConversionOptions::fast(TargetFormat::Mp4), &fs).unwrap().jobs.len(), 1);
        let fail = plan_batch(&silent, &ConversionOptions::fast(TargetFormat::Mp3), &fs).unwrap();
        assert!(fail.jobs.is_empty());
        assert_eq!(fail.failures[0].failure, FailureKind::NoAudioTrack);
    }

    #[test]
    fn probe_failure_becomes_planned_failure_and_batch_continues() {
        let fs = MemFs::new();
        let probed = vec![
            ProbedFile { path: PathBuf::from(r"C:\d\bad.png"), result: Err(FailureKind::Unreadable) },
            ok(r"C:\d\good.png", vec![video_stream()]),
        ];
        let plan = plan_batch(&probed, &ConversionOptions::fast(TargetFormat::Jpg), &fs).unwrap();
        assert_eq!(plan.failures.len(), 1);
        assert_eq!(plan.failures[0].source_index, 0);
        assert_eq!(plan.jobs.len(), 1);
        assert_eq!(plan.jobs[0].source_index, 1);
        assert_eq!(plan.jobs[0].planned_output, PathBuf::from(r"C:\d\good.jpg"));
    }

    #[test]
    fn subtitle_fields_only_for_mp4() {
        let fs = MemFs::new();
        let streams = vec![
            video_stream(),
            audio_stream(0, "rus"),
            sub_stream(0, "subrip"),
            sub_stream(1, "hdmv_pgs_subtitle"),
            sub_stream(2, "ass"),
        ];
        let probed = vec![ok(r"C:\d\film.mkv", streams)];
        let mp4 = plan_batch(&probed, &ConversionOptions::fast(TargetFormat::Mp4), &fs).unwrap();
        let j = &mp4.jobs[0];
        assert!(j.subtitle_extract);
        assert_eq!(j.text_subtitle_count, 2);
        assert_eq!(j.graphic_subtitle_count, 1);
        assert_eq!(j.planned_subtitle, Some(PathBuf::from(r"C:\d\film-subtitles.txt")));
        for target in [TargetFormat::Mkv, TargetFormat::Webm, TargetFormat::Avi, TargetFormat::Gif] {
            let p = plan_batch(&probed, &ConversionOptions::fast(target), &fs).unwrap();
            let j = &p.jobs[0];
            assert!(!j.subtitle_extract, "{target:?}");
            assert_eq!(j.text_subtitle_count, 0);
            assert_eq!(j.graphic_subtitle_count, 0);
            assert_eq!(j.planned_subtitle, None);
        }
    }

    #[test]
    fn mp4_without_text_subtitles_has_no_sidecar() {
        let fs = MemFs::new();
        let probed = vec![ok(r"C:\d\film.mkv", vec![video_stream(), sub_stream(0, "hdmv_pgs_subtitle")])];
        let plan = plan_batch(&probed, &ConversionOptions::fast(TargetFormat::Mp4), &fs).unwrap();
        assert!(!plan.jobs[0].subtitle_extract);
        assert_eq!(plan.jobs[0].graphic_subtitle_count, 1);
        assert_eq!(plan.jobs[0].planned_subtitle, None);
    }

    #[test]
    fn collisions_across_batch_and_sidecars() {
        let fs = MemFs::new();
        fs.add_file(r"C:\d\clip.mp4");
        fs.add_file(r"C:\d\clip-subtitles.txt");
        let probed = vec![
            ok(r"C:\d\clip.mkv", vec![video_stream(), sub_stream(0, "subrip")]),
            ok(r"C:\d\clip.avi", vec![video_stream()]),
        ];
        let plan = plan_batch(&probed, &ConversionOptions::fast(TargetFormat::Mp4), &fs).unwrap();
        assert_eq!(plan.jobs[0].planned_output, PathBuf::from(r"C:\d\clip (1).mp4"));
        assert_eq!(plan.jobs[0].planned_subtitle, Some(PathBuf::from(r"C:\d\clip (1)-subtitles.txt")));
        assert_eq!(plan.jobs[1].planned_output, PathBuf::from(r"C:\d\clip (2).mp4"));
    }

    #[test]
    fn incompatible_target_and_empty_batch() {
        let fs = MemFs::new();
        let img = vec![ok(r"C:\d\a.png", vec![video_stream()])];
        assert_eq!(
            plan_batch(&img, &ConversionOptions::fast(TargetFormat::Mp4), &fs).unwrap_err(),
            PlanError::IncompatibleTarget { target: TargetFormat::Mp4 }
        );
        assert_eq!(plan_batch(&[], &ConversionOptions::fast(TargetFormat::Jpg), &fs).unwrap_err(), PlanError::EmptyBatch);
    }

    #[test]
    fn images_and_gif_params() {
        let fs = MemFs::new();
        let image = vec![ok(r"C:\d\a.png", vec![video_stream()])];
        let video = vec![ok(r"C:\d\v.mp4", vec![video_stream()])];
        let img_plan = plan_batch(&image, &ConversionOptions::fast(TargetFormat::Jpg), &fs).unwrap();
        assert_eq!(img_plan.jobs[0].planned_output, PathBuf::from(r"C:\d\a.jpg"));
        let mut opts = ConversionOptions::fast(TargetFormat::Gif);
        opts.quality = Quality::High;
        opts.gif_width = Some(500);
        let plan = plan_batch(&video, &opts, &fs).unwrap();
        assert_eq!((plan.jobs[0].gif_width, plan.jobs[0].gif_fps), (500, 20));
        let defaults = plan_batch(&video, &ConversionOptions::fast(TargetFormat::Gif), &fs).unwrap();
        assert_eq!((defaults.gif_width, defaults.gif_fps), (480, 15));
    }

    #[test]
    fn preview_groups_audio_tracks_and_failures() {
        let fs = MemFs::new();
        let probed = vec![
            ok(r"C:\d\clip.mp4", vec![video_stream(), audio_stream(0, "rus"), audio_stream(1, "eng")]),
            ProbedFile { path: PathBuf::from(r"C:\d\bad.mp4"), result: Err(FailureKind::Unreadable) },
        ];
        // Mixed probe failure inside same family is allowed; files are both .mp4.
        let entries = preview_batch(&probed, &ConversionOptions::fast(TargetFormat::Mp3), &fs).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(
            entries[0].outputs,
            vec![PathBuf::from(r"C:\d\clip (audio 1).mp3"), PathBuf::from(r"C:\d\clip (audio 2).mp3")]
        );
        assert_eq!(entries[0].failure, None);
        assert_eq!(entries[1].failure, Some(FailureKind::Unreadable));
        assert!(entries[1].outputs.is_empty());
    }

    #[test]
    fn audio_track_choices_intersection() {
        let probed = vec![
            ok(r"C:\d\a.mp4", vec![video_stream(), audio_stream(0, "rus"), audio_stream(1, "eng")]),
            ok(r"C:\d\b.mp4", vec![video_stream(), audio_stream(0, "rus")]),
        ];
        let choices = audio_track_choices(&probed);
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].number, 1);
        assert!(choices[0].available_in_all);
        assert_eq!(choices[1].number, 2);
        assert!(!choices[1].available_in_all);
        assert_eq!(choices[1].sample.language.as_deref(), Some("eng"));
        assert_eq!(max_audio_tracks(&probed), 2);
    }

    #[test]
    fn target_validation_rules() {
        assert_eq!(validate_target_for_extension("png", TargetFormat::Png), Err(TargetValidationError::SameAsSource));
        assert_eq!(validate_target_for_extension("jpg", TargetFormat::Jpg), Err(TargetValidationError::SameAsSource));
        assert_eq!(validate_target_for_extension("jpeG", TargetFormat::Jpg), Err(TargetValidationError::SameAsSource));
        assert_eq!(validate_target_for_extension("m4a", TargetFormat::M4a), Err(TargetValidationError::SameAsSource));
        assert_eq!(validate_target_for_extension("aac", TargetFormat::M4a), Err(TargetValidationError::SameAsSource));
        assert_eq!(validate_target_for_extension("mp4", TargetFormat::Mp4), Err(TargetValidationError::SameAsSource));
        assert_eq!(validate_target_for_extension("m4v", TargetFormat::Mp4), Err(TargetValidationError::SameAsSource));
        assert_eq!(validate_target_for_extension("ogg", TargetFormat::Ogg), Err(TargetValidationError::SameAsSource));
        assert_eq!(validate_target_for_extension("oga", TargetFormat::Ogg), Err(TargetValidationError::SameAsSource));
        assert_eq!(validate_target_for_extension("png", TargetFormat::Gif), Err(TargetValidationError::Incompatible));
        assert_eq!(validate_target_for_extension("opus", TargetFormat::Ogg), Ok(()));
        assert_eq!(validate_target_for_extension("mov", TargetFormat::Mp4), Ok(()));
        assert_eq!(validate_target_for_extension("exe", TargetFormat::Mp4), Err(TargetValidationError::UnsupportedExtension));
    }
}
