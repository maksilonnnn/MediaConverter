//! Pure construction of FFmpeg argument vectors (§3.4 templates).
//!
//! Arguments are passed as an array (never through a shell). Golden tests in this
//! module pin the exact output for every target and quality level.

use crate::formats::{Quality, ResolutionLimit, TargetFormat};
use crate::paths::arg_path;
use crate::plan::JobPlan;
use crate::probe::MediaInfo;
use std::ffi::OsString;
use std::path::Path;

const ALPHA_OVERLAY_BASE: &str =
    "[0:v:0]format=rgba,split[fg][bg];[bg]drawbox=c=white:t=fill[white];[white][fg]overlay=format=auto";
const ALPHA_OVERLAY_JPG: &str =
    "[0:v:0]format=rgba,split[fg][bg];[bg]drawbox=c=white:t=fill[white];[white][fg]overlay=format=auto,format=yuvj420p[v]";

/// Quality-derived video encoder parameters per target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoQualityParams {
    X264 { crf: u32, aac_kbps: u32 },
    Vp9 { crf: u32, opus_kbps: u32 },
    Mpeg4 { q: u32, mp3_kbps: u32 },
}

pub fn x264_params(quality: Quality) -> VideoQualityParams {
    match quality {
        Quality::Low => VideoQualityParams::X264 { crf: 28, aac_kbps: 128 },
        Quality::Medium => VideoQualityParams::X264 { crf: 23, aac_kbps: 192 },
        Quality::High => VideoQualityParams::X264 { crf: 18, aac_kbps: 256 },
    }
}

pub fn vp9_params(quality: Quality) -> VideoQualityParams {
    match quality {
        Quality::Low => VideoQualityParams::Vp9 { crf: 40, opus_kbps: 96 },
        Quality::Medium => VideoQualityParams::Vp9 { crf: 32, opus_kbps: 128 },
        Quality::High => VideoQualityParams::Vp9 { crf: 24, opus_kbps: 192 },
    }
}

pub fn mpeg4_params(quality: Quality) -> VideoQualityParams {
    match quality {
        Quality::Low => VideoQualityParams::Mpeg4 { q: 8, mp3_kbps: 128 },
        Quality::Medium => VideoQualityParams::Mpeg4 { q: 5, mp3_kbps: 192 },
        Quality::High => VideoQualityParams::Mpeg4 { q: 2, mp3_kbps: 320 },
    }
}

pub fn aac_kbps(quality: Quality) -> u32 {
    match quality {
        Quality::Low => 128,
        Quality::Medium => 192,
        Quality::High => 256,
    }
}

pub fn mp3_kbps(quality: Quality) -> u32 {
    match quality {
        Quality::Low => 128,
        Quality::Medium => 192,
        Quality::High => 320,
    }
}

pub fn flac_compression(quality: Quality) -> u32 {
    match quality {
        Quality::Low => 0,
        Quality::Medium => 5,
        Quality::High => 8,
    }
}

pub fn vorbis_q(quality: Quality) -> u32 {
    match quality {
        Quality::Low => 3,
        Quality::Medium => 5,
        Quality::High => 8,
    }
}

pub fn jpg_q(quality: Quality) -> u32 {
    match quality {
        Quality::Low => 8,
        Quality::Medium => 5,
        Quality::High => 2,
    }
}

/// x264 preset mapped from the quality level so lower quality encodes faster.
pub fn x264_preset(quality: Quality) -> &'static str {
    match quality {
        Quality::Low => "veryfast",
        Quality::Medium => "medium",
        Quality::High => "slow",
    }
}

/// VP9 `-cpu-used` mapped from the quality level (lower = slower/better).
pub fn vp9_cpu_used(quality: Quality) -> u32 {
    match quality {
        Quality::Low => 5,
        Quality::Medium => 2,
        Quality::High => 1,
    }
}

pub fn png_compression(quality: Quality) -> u32 {
    match quality {
        Quality::Low => 3,
        Quality::Medium => 6,
        Quality::High => 7,
    }
}

pub fn webp_quality(quality: Quality) -> u32 {
    match quality {
        Quality::Low => 60,
        Quality::Medium => 80,
        Quality::High => 92,
    }
}

/// Muxer passed via `-f` for each target.
pub fn muxer_for(target: TargetFormat) -> &'static str {
    match target {
        TargetFormat::Jpg | TargetFormat::Png | TargetFormat::Bmp => "image2",
        TargetFormat::Webp => "webp",
        TargetFormat::Mp4 => "mp4",
        TargetFormat::Mkv => "matroska",
        TargetFormat::Webm => "webm",
        TargetFormat::Avi => "avi",
        TargetFormat::Gif => "gif",
        TargetFormat::Mp3 => "mp3",
        TargetFormat::Wav => "wav",
        TargetFormat::Flac => "flac",
        TargetFormat::M4a => "ipod",
        TargetFormat::Ogg => "ogg",
    }
}

/// Video filter for containers: optional downscale-to-fit + even-dimension padding.
pub fn video_filter(resolution: ResolutionLimit) -> String {
    match resolution.frame() {
        Some((w, h)) => format!(
            "scale=w='min(iw,{w})':h='min(ih,{h})':force_original_aspect_ratio=decrease:force_divisible_by=2,pad=ceil(iw/2)*2:ceil(ih/2)*2"
        ),
        None => "pad=ceil(iw/2)*2:ceil(ih/2)*2".to_string(),
    }
}

/// GIF filter_complex for given width and fps.
pub fn gif_filter(width: u32, fps: u32) -> String {
    format!(
        "[0:v:0]fps={fps},scale='min(iw,{width})':-2:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5"
    )
}

fn push_all(out: &mut Vec<OsString>, items: &[&str]) {
    for item in items {
        out.push(OsString::from(*item));
    }
}

fn common_prefix(out: &mut Vec<OsString>, src: &Path) {
    push_all(
        out,
        &["-nostdin", "-hide_banner", "-y", "-loglevel", "warning", "-progress", "pipe:1", "-nostats", "-i"],
    );
    out.push(arg_path(src));
}

/// Builds the full FFmpeg argument vector (program path excluded) for one job.
///
/// `info` must be the probe result of `job.source` (aligned through `job.source_index`).
/// `temp_path` is the unique temporary output path in the destination folder; the final
/// muxer is selected explicitly with `-f`.
pub fn build_args(job: &JobPlan, info: &MediaInfo, temp_path: &Path) -> Vec<OsString> {
    let mut out = Vec::new();
    common_prefix(&mut out, &job.source);
    match job.target {
        TargetFormat::Jpg => build_jpg(&mut out, job, info),
        TargetFormat::Png => build_png(&mut out, job),
        TargetFormat::Webp => build_webp(&mut out, job),
        TargetFormat::Bmp => build_bmp(&mut out, info),
        TargetFormat::Mp4 => build_mp4(&mut out, job),
        TargetFormat::Mkv => build_mkv(&mut out, job),
        TargetFormat::Webm => build_webm(&mut out, job),
        TargetFormat::Avi => build_avi(&mut out, job),
        TargetFormat::Gif => build_gif(&mut out, job),
        TargetFormat::Mp3 => build_mp3(&mut out, job),
        TargetFormat::Wav => build_wav(&mut out, job),
        TargetFormat::Flac => build_flac(&mut out, job),
        TargetFormat::M4a => build_m4a(&mut out, job),
        TargetFormat::Ogg => build_ogg(&mut out, job),
    }
    let muxer = muxer_for(job.target);
    push_all(&mut out, &["-f", muxer]);
    out.push(arg_path(temp_path));
    out
}

fn build_jpg(out: &mut Vec<OsString>, job: &JobPlan, info: &MediaInfo) {
    let q = jpg_q(job.quality).to_string();
    if info.has_alpha() {
        push_all(out, &["-filter_complex", ALPHA_OVERLAY_JPG, "-map", "[v]"]);
    } else {
        push_all(out, &["-map", "0:v:0"]);
    }
    push_all(out, &["-frames:v", "1", "-map_metadata", "-1", "-c:v", "mjpeg", "-q:v", &q]);
    push_all(out, &["-pix_fmt", "yuvj420p", "-update", "1"]);
}

fn build_png(out: &mut Vec<OsString>, job: &JobPlan) {
    let lvl = png_compression(job.quality).to_string();
    push_all(out, &["-map", "0:v:0", "-frames:v", "1", "-map_metadata", "-1", "-c:v", "png"]);
    push_all(out, &["-compression_level", &lvl, "-update", "1"]);
}

fn build_webp(out: &mut Vec<OsString>, job: &JobPlan) {
    let q = webp_quality(job.quality).to_string();
    push_all(out, &["-map", "0:v:0", "-frames:v", "1", "-map_metadata", "-1", "-c:v", "libwebp"]);
    push_all(out, &["-quality", &q]);
}

fn build_bmp(out: &mut Vec<OsString>, info: &MediaInfo) {
    if info.has_alpha() {
        let graph = format!("{ALPHA_OVERLAY_BASE}[v]");
        push_all(out, &["-filter_complex"]);
        out.push(OsString::from(graph));
        push_all(out, &["-map", "[v]"]);
    } else {
        push_all(out, &["-map", "0:v:0"]);
    }
    push_all(out, &["-frames:v", "1", "-map_metadata", "-1", "-c:v", "bmp", "-pix_fmt", "bgr24", "-update", "1"]);
}

fn build_mp4(out: &mut Vec<OsString>, job: &JobPlan) {
    let VideoQualityParams::X264 { crf, aac_kbps } = x264_params(job.quality) else { unreachable!() };
    let vf = video_filter(job.resolution);
    let crf = crf.to_string();
    let preset = x264_preset(job.quality);
    let abr = format!("{aac_kbps}k");
    push_all(out, &["-map", "0:v:0", "-map", "0:a?", "-map_chapters", "0", "-map_metadata", "0"]);
    push_all(out, &["-vf", &vf, "-c:v", "libx264", "-preset", preset, "-crf", &crf, "-pix_fmt", "yuv420p"]);
    push_all(out, &["-c:a", "aac", "-b:a", &abr, "-sn", "-dn", "-movflags", "+faststart"]);
}

fn build_mkv(out: &mut Vec<OsString>, job: &JobPlan) {
    let VideoQualityParams::X264 { crf, aac_kbps } = x264_params(job.quality) else { unreachable!() };
    let vf = video_filter(job.resolution);
    let crf = crf.to_string();
    let preset = x264_preset(job.quality);
    let abr = format!("{aac_kbps}k");
    push_all(out, &["-map", "0:v:0", "-map", "0:a?", "-map", "0:s?", "-map_chapters", "0", "-map_metadata", "0"]);
    push_all(out, &["-vf", &vf, "-c:v", "libx264", "-preset", preset, "-crf", &crf, "-pix_fmt", "yuv420p"]);
    push_all(out, &["-c:a", "aac", "-b:a", &abr, "-c:s", "copy", "-dn"]);
}

fn build_webm(out: &mut Vec<OsString>, job: &JobPlan) {
    let VideoQualityParams::Vp9 { crf, opus_kbps } = vp9_params(job.quality) else { unreachable!() };
    let vf = video_filter(job.resolution);
    let crf = crf.to_string();
    let cpu_used = vp9_cpu_used(job.quality).to_string();
    let abr = format!("{opus_kbps}k");
    push_all(out, &["-map", "0:v:0", "-map", "0:a?", "-map_chapters", "-1", "-map_metadata", "0"]);
    push_all(out, &["-vf", &vf, "-c:v", "libvpx-vp9", "-crf", &crf, "-b:v", "0", "-row-mt", "1", "-deadline", "good", "-cpu-used", &cpu_used, "-pix_fmt", "yuv420p"]);
    push_all(out, &["-c:a", "libopus", "-b:a", &abr, "-ar", "48000", "-sn", "-dn"]);
}

fn build_avi(out: &mut Vec<OsString>, job: &JobPlan) {
    let VideoQualityParams::Mpeg4 { q, mp3_kbps } = mpeg4_params(job.quality) else { unreachable!() };
    let vf = video_filter(job.resolution);
    let q = q.to_string();
    let abr = format!("{mp3_kbps}k");
    push_all(out, &["-map", "0:v:0", "-map", "0:a?", "-map_chapters", "-1", "-map_metadata", "0"]);
    push_all(out, &["-vf", &vf, "-c:v", "mpeg4", "-q:v", &q, "-pix_fmt", "yuv420p"]);
    push_all(out, &["-c:a", "libmp3lame", "-b:a", &abr, "-sn", "-dn"]);
}

fn build_gif(out: &mut Vec<OsString>, job: &JobPlan) {
    let graph = gif_filter(job.gif_width, job.gif_fps);
    push_all(out, &["-filter_complex", &graph, "-an", "-sn", "-dn", "-map_chapters", "-1", "-map_metadata", "-1", "-loop", "0"]);
}

fn audio_map(out: &mut Vec<OsString>, job: &JobPlan) {
    let ord = job.audio_ordinal.unwrap_or(0);
    push_all(out, &["-map", &format!("0:a:{ord}"), "-vn", "-sn", "-dn", "-map_chapters", "-1", "-map_metadata", "0"]);
}

fn build_mp3(out: &mut Vec<OsString>, job: &JobPlan) {
    let abr = format!("{}k", mp3_kbps(job.quality));
    audio_map(out, job);
    push_all(out, &["-c:a", "libmp3lame", "-b:a", &abr, "-id3v2_version", "3"]);
}

fn build_wav(out: &mut Vec<OsString>, job: &JobPlan) {
    audio_map(out, job);
    push_all(out, &["-c:a", "pcm_s16le"]);
}

fn build_flac(out: &mut Vec<OsString>, job: &JobPlan) {
    let lvl = flac_compression(job.quality).to_string();
    audio_map(out, job);
    push_all(out, &["-c:a", "flac", "-compression_level", &lvl]);
}

fn build_m4a(out: &mut Vec<OsString>, job: &JobPlan) {
    let abr = format!("{}k", aac_kbps(job.quality));
    audio_map(out, job);
    push_all(out, &["-c:a", "aac", "-b:a", &abr, "-movflags", "+faststart"]);
}

fn build_ogg(out: &mut Vec<OsString>, job: &JobPlan) {
    let q = vorbis_q(job.quality).to_string();
    audio_map(out, job);
    push_all(out, &["-c:a", "libvorbis", "-q:a", &q]);
}

/// Arguments for extracting one text subtitle track to SRT on stdout.
pub fn extract_subtitle_args(src: &Path, subtitle_ordinal: u32) -> Vec<OsString> {
    let mut out = Vec::new();
    push_all(&mut out, &["-nostdin", "-hide_banner", "-loglevel", "error", "-i"]);
    out.push(arg_path(src));
    push_all(&mut out, &["-map", &format!("0:s:{subtitle_ordinal}"), "-f", "srt", "-"]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::TargetFormat;
    use crate::naming::OutputNaming;
    use crate::plan::JobPlan;
    use crate::probe::{parse_probe_json, MediaInfo};
    use std::path::PathBuf;

    fn info(alpha: bool) -> MediaInfo {
        let pix = if alpha { "rgba" } else { "yuv420p" };
        parse_probe_json(&format!(
            r#"{{"streams":[{{"index":0,"codec_type":"video","codec_name":"png","width":640,"height":480,"pix_fmt":"{pix}"}}],"format":{{"format_name":"png_pipe","duration":"0.04"}}}}"#
        ))
        .unwrap()
    }

    fn job(target: TargetFormat, quality: Quality) -> JobPlan {
        JobPlan {
            source_index: 0,
            source: PathBuf::from(r"C:\in\clip.bin"),
            target,
            quality,
            resolution: ResolutionLimit::Original,
            gif_width: 480,
            gif_fps: 15,
            naming: OutputNaming::Regular,
            audio_ordinal: Some(1),
            duration_ms: Some(1000),
            subtitle_extract: false,
            text_subtitle_count: 0,
            graphic_subtitle_count: 0,
            planned_output: PathBuf::from(r"C:\in\clip.out"),
            planned_subtitle: None,
        }
    }

    fn args_strings(job: &JobPlan, info: &MediaInfo) -> Vec<String> {
        build_args(job, info, Path::new(r"C:\in\.mediaconverter-x.part"))
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    fn expect(target: TargetFormat, quality: Quality, alpha: bool, tail: &[&str]) -> Vec<String> {
        let j = job(target, quality);
        let mut v: Vec<String> = [
            "-nostdin", "-hide_banner", "-y", "-loglevel", "warning", "-progress", "pipe:1", "-nostats", "-i",
            r"C:\in\clip.bin",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        v.extend(tail.iter().map(|s| s.to_string()));
        v.push(r"C:\in\.mediaconverter-x.part".to_string());
        let got = args_strings(&j, &info(alpha));
        assert_eq!(got, v, "target {target:?} quality {quality:?} alpha {alpha}");
        got
    }

    #[test]
    fn mp4_golden() {
        let tail = [
            "-map", "0:v:0", "-map", "0:a?", "-map_chapters", "0", "-map_metadata", "0",
            "-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2",
            "-c:v", "libx264", "-preset", "medium", "-crf", "23", "-pix_fmt", "yuv420p",
            "-c:a", "aac", "-b:a", "192k", "-sn", "-dn", "-movflags", "+faststart", "-f", "mp4",
        ];
        expect(TargetFormat::Mp4, Quality::Medium, false, &tail);
        let j_low = job(TargetFormat::Mp4, Quality::Low);
        let s = args_strings(&j_low, &info(false)).join(" ");
        assert!(s.contains("-c:v libx264 -preset veryfast -crf 28") && s.contains("-b:a 128k"));
        let j_high = job(TargetFormat::Mp4, Quality::High);
        let s = args_strings(&j_high, &info(false)).join(" ");
        assert!(s.contains("-c:v libx264 -preset slow -crf 18") && s.contains("-b:a 256k"));
        let mut j720 = job(TargetFormat::Mp4, Quality::Medium);
        j720.resolution = ResolutionLimit::P720;
        let s = args_strings(&j720, &info(false)).join(" ");
        assert!(s.contains("-vf scale=w='min(iw,1280)':h='min(ih,720)':force_original_aspect_ratio=decrease:force_divisible_by=2,pad=ceil(iw/2)*2:ceil(ih/2)*2"));
        for (res, needle) in [
            (ResolutionLimit::P1080, "min(iw,1920)"),
            (ResolutionLimit::P480, "min(iw,854)"),
        ] {
            let mut j = job(TargetFormat::Mkv, Quality::Medium);
            j.resolution = res;
            assert!(args_strings(&j, &info(false)).join(" ").contains(needle));
        }
    }

    #[test]
    fn mkv_golden() {
        let tail = [
            "-map", "0:v:0", "-map", "0:a?", "-map", "0:s?", "-map_chapters", "0", "-map_metadata", "0",
            "-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2",
            "-c:v", "libx264", "-preset", "medium", "-crf", "23", "-pix_fmt", "yuv420p",
            "-c:a", "aac", "-b:a", "192k", "-c:s", "copy", "-dn", "-f", "matroska",
        ];
        expect(TargetFormat::Mkv, Quality::Medium, false, &tail);
        let low = args_strings(&job(TargetFormat::Mkv, Quality::Low), &info(false)).join(" ");
        assert!(low.contains("-c:v libx264 -preset veryfast -crf 28"));
        let high = args_strings(&job(TargetFormat::Mkv, Quality::High), &info(false)).join(" ");
        assert!(high.contains("-c:v libx264 -preset slow -crf 18"));
    }

    #[test]
    fn webm_and_avi_golden() {
        expect(
            TargetFormat::Webm,
            Quality::Medium,
            false,
            &[
                "-map", "0:v:0", "-map", "0:a?", "-map_chapters", "-1", "-map_metadata", "0",
                "-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                "-c:v", "libvpx-vp9", "-crf", "32", "-b:v", "0", "-row-mt", "1", "-deadline", "good",
                "-cpu-used", "2", "-pix_fmt", "yuv420p",
                "-c:a", "libopus", "-b:a", "128k", "-ar", "48000", "-sn", "-dn", "-f", "webm",
            ],
        );
        expect(
            TargetFormat::Avi,
            Quality::Medium,
            false,
            &[
                "-map", "0:v:0", "-map", "0:a?", "-map_chapters", "-1", "-map_metadata", "0",
                "-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                "-c:v", "mpeg4", "-q:v", "5", "-pix_fmt", "yuv420p",
                "-c:a", "libmp3lame", "-b:a", "192k", "-sn", "-dn", "-f", "avi",
            ],
        );
        for (q, preset) in [
            (Quality::Low, "veryfast"),
            (Quality::Medium, "medium"),
            (Quality::High, "slow"),
        ] {
            assert_eq!(x264_preset(q), preset);
        }
        for (q, cpu) in [(Quality::Low, "5"), (Quality::Medium, "2"), (Quality::High, "1")] {
            assert_eq!(vp9_cpu_used(q).to_string(), cpu);
        }

        // Other quality levels
        assert!(args_strings(&job(TargetFormat::Webm, Quality::Low), &info(false)).join(" ").contains("-crf 40 -b:v 0 -row-mt 1 -deadline good -cpu-used 5 -pix_fmt yuv420p -c:a libopus -b:a 96k"));
        assert!(args_strings(&job(TargetFormat::Webm, Quality::High), &info(false)).join(" ").contains("-crf 24 -b:v 0 -row-mt 1 -deadline good -cpu-used 1 -pix_fmt yuv420p -c:a libopus -b:a 192k"));
        assert!(args_strings(&job(TargetFormat::Avi, Quality::Low), &info(false)).join(" ").contains("-c:v mpeg4 -q:v 8 -pix_fmt yuv420p -c:a libmp3lame -b:a 128k"));
        assert!(args_strings(&job(TargetFormat::Avi, Quality::High), &info(false)).join(" ").contains("-c:v mpeg4 -q:v 2 -pix_fmt yuv420p -c:a libmp3lame -b:a 320k"));
    }

    #[test]
    fn gif_golden() {
        expect(
            TargetFormat::Gif,
            Quality::Medium,
            false,
            &[
                "-filter_complex",
                "[0:v:0]fps=15,scale='min(iw,480)':-2:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5",
                "-an", "-sn", "-dn", "-map_chapters", "-1", "-map_metadata", "-1", "-loop", "0", "-f", "gif",
            ],
        );
        let mut j = job(TargetFormat::Gif, Quality::Low);
        j.gif_width = 200;
        j.gif_fps = 7;
        let s = args_strings(&j, &info(false)).join(" ");
        assert!(s.contains("fps=7,scale='min(iw,200)':-2:flags=lanczos"));
    }

    #[test]
    fn audio_targets_golden() {
        expect(
            TargetFormat::Mp3,
            Quality::Medium,
            false,
            &[
                "-map", "0:a:1", "-vn", "-sn", "-dn", "-map_chapters", "-1", "-map_metadata", "0",
                "-c:a", "libmp3lame", "-b:a", "192k", "-id3v2_version", "3", "-f", "mp3",
            ],
        );
        expect(
            TargetFormat::Wav,
            Quality::Low,
            false,
            &[
                "-map", "0:a:1", "-vn", "-sn", "-dn", "-map_chapters", "-1", "-map_metadata", "0",
                "-c:a", "pcm_s16le", "-f", "wav",
            ],
        );
        expect(
            TargetFormat::Flac,
            Quality::Medium,
            false,
            &[
                "-map", "0:a:1", "-vn", "-sn", "-dn", "-map_chapters", "-1", "-map_metadata", "0",
                "-c:a", "flac", "-compression_level", "5", "-f", "flac",
            ],
        );
        expect(
            TargetFormat::M4a,
            Quality::High,
            false,
            &[
                "-map", "0:a:1", "-vn", "-sn", "-dn", "-map_chapters", "-1", "-map_metadata", "0",
                "-c:a", "aac", "-b:a", "256k", "-movflags", "+faststart", "-f", "ipod",
            ],
        );
        expect(
            TargetFormat::Ogg,
            Quality::Low,
            false,
            &[
                "-map", "0:a:1", "-vn", "-sn", "-dn", "-map_chapters", "-1", "-map_metadata", "0",
                "-c:a", "libvorbis", "-q:a", "3", "-f", "ogg",
            ],
        );
        for (q, mp3, flac, aac, ogg) in [
            (Quality::Low, "128k", "0", "128k", "3"),
            (Quality::Medium, "192k", "5", "192k", "5"),
            (Quality::High, "320k", "8", "256k", "8"),
        ] {
            assert!(args_strings(&job(TargetFormat::Mp3, q), &info(false)).join(" ").contains(&format!("-b:a {mp3} ")));
            assert!(args_strings(&job(TargetFormat::Flac, q), &info(false)).join(" ").contains(&format!("-compression_level {flac} ")));
            assert!(args_strings(&job(TargetFormat::M4a, q), &info(false)).join(" ").contains(&format!("-b:a {aac} ")));
            assert!(args_strings(&job(TargetFormat::Ogg, q), &info(false)).join(" ").contains(&format!("-q:a {ogg} ")));
        }
    }

    #[test]
    fn images_without_alpha_golden() {
        expect(
            TargetFormat::Jpg,
            Quality::Medium,
            false,
            &[
                "-map", "0:v:0", "-frames:v", "1", "-map_metadata", "-1", "-c:v", "mjpeg", "-q:v", "5",
                "-pix_fmt", "yuvj420p", "-update", "1", "-f", "image2",
            ],
        );
        expect(
            TargetFormat::Png,
            Quality::Medium,
            false,
            &[
                "-map", "0:v:0", "-frames:v", "1", "-map_metadata", "-1", "-c:v", "png",
                "-compression_level", "6", "-update", "1", "-f", "image2",
            ],
        );
        expect(
            TargetFormat::Webp,
            Quality::Medium,
            false,
            &[
                "-map", "0:v:0", "-frames:v", "1", "-map_metadata", "-1", "-c:v", "libwebp",
                "-quality", "80", "-f", "webp",
            ],
        );
        expect(
            TargetFormat::Bmp,
            Quality::Medium,
            false,
            &[
                "-map", "0:v:0", "-frames:v", "1", "-map_metadata", "-1", "-c:v", "bmp", "-pix_fmt", "bgr24",
                "-update", "1", "-f", "image2",
            ],
        );
        for (q, jq, png, webp) in [
            (Quality::Low, "8", "3", "60"),
            (Quality::Medium, "5", "6", "80"),
            (Quality::High, "2", "7", "92"),
        ] {
            assert!(args_strings(&job(TargetFormat::Jpg, q), &info(false)).join(" ").contains(&format!("-q:v {jq} ")));
            assert!(args_strings(&job(TargetFormat::Png, q), &info(false)).join(" ").contains(&format!("-compression_level {png} ")));
            assert!(args_strings(&job(TargetFormat::Webp, q), &info(false)).join(" ").contains(&format!("-quality {webp} ")));
        }
    }

    #[test]
    fn images_with_alpha_golden() {
        expect(
            TargetFormat::Jpg,
            Quality::Medium,
            true,
            &[
                "-filter_complex",
                "[0:v:0]format=rgba,split[fg][bg];[bg]drawbox=c=white:t=fill[white];[white][fg]overlay=format=auto,format=yuvj420p[v]",
                "-map", "[v]", "-frames:v", "1", "-map_metadata", "-1", "-c:v", "mjpeg", "-q:v", "5",
                "-pix_fmt", "yuvj420p", "-update", "1", "-f", "image2",
            ],
        );
        expect(
            TargetFormat::Bmp,
            Quality::Medium,
            true,
            &[
                "-filter_complex",
                "[0:v:0]format=rgba,split[fg][bg];[bg]drawbox=c=white:t=fill[white];[white][fg]overlay=format=auto[v]",
                "-map", "[v]", "-frames:v", "1", "-map_metadata", "-1", "-c:v", "bmp", "-pix_fmt", "bgr24",
                "-update", "1", "-f", "image2",
            ],
        );
        // PNG and WEBP keep alpha without overlay graph.
        let png = args_strings(&job(TargetFormat::Png, Quality::Medium), &info(true)).join(" ");
        assert!(!png.contains("filter_complex") && png.contains("-map 0:v:0"));
        let webp = args_strings(&job(TargetFormat::Webp, Quality::Medium), &info(true)).join(" ");
        assert!(!webp.contains("filter_complex") && webp.contains("-map 0:v:0"));
    }

    #[test]
    fn subtitle_extract_args_golden() {
        let got: Vec<String> = extract_subtitle_args(Path::new(r"C:\in\film.mkv"), 2)
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            got,
            vec![
                "-nostdin", "-hide_banner", "-loglevel", "error", "-i", r"C:\in\film.mkv",
                "-map", "0:s:2", "-f", "srt", "-"
            ]
        );
    }

    #[test]
    fn explicit_muxers_cover_all_targets() {
        let expected = [
            (TargetFormat::Jpg, "image2"),
            (TargetFormat::Png, "image2"),
            (TargetFormat::Webp, "webp"),
            (TargetFormat::Bmp, "image2"),
            (TargetFormat::Mp4, "mp4"),
            (TargetFormat::Mkv, "matroska"),
            (TargetFormat::Webm, "webm"),
            (TargetFormat::Avi, "avi"),
            (TargetFormat::Gif, "gif"),
            (TargetFormat::Mp3, "mp3"),
            (TargetFormat::Wav, "wav"),
            (TargetFormat::Flac, "flac"),
            (TargetFormat::M4a, "ipod"),
            (TargetFormat::Ogg, "ogg"),
        ];
        for (t, m) in expected {
            assert_eq!(muxer_for(t), m);
        }
    }
}
